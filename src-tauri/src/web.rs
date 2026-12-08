//! The web interface: the app's own pages served over HTTP on this computer, so a course can be read and worked on
//! in a browser. It listens on 127.0.0.1 only; to reach it from elsewhere the learner runs a tunnel (Cloudflare
//! Tunnel, say) in front of it, and should put access control on that tunnel.
//!
//! The browser gets the same pages as the desktop window. Their calls arrive as `POST /api/<command>` and run the
//! same command functions, but only those in `call`: reading courses and doing coursework. Building courses,
//! settings, AI services and anything that touches arbitrary files on this computer stay in the desktop app.

use crate::AppState;
use crate::course::{self, materials};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

/// Port the web interface listens on; unset (or empty) means it's off.
pub const PORT_SETTING: &str = "web_port";
/// Overrides PORT_SETTING when set (for testing against a separate SELFSEMESTER_HOME).
pub const PORT_ENV: &str = "SELFSEMESTER_WEB_PORT";

/// Every API call must carry this header. A page on another site can't add it without the browser asking first
/// (a CORS preflight), which this server never allows, so other sites can't act on the learner's courses.
pub const CALL_HEADER: &str = "x-selfsemester";

const MAX_BODY: usize = 30 * 1024 * 1024;

/// Bumped whenever data changes (see `changed` in lib.rs); browsers poll it to know when to reload.
static CHANGES: AtomicU64 = AtomicU64::new(0);

pub fn bump() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}

/// The running server, if any, kept as app state.
#[derive(Default)]
pub struct Web {
    running: Mutex<Option<(u16, Arc<tiny_http::Server>)>>,
}

impl Web {
    pub fn port(&self) -> Option<u16> {
        self.running.lock().unwrap().as_ref().map(|(p, _)| *p)
    }
}

/// Start serving on 127.0.0.1:`port`, replacing a server already running on another port.
pub fn start(app: &AppHandle, port: u16) -> Result<(), String> {
    let web = app.state::<Web>();
    if web.port() == Some(port) {
        return Ok(());
    }
    stop(app);
    let server = Arc::new(
        tiny_http::Server::http(("127.0.0.1", port)).map_err(|e| format!("Couldn't listen on port {port}: {e}"))?,
    );
    *web.running.lock().unwrap() = Some((port, server.clone()));
    let app = app.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let app = app.clone();
            std::thread::spawn(move || handle(&app, request));
        }
    });
    Ok(())
}

pub fn stop(app: &AppHandle) {
    if let Some((_, server)) = app.state::<Web>().running.lock().unwrap().take() {
        server.unblock();
    }
}

/// The port to serve on at start-up: the environment override, else the saved setting.
pub fn configured_port(conn: &rusqlite::Connection) -> Option<u16> {
    if let Ok(p) = std::env::var(PORT_ENV) {
        return p.trim().parse().ok();
    }
    crate::db::get_setting(conn, PORT_SETTING).ok().flatten().and_then(|p| p.trim().parse().ok())
}

type Resp = tiny_http::Response<std::io::Cursor<Vec<u8>>>;

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn respond(status: u16, kind: &str, body: Vec<u8>) -> Resp {
    tiny_http::Response::from_data(body)
        .with_status_code(status)
        .with_header(header("Content-Type", kind))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
}

fn json_response(status: u16, v: &Value) -> Resp {
    respond(status, "application/json", v.to_string().into_bytes()).with_header(header("Cache-Control", "no-store"))
}

fn error(status: u16, message: &str) -> Resp {
    json_response(status, &json!({ "error": message }))
}

fn handle(app: &AppHandle, mut req: tiny_http::Request) {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let path = percent_decode(path);
    let method = req.method().clone();
    let response = match (&method, path.as_str()) {
        (tiny_http::Method::Post, p) if p.starts_with("/api/") => {
            if !has_call_header(&req) {
                error(403, "Missing the SelfSemester header.")
            } else {
                let mut body = Vec::new();
                match req.as_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut body) {
                    Ok(n) if n > MAX_BODY => error(413, "That's too large to send."),
                    Ok(_) => api(app, &p["/api/".len()..], query, &body),
                    Err(e) => error(400, &e.to_string()),
                }
            }
        }
        (tiny_http::Method::Get, "/api/_changes") => json_response(200, &json!({ "n": CHANGES.load(Ordering::Relaxed) })),
        (tiny_http::Method::Get, p) if p.starts_with("/widget/") || p.starts_with("/t/") => widget(app, &url),
        (tiny_http::Method::Get, p) if p.starts_with("/files/") => file(app, &p["/files/".len()..]),
        (tiny_http::Method::Get, p) => asset(app, p),
        _ => error(405, "Not allowed."),
    };
    let _ = req.respond(response);
}

fn has_call_header(req: &tiny_http::Request) -> bool {
    req.headers().iter().any(|h| h.field.equiv(CALL_HEADER) && h.value.as_str() == "1")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("x"), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| percent_decode(&v.replace('+', " ")))
    })
}

// ---------- the app's pages ----------

/// The desktop window's security policy, adjusted for a browser: calls and frames go to this same server.
fn browser_csp(tauri_csp: Option<&str>) -> String {
    let base = tauri_csp.unwrap_or("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'");
    let kept: Vec<&str> = base
        .split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty() && !d.starts_with("connect-src") && !d.starts_with("frame-src") && !d.starts_with("img-src") && !d.starts_with("font-src"))
        .collect();
    format!(
        "{}; img-src 'self' data: blob:; font-src 'self' data:; frame-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'",
        kept.join("; ")
    )
}

fn asset(app: &AppHandle, path: &str) -> Resp {
    let resolver = app.asset_resolver();
    // A page's address (/course/x) isn't a file: the app is a single page that routes itself.
    let found = resolver.get(path.to_string()).or_else(|| resolver.get("/index.html".to_string()));
    match found {
        Some(a) => {
            let mut r = respond(200, &a.mime_type, a.bytes);
            if a.mime_type.starts_with("text/html") {
                r = r.with_header(header("Content-Security-Policy", &browser_csp(a.csp_header.as_deref())));
                r = r.with_header(header("Cache-Control", "no-cache"));
            }
            r
        }
        None => error(404, "Not found."),
    }
}

/// Interactive figures: their sandboxed frames and the tool files they load (see widget.rs).
fn widget(app: &AppHandle, url: &str) -> Resp {
    let rest = url.strip_prefix("/widget").unwrap_or(url);
    let r = crate::widget::respond(&app.state::<crate::widget::Store>(), &app.state::<AppState>().paths, &format!("widget://localhost{rest}"));
    let (parts, body) = r.into_parts();
    let mut out = tiny_http::Response::from_data(body).with_status_code(parts.status.as_u16());
    for (k, v) in parts.headers.iter() {
        if let Ok(v) = v.to_str() {
            out = out.with_header(header(k.as_str(), v));
        }
    }
    out
}

fn mime_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("txt" | "md" | "csv") => "text/plain; charset=utf-8",
        Some("mp3") => "audio/mpeg",
        Some("ogg" | "oga") => "audio/ogg",
        Some("wav") => "audio/wav",
        _ => "application/octet-stream",
    }
}

/// A lesson's or work's document (`course/<course id>/<file>`) or a course material (`material/<id>`), to view or
/// save. Shown as an attachment unless it's a kind the browser can safely show by itself.
fn file(app: &AppHandle, rest: &str) -> Resp {
    let state = app.state::<AppState>();
    let found: Result<PathBuf, String> = if let Some(r) = rest.strip_prefix("course/") {
        match r.split_once('/') {
            Some((course_id, file)) if course_exists(&state, course_id) => course::attachments::path_of(&state.paths, course_id, file),
            _ => Err("No such file.".into()),
        }
    } else if let Some(id) = rest.strip_prefix("material/") {
        materials::file_of(&state.db.lock().unwrap(), &state.paths, id)
    } else {
        Err("No such file.".into())
    };
    let path = match found {
        Ok(p) => p,
        Err(e) => return error(404, &e),
    };
    match std::fs::read(&path) {
        Ok(bytes) => {
            let kind = mime_of(&path);
            let inline = matches!(kind, "application/pdf" | "image/png" | "image/jpeg" | "image/gif" | "image/webp")
                || kind.starts_with("text/plain")
                || kind.starts_with("audio/");
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").replace(['"', '\\', '\r', '\n'], "_");
            respond(200, kind, bytes)
                .with_header(header("Content-Disposition", &format!("{}; filename=\"{name}\"", if inline { "inline" } else { "attachment" })))
                .with_header(header("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; sandbox"))
        }
        Err(e) => error(404, &e.to_string()),
    }
}

fn course_exists(state: &AppState, id: &str) -> bool {
    state.db.lock().unwrap().query_row("SELECT 1 FROM courses WHERE id=?1", [id], |_| Ok(())).is_ok()
}

// ---------- calls ----------

/// Where files the browser uploads (photos or PDFs of work) wait until they're submitted.
pub fn uploads_dir(state: &AppState) -> PathBuf {
    state.paths.data_dir.join("tmp").join("web-uploads")
}

/// Keep only the plain name of an uploaded file, safe on every system.
fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).collect();
    let clean = clean.trim_matches(['.', ' ']).to_string();
    if clean.is_empty() { "upload".into() } else { clean.chars().take(100).collect() }
}

/// Only files the browser uploaded can be submitted from it, never any other file on this computer.
fn is_upload(state: &AppState, path: &str) -> bool {
    let dir = uploads_dir(state);
    let p = Path::new(path);
    match (p.canonicalize(), dir.canonicalize()) {
        (Ok(p), Ok(d)) => p.starts_with(d) && p.is_file(),
        _ => false,
    }
}

fn upload(state: &AppState, query: &str, body: &[u8]) -> Result<Value, String> {
    let name = safe_name(&query_param(query, "name").unwrap_or_default());
    let stamp = format!("{}-{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default(), std::process::id());
    let dir = uploads_dir(state).join(stamp);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(name);
    std::fs::write(&path, body).map_err(|e| e.to_string())?;
    Ok(json!(path.display().to_string()))
}

fn api(app: &AppHandle, cmd: &str, query: &str, body: &[u8]) -> Resp {
    let state = app.state::<AppState>();
    if cmd == "_upload" {
        return match upload(&state, query, body) {
            Ok(v) => json_response(200, &v),
            Err(e) => error(400, &e),
        };
    }
    let args: Value = if body.is_empty() { json!({}) } else { serde_json::from_slice(body).unwrap_or(Value::Null) };
    if !args.is_object() {
        return error(400, "The call's arguments aren't valid.");
    }
    if cmd == "course_audio" {
        let (Some(course_id), Some(file)) = (args["courseId"].as_str(), args["file"].as_str()) else {
            return error(400, "Missing an argument.");
        };
        return match course::audio::path_of(&state.paths, course_id, file).and_then(|p| std::fs::read(p).map_err(|e| e.to_string())) {
            Ok(bytes) => respond(200, "application/octet-stream", bytes).with_header(header("Cache-Control", "no-store")),
            Err(e) => error(400, &e),
        };
    }
    match call(app, cmd, &args) {
        Ok(v) => json_response(200, &v),
        Err(e) => error(400, &e),
    }
}

fn arg<T: serde::de::DeserializeOwned>(args: &Value, key: &str) -> Result<T, String> {
    serde_json::from_value(args.get(key).cloned().unwrap_or(Value::Null)).map_err(|_| format!("Missing or wrong argument '{key}'."))
}

fn out<T: serde::Serialize>(r: Result<T, String>) -> Result<Value, String> {
    r.and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
}

/// Run one of the commands the browser may use. Argument names are as the pages send them (camelCase).
pub(crate) fn call(app: &AppHandle, cmd: &str, a: &Value) -> Result<Value, String> {
    use crate::*;
    let st = || app.state::<AppState>();
    let h = || app.clone();
    match cmd {
        // reading
        "app_status" => out(tauri::async_runtime::block_on(app_status(st()))),
        "jobs_status" => out(jobs_status(st())),
        "notice_accepted" => out(notice_accepted(st())),
        "accept_notice" => out(accept_notice(st())),
        "tools_view" => out(Ok(tools_view(st()))),
        "tools_lookup" => out(Ok(tools_lookup(st(), arg(a, "ids")?))),
        "audio_online" => out(audio_online(st())),
        "list_courses" => out(list_courses(st())),
        "get_course" => out(get_course(st(), arg(a, "id")?)),
        "build_remaining" => out(build_remaining(st(), arg(a, "id")?)),
        "today" => out(today(st())),
        "get_item" => out(get_item(st(), arg(a, "id")?)),
        "list_materials" => out(list_materials(st(), arg(a, "courseId")?)),
        "get_transcript" => out(get_transcript(st())),
        "get_insights" => out(get_insights(st())),
        "widget_put" => out(widget_put(app.state::<crate::widget::Store>(), arg(a, "html")?, arg(a, "tools")?)),
        // doing coursework
        "mark_lesson_read" => out(mark_lesson_read(h(), st(), arg(a, "id")?)),
        "submit_item" => {
            let files: Vec<String> = arg(a, "files")?;
            if let Some(f) = files.iter().find(|f| !is_upload(&st(), f)) {
                return Err(format!("'{}' wasn't uploaded from this browser.", Path::new(f).file_name().and_then(|n| n.to_str()).unwrap_or("A file")));
            }
            out(submit_item(h(), st(), arg(a, "id")?, arg(a, "textAnswer")?, arg(a, "answers")?, files))
        }
        "self_mark_item" => out(self_mark_item(h(), st(), arg(a, "id")?, arg(a, "awarded")?, arg(a, "comment")?)),
        "reveal_answer_key" => out(reveal_answer_key(h(), st(), arg(a, "id")?)),
        "send_review_message" => out(send_review_message(h(), st(), arg(a, "id")?, arg(a, "text")?)),
        "record_study" => out(record_study(st(), arg(a, "itemId")?, arg(a, "day")?, arg(a, "hour")?, arg(a, "seconds")?)),
        "open_next_week" => out(open_next_week(h(), st(), arg(a, "id")?)),
        _ => Err("That can only be done in the SelfSemester desktop app.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploaded_names_are_plain() {
        assert_eq!(safe_name("C:\\Users\\me\\..\\work 1.png"), "work 1.png");
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name(".."), "upload");
        assert_eq!(safe_name("a<b>:c.pdf"), "a_b__c.pdf");
    }

    #[test]
    fn addresses_are_decoded() {
        assert_eq!(percent_decode("/course/a%20b"), "/course/a b");
        assert_eq!(percent_decode("/x%2"), "/x%2");
        assert_eq!(query_param("name=my+photo%2Ejpg&x=1", "name").as_deref(), Some("my photo.jpg"));
    }

    #[test]
    fn browser_policy_calls_this_server_only() {
        let csp = browser_csp(Some("default-src 'self'; script-src 'self' 'sha256-abc'; img-src 'self' asset:; frame-src widget: http://widget.localhost; connect-src ipc: http://ipc.localhost"));
        assert!(csp.contains("script-src 'self' 'sha256-abc'"));
        assert!(csp.contains("connect-src 'self'") && !csp.contains("ipc:"));
        assert!(csp.contains("frame-src 'self'") && !csp.contains("widget:"));
        assert!(csp.contains("frame-ancestors 'none'"));
    }
}
