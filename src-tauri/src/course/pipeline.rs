//! The compile pipeline. Each stage is a queued Claude job; when one finishes, `on_job_done` stores its result
//! and queues the next. Course status:
//!   intake -> answering -> scoping -> review -> compiling -> active -> completed
//! A failed stage leaves the status alone and sets `courses.error`; `retry` re-queues it.

use super::materials;
use super::prompts;
use super::schedule;
use super::seal::Sealer;
use super::types::*;
use crate::db::{self, jobs};
use crate::paths::AppPaths;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

fn io(e: rusqlite::Error) -> String {
    e.to_string()
}

fn set_status(conn: &Connection, id: &str, status: &str) -> Result<(), String> {
    conn.execute("UPDATE courses SET status=?2, error=NULL, updated_at=?3 WHERE id=?1", params![id, status, db::now_utc()])
        .map_err(io)?;
    Ok(())
}

pub fn default_profile(conn: &Connection) -> Result<String, String> {
    if let Some(id) = conn.query_row("SELECT id FROM profiles ORDER BY created_at LIMIT 1", [], |r| r.get(0)).optional().map_err(io)? {
        return Ok(id);
    }
    conn.execute("INSERT INTO profiles(id, name, created_at) VALUES ('me', 'Me', ?1)", [db::now_utc()]).map_err(io)?;
    Ok("me".into())
}

pub(crate) fn course_id_for(subject: &str) -> String {
    let slug: String = subject
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .take(5)
        .collect::<Vec<_>>()
        .join("-");
    format!("{}-{:x}", if slug.is_empty() { "course".into() } else { slug }, chrono::Utc::now().timestamp_millis() & 0xffffff)
}

/// Step 1: the learner names a subject. Claude writes the intake questions.
pub fn create(conn: &Connection, subject: &str, notes: &str) -> Result<String, String> {
    let subject = subject.trim();
    if subject.is_empty() {
        return Err("Name a subject first.".into());
    }
    let profile = default_profile(conn)?;
    let id = course_id_for(subject);
    let now = db::now_utc();
    conn.execute(
        "INSERT INTO courses(id, profile_id, title, subject, notes, status, created_at, updated_at)
         VALUES (?1,?2,?3,?3,?4,'intake',?5,?5)",
        params![id, profile, subject, notes, now],
    )
    .map_err(io)?;
    jobs::enqueue_with(conn, Some(&id), "intake", None, jobs::PRIORITY_INTERACTIVE, &prompts::intake(subject, notes)).map_err(io)?;
    Ok(id)
}

fn course_text(conn: &Connection, id: &str) -> Result<(String, String, Option<String>, Option<String>), String> {
    conn.query_row("SELECT subject, coalesce(notes,''), intake_json, bundle_choice FROM courses WHERE id=?1", [id], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })
    .map_err(io)
}

fn queue_plan(conn: &Connection, id: &str) -> Result<(), String> {
    let (subject, notes, answers, bundle) = course_text(conn, id)?;
    let answers: Value = answers.and_then(|a| serde_json::from_str(&a).ok()).unwrap_or(Value::Null);
    set_status(conn, id, "scoping")?;
    let mut req = prompts::plan(&subject, &notes, &answers, bundle.as_deref());
    materials::attach(conn, id, &mut req, materials::Use::Plan)?;
    jobs::enqueue_with(conn, Some(id), "plan", None, jobs::PRIORITY_INTERACTIVE, &req).map_err(io)?;
    Ok(())
}

/// Step 2: the learner answers the intake questions. Claude plans the course and its readiness report.
pub fn answer_intake(conn: &Connection, id: &str, answers: &Value) -> Result<(), String> {
    conn.execute("UPDATE courses SET intake_json=?2 WHERE id=?1", params![id, answers.to_string()]).map_err(io)?;
    queue_plan(conn, id)
}

/// The plan found a bundle of courses; the learner picked how to take it. Re-plan with that choice.
pub fn choose_bundle(conn: &Connection, id: &str, choice: &str) -> Result<(), String> {
    if !matches!(choice, "combined" | "first" | "sequence") {
        return Err("Unknown choice.".into());
    }
    conn.execute("UPDATE courses SET bundle_choice=?2 WHERE id=?1", params![id, choice]).map_err(io)?;
    queue_plan(conn, id)
}

pub fn plan_of(conn: &Connection, id: &str) -> Result<Plan, String> {
    let s: Option<String> = conn.query_row("SELECT plan_json FROM courses WHERE id=?1", [id], |r| r.get(0)).map_err(io)?;
    serde_json::from_str(&s.ok_or("No plan yet.")?).map_err(|e| e.to_string())
}

/// Step 3: the learner accepted the readiness report. Compile everything: sources, then units.
pub fn approve(
    conn: &Connection,
    id: &str,
    start: NaiveDate,
    late_policy: &schedule::LatePolicy,
    strictness: schedule::Strictness,
    on_transcript: bool,
) -> Result<(), String> {
    let plan = plan_of(conn, id)?;
    conn.execute(
        "UPDATE courses SET title=?2, mode=?3, late_policy=?4, on_transcript=?5, readiness_json=?6, starts_at=?7, strictness=?8
         WHERE id=?1",
        params![
            id,
            plan.title,
            if plan.mode == "online" { "online" } else { "offline" },
            serde_json::to_string(late_policy).unwrap(),
            on_transcript,
            serde_json::to_string(&plan.readiness).unwrap(),
            start.to_string(),
            strictness.as_str()
        ],
    )
    .map_err(io)?;
    conn.execute("DELETE FROM units WHERE course_id=?1", [id]).map_err(io)?;
    for (i, u) in plan.units.iter().enumerate() {
        conn.execute(
            "INSERT INTO units(id, course_id, seq, title, summary, unit_key, week) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![format!("{id}:{}", u.key), id, i as i64, u.title, u.topics.join(", "), u.key, u.week],
        )
        .map_err(io)?;
    }
    set_status(conn, id, "compiling")?;
    jobs::enqueue_with(conn, Some(id), "sources", None, jobs::PRIORITY_COMPILE, &prompts::sources(&plan)).map_err(io)?;
    Ok(())
}

fn sources_of(conn: &Connection, id: &str) -> Result<Vec<SourceEntry>, String> {
    let mut st = conn.prepare("SELECT url, title, licence, attribution, free, text_ref FROM sources WHERE course_id=?1").map_err(io)?;
    let rows = st
        .query_map([id], |r| {
            Ok(SourceEntry {
                url: r.get(0)?,
                title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                licence: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                attribution: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                free: r.get(4)?,
                unit_keys: r.get::<_, Option<String>>(5)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(),
                note: String::new(),
            })
        })
        .map_err(io)?;
    rows.collect::<Result<_, _>>().map_err(io)
}

/// Queue a unit's first step, its lesson; the graded work follows once the lesson is in (see `on_job_done`).
fn queue_unit(conn: &Connection, id: &str, key: &str, feedback: Option<&str>) -> Result<(), String> {
    let plan = plan_of(conn, id)?;
    let srcs = sources_of(conn, id)?;
    let mut req = prompts::unit_lesson(&plan, &srcs, key, feedback);
    materials::attach(conn, id, &mut req, materials::Use::Write)?;
    jobs::enqueue_with(conn, Some(id), "lesson", Some(key), jobs::PRIORITY_COMPILE, &req).map_err(io)?;
    conn.execute("UPDATE units SET state='pending' WHERE course_id=?1 AND unit_key=?2", params![id, key]).map_err(io)?;
    Ok(())
}

/// The reviewer's major problems, as feedback for the next draft (None when there are none).
fn major_feedback(v: &Validation) -> Option<String> {
    let major: Vec<String> =
        v.issues.iter().filter(|i| i.severity == "major").map(|i| format!("- {} {}: {}", i.item_key, i.question_id, i.problem)).collect();
    (!major.is_empty()).then(|| major.join("\n"))
}

/// Feedback from the unit's last check before `job_id`, so a redraft's graded work gets it as well as its lesson.
fn feedback_before(conn: &Connection, id: &str, key: &str, job_id: i64) -> Result<Option<String>, String> {
    let s: Option<String> = conn
        .query_row(
            "SELECT result_json FROM jobs WHERE course_id=?1 AND kind='validate' AND unit_key=?2 AND status='done' AND id<?3
             ORDER BY id DESC LIMIT 1",
            params![id, key, job_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?
        .flatten();
    Ok(s.and_then(|s| serde_json::from_str::<Validation>(&s).ok()).as_ref().and_then(major_feedback))
}

/// The lesson the graded-work job `job_id` was written against.
fn lesson_before(conn: &Connection, id: &str, key: &str, job_id: i64) -> Result<Lesson, String> {
    let s: Option<String> = conn
        .query_row(
            "SELECT result_json FROM jobs WHERE course_id=?1 AND kind='lesson' AND unit_key=?2 AND status='done' AND id<?3
             ORDER BY id DESC LIMIT 1",
            params![id, key, job_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?
        .flatten();
    let s = s.ok_or(format!("unit {key} has no lesson to go with its graded work"))?;
    let d: LessonDraft = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    Ok(d.lesson)
}

fn unusable(what: &str, problem: &str) -> String {
    format!("Claude returned an unusable {what} ({problem}), so nothing was saved. Retry to write it again.")
}

/// How many unit drafts have been queued for this unit (to allow one regeneration after validation).
fn unit_attempts(conn: &Connection, id: &str, key: &str) -> Result<i64, String> {
    conn.query_row("SELECT count(*) FROM jobs WHERE course_id=?1 AND kind='unit' AND unit_key=?2", params![id, key], |r| r.get(0))
        .map_err(io)
}

/// A job finished successfully: store its result and queue what comes next.
/// Returns a notice for the learner when something worth a toast happened.
pub fn on_job_done(conn: &Connection, paths: &AppPaths, sealer: &Sealer, job_id: i64, model: &str) -> Result<Option<schedule::Notice>, String> {
    let (course, kind, unit_key) = jobs::owner(conn, job_id).map_err(io)?;
    let Some(id) = course else { return Ok(None) };
    let value = jobs::result(conn, job_id).map_err(io)?.ok_or("job has no result")?;
    match kind.as_str() {
        "intake" => {
            let q: IntakeQuestions = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            conn.execute("UPDATE courses SET questions_json=?2 WHERE id=?1", params![id, serde_json::to_string(&q).unwrap()]).map_err(io)?;
            set_status(conn, &id, "answering")?;
        }
        "plan" => {
            let p: Plan = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            if p.units.is_empty() {
                return Err("The plan had no units.".into());
            }
            conn.execute("UPDATE courses SET plan_json=?2, title=?3 WHERE id=?1", params![id, value.to_string(), p.title]).map_err(io)?;
            set_status(conn, &id, "review")?;
            return Ok(Some(schedule::Notice { title: "Course plan ready".into(), body: format!("{}: review the readiness report.", p.title) }));
        }
        "sources" => {
            let list: SourceList = serde_json::from_value(value).map_err(|e| e.to_string())?;
            let now = db::now_utc();
            conn.execute("DELETE FROM sources WHERE course_id=?1", [&id]).map_err(io)?;
            for (i, s) in list.sources.iter().enumerate() {
                // unit keys ride in text_ref until local download/extraction (stage 5) fills it with a real path.
                conn.execute(
                    "INSERT OR IGNORE INTO sources(id, course_id, url, title, licence, attribution, free, text_ref, fetched_at)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![format!("{id}:src{i}"), id, s.url, s.title, s.licence, s.attribution, s.free, serde_json::to_string(&s.unit_keys).unwrap(), now],
                )
                .map_err(io)?;
            }
            let plan = plan_of(conn, &id)?;
            for u in &plan.units {
                queue_unit(conn, &id, &u.key, None)?;
            }
        }
        "lesson" => {
            let key = unit_key.ok_or("lesson job without unit")?;
            let draft: LessonDraft = serde_json::from_value(value).map_err(|e| e.to_string())?;
            if let Some(p) = prompts::lesson_problem(&draft.lesson) {
                return Err(unusable("lesson", &p));
            }
            let plan = plan_of(conn, &id)?;
            let srcs = sources_of(conn, &id)?;
            let fb = feedback_before(conn, &id, &key, job_id)?;
            let mut req = prompts::unit_items(&plan, &srcs, &key, &draft.lesson, fb.as_deref());
            materials::attach(conn, &id, &mut req, materials::Use::Write)?;
            jobs::enqueue_with(conn, Some(&id), "unit", Some(&key), jobs::PRIORITY_COMPILE, &req).map_err(io)?;
        }
        "unit" => {
            let key = unit_key.ok_or("unit job without unit")?;
            let draft: ItemsDraft = serde_json::from_value(value).map_err(|e| e.to_string())?;
            if let Some(p) = prompts::items_problem(&draft.items) {
                return Err(unusable("unit", &p));
            }
            let lesson = match draft.lesson {
                Some(l) => l,
                None => lesson_before(conn, &id, &key, job_id)?,
            };
            if let Some(p) = prompts::lesson_problem(&lesson) {
                return Err(unusable("lesson", &p));
            }
            let content = UnitContent { lesson, items: draft.items };
            let dir = paths.ensure_course(&id).map_err(|e| e.to_string())?;
            // Contains answer keys, so it's sealed.
            sealer.write_json(&dir.join("units").join(format!("{key}.json")), &content, true).map_err(|e| e.to_string())?;
            conn.execute("UPDATE units SET state='generated' WHERE course_id=?1 AND unit_key=?2", params![id, key]).map_err(io)?;
            let plan = plan_of(conn, &id)?;
            jobs::enqueue_with(conn, Some(&id), "validate", Some(&key), jobs::PRIORITY_COMPILE, &prompts::validate(&plan, &key, &content)).map_err(io)?;
        }
        "validate" => {
            let key = unit_key.ok_or("validate job without unit")?;
            let v: Validation = serde_json::from_value(value).map_err(|e| e.to_string())?;
            if let Some(fb) = major_feedback(&v)
                && unit_attempts(conn, &id, &key)? < 2
            {
                queue_unit(conn, &id, &key, Some(&fb))?;
                return Ok(None);
            }
            let warnings: Vec<String> = v.issues.iter().map(|i| format!("{} ({}): {}", i.item_key, i.severity, i.problem)).collect();
            conn.execute(
                "UPDATE units SET state='validated', warnings=?3 WHERE course_id=?1 AND unit_key=?2",
                params![id, key, serde_json::to_string(&warnings).unwrap()],
            )
            .map_err(io)?;
            let left: i64 = conn
                .query_row("SELECT count(*) FROM units WHERE course_id=?1 AND state != 'validated'", [&id], |r| r.get(0))
                .map_err(io)?;
            if left == 0 {
                return seal_and_start(conn, paths, sealer, &id).map(Some);
            }
        }
        "review" => {
            let item = unit_key.ok_or("review job without item")?;
            super::review::on_done(conn, &item, &value)?;
        }
        "mark" => {
            let sub = unit_key.ok_or("mark job without submission")?;
            let item = super::marking::on_mark_done(conn, &sub, &value, model)?;
            let title: String = conn.query_row("SELECT title FROM items WHERE id=?1", [&item], |r| r.get(0)).map_err(io)?;
            return Ok(Some(schedule::Notice { title: "Marks returned".into(), body: title }));
        }
        _ => {}
    }
    Ok(None)
}

/// Every unit is generated and checked: build the schedule and start the course.
pub(crate) fn seal_and_start(conn: &Connection, paths: &AppPaths, sealer: &Sealer, id: &str) -> Result<schedule::Notice, String> {
    let plan = plan_of(conn, id)?;
    let start_s: String = conn.query_row("SELECT starts_at FROM courses WHERE id=?1", [id], |r| r.get(0)).map_err(io)?;
    let start = NaiveDate::parse_from_str(&start_s[..10.min(start_s.len())], "%Y-%m-%d").map_err(|e| e.to_string())?;
    let n = schedule::build(conn, paths, sealer, id, &plan, start).map_err(|e| e.to_string())?;
    set_status(conn, id, "active")?;
    Ok(schedule::Notice { title: "Course ready".into(), body: format!("{}: {n} items scheduled from {start}.", plan.title) })
}

/// A job gave up. Record why on the course (or leave the submission waiting, for marking).
pub fn on_job_failed(conn: &Connection, job_id: i64) -> Result<(), String> {
    let (course, kind, unit_key) = jobs::owner(conn, job_id).map_err(io)?;
    let Some(id) = course else { return Ok(()) };
    let err: Option<String> = conn.query_row("SELECT error FROM jobs WHERE id=?1", [job_id], |r| r.get(0)).map_err(io)?;
    // a review reply that failed only concerns that conversation, not the whole course
    if kind == "review" {
        if let Some(item) = unit_key {
            super::review::on_failed(conn, &item, err.as_deref().unwrap_or("unknown error"))?;
        }
        return Ok(());
    }
    conn.execute(
        "UPDATE courses SET error=?2, updated_at=?3 WHERE id=?1",
        params![id, format!("{kind} step failed: {}", err.unwrap_or_default()), db::now_utc()],
    )
    .map_err(io)?;
    Ok(())
}

/// Re-queue a course's failed jobs.
/// A unit job from an older version (lesson and graded work in one call, which tends to time out) isn't re-run:
/// the unit is rebuilt in two steps instead. A failed lesson is rebuilt too, so it picks up the current prompt.
/// So is any unit left unfinished with nothing queued for it.
pub fn retry(conn: &Connection, id: &str) -> Result<usize, String> {
    conn.execute(
        "UPDATE jobs SET status='cancelled', updated_at=?2 WHERE course_id=?1 AND kind='lesson' AND status='failed'",
        params![id, db::now_utc()],
    )
    .map_err(io)?;
    let failed_units: Vec<(i64, String)> = conn
        .prepare("SELECT id, request_json FROM jobs WHERE course_id=?1 AND kind='unit' AND status='failed'")
        .and_then(|mut st| st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(io)?;
    for (job, req) in failed_units {
        let req: Value = serde_json::from_str(&req).unwrap_or(Value::Null);
        if req.pointer("/schema/properties/lesson").is_some() {
            conn.execute("UPDATE jobs SET status='cancelled', updated_at=?2 WHERE id=?1", params![job, db::now_utc()]).map_err(io)?;
        }
    }
    let n = conn
        .execute(
            "UPDATE jobs SET status='queued', attempts=0, error=NULL, next_attempt_at=NULL, updated_at=?2
             WHERE course_id=?1 AND status='failed'",
            params![id, db::now_utc()],
        )
        .map_err(io)?;
    let rebuilt = requeue_stalled_units(conn, id)?;
    conn.execute("UPDATE courses SET error=NULL WHERE id=?1", [id]).map_err(io)?;
    Ok(n + rebuilt)
}

/// While compiling, queue a fresh build for every unfinished unit that has no work queued, running or waiting.
fn requeue_stalled_units(conn: &Connection, id: &str) -> Result<usize, String> {
    let (status, sources_done): (String, i64) = conn
        .query_row(
            "SELECT status, (SELECT count(*) FROM jobs WHERE course_id=?1 AND kind='sources' AND status='done') FROM courses WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(io)?;
    if status != "compiling" || sources_done == 0 {
        return Ok(0);
    }
    let stalled: Vec<String> = conn
        .prepare(
            "SELECT unit_key FROM units u WHERE course_id=?1 AND state != 'validated' AND NOT EXISTS (
               SELECT 1 FROM jobs j WHERE j.course_id=u.course_id AND j.unit_key=u.unit_key
                 AND j.kind IN ('lesson','unit','validate') AND j.status IN ('queued','running','waiting_usage'))
             ORDER BY seq",
        )
        .and_then(|mut st| st.query_map([id], |r| r.get(0))?.collect())
        .map_err(io)?;
    for key in &stalled {
        queue_unit(conn, id, key, None)?;
    }
    Ok(stalled.len())
}

/// Remove a course and its files. Its finished archive in Documents (if any) is kept.
pub fn delete(conn: &Connection, paths: &AppPaths, id: &str) -> Result<(), String> {
    conn.execute("UPDATE jobs SET status='cancelled' WHERE course_id=?1 AND status IN ('queued','waiting_usage')", [id]).map_err(io)?;
    conn.execute("DELETE FROM transcript_entries WHERE course_id=?1", [id]).map_err(io)?;
    conn.execute("DELETE FROM courses WHERE id=?1", [id]).map_err(io)?;
    let dir = paths.course_dir(id);
    if dir.starts_with(paths.courses_dir()) && dir.is_dir() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::marking;
    use crate::course::schedule::{LatePolicy, Strictness, tick};
    use chrono::{Duration, Utc};
    use serde_json::json;

    /// Pretend Claude answered the oldest queued job with `value`.
    fn answer(conn: &Connection, paths: &AppPaths, sealer: &Sealer, value: Value) -> Option<schedule::Notice> {
        let (id, _req) = jobs::claim_next(conn, Utc::now()).unwrap().expect("a queued job");
        let out = crate::claude::StageOutput { value, usage: Default::default(), model: "test-model".into() };
        jobs::finish(conn, id, "test", &Ok(out), Utc::now()).unwrap();
        on_job_done(conn, paths, sealer, id, "test-model").unwrap()
    }

    fn status(conn: &Connection, id: &str) -> String {
        conn.query_row("SELECT status FROM courses WHERE id=?1", [id], |r| r.get(0)).unwrap()
    }

    fn unit_json(key: &str, exam: bool) -> Value {
        let mut items = vec![
            json!({"key": format!("{key}-quiz"), "kind":"quiz","title":"Quiz","module":"quiz","instructions":"Answer.",
                "questions":[{"id":"q1","prompt":"2+2?","type":"numeric","options":[],"points":2},
                             {"id":"q2","prompt":"Capital?","type":"mcq","options":["Paris","Rome"],"points":2}],
                "rubric":[], "answer_key":[{"question_id":"q1","answer":"4","explanation":"","tolerance":0},
                                           {"question_id":"q2","answer":"Paris","explanation":"","tolerance":0}],
                "due_days":3}),
            json!({"key": format!("{key}-hw"), "kind":"homework","title":"Homework","module":"written","instructions":"Explain.",
                "questions":[{"id":"h1","prompt":"Explain waves","type":"long","options":[],"points":10}],
                "rubric":[{"criterion":"clarity","points":10,"description":""}],
                "answer_key":[{"question_id":"h1","answer":"...","explanation":"","tolerance":0}], "due_days":7}),
        ];
        if exam {
            items.push(json!({"key": format!("{key}-exam"), "kind":"exam","title":"Final exam","module":"written","instructions":"Exam.",
                "questions":[{"id":"e1","prompt":"Derive","type":"long","options":[],"points":20}],
                "rubric":[{"criterion":"method","points":20,"description":""}],
                "answer_key":[{"question_id":"e1","answer":"...","explanation":"","tolerance":0}], "due_days":2}));
        }
        json!({"items": items})
    }

    fn lesson_json(key: &str) -> Value {
        let body = "Explanation with a worked example. ".repeat(60);
        json!({"lesson":{"title": format!("Lesson {key}"),"markdown": format!("{body}\n\n## Summary\n\n- point"),"est_minutes":30,"sources_used":[]}})
    }

    /// A course with its plan approved and sources found: lesson jobs for u01 and u02 are queued.
    fn compiling_course(conn: &Connection, paths: &AppPaths, sealer: &Sealer) -> String {
        let id = create(conn, "Quantum mechanics 1", "").unwrap();
        answer(conn, paths, sealer, json!({"questions":[{"id":"goal","text":"Goal?","kind":"text","options":[]}]}));
        answer_intake(conn, &id, &json!({"goal":"learn"})).unwrap();
        answer(conn, paths, sealer, crate::course::prompts::tests::sample_plan());
        let start = (Utc::now() - Duration::days(1)).date_naive();
        approve(conn, &id, start, &LatePolicy::Penalty { per_day: 10.0, max_days: 2 }, Strictness::Structured, true).unwrap();
        answer(conn, paths, sealer, json!({"sources":[{"url":"https://openstax.org/x","title":"OpenStax","licence":"CC BY 4.0",
            "attribution":"OpenStax","free":true,"unit_keys":["u01","u02"],"note":""}]}));
        id
    }

    fn setup() -> (tempfile::TempDir, AppPaths, Connection, Sealer) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::rooted(&tmp.path().join("l"), &tmp.path().join("d"));
        paths.ensure().unwrap();
        let conn = db::open_in_memory().unwrap();
        let sealer = Sealer::load(&conn).unwrap();
        (tmp, paths, conn, sealer)
    }

    /// Like `answer`, but returns what `on_job_done` said (the worker marks the job failed on Err).
    fn try_answer(conn: &Connection, paths: &AppPaths, sealer: &Sealer, value: Value) -> (i64, Result<Option<schedule::Notice>, String>) {
        let (id, _req) = jobs::claim_next(conn, Utc::now()).unwrap().expect("a queued job");
        let out = crate::claude::StageOutput { value, usage: Default::default(), model: "test-model".into() };
        jobs::finish(conn, id, "test", &Ok(out), Utc::now()).unwrap();
        (id, on_job_done(conn, paths, sealer, id, "test-model"))
    }

    fn next_kind(conn: &Connection) -> Option<(String, String)> {
        conn.query_row("SELECT kind, unit_key FROM jobs WHERE status='queued' ORDER BY priority DESC, id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .unwrap()
    }

    #[test]
    fn whole_course_lifecycle() {
        let (_tmp, paths, conn, sealer) = setup();

        let id = create(&conn, "Quantum mechanics 1", "").unwrap();
        assert_eq!(status(&conn, &id), "intake");
        answer(&conn, &paths, &sealer, json!({"questions":[{"id":"goal","text":"Goal?","kind":"text","options":[]}]}));
        assert_eq!(status(&conn, &id), "answering");

        answer_intake(&conn, &id, &json!({"goal":"learn"})).unwrap();
        assert_eq!(status(&conn, &id), "scoping");
        answer(&conn, &paths, &sealer, crate::course::prompts::tests::sample_plan());
        assert_eq!(status(&conn, &id), "review");

        let start = (Utc::now() - Duration::days(1)).date_naive();
        approve(&conn, &id, start, &LatePolicy::Penalty { per_day: 10.0, max_days: 2 }, Strictness::Structured, true).unwrap();
        assert_eq!(status(&conn, &id), "compiling");
        answer(&conn, &paths, &sealer, json!({"sources":[{"url":"https://openstax.org/x","title":"OpenStax","licence":"CC BY 4.0",
            "attribution":"OpenStax","free":true,"unit_keys":["u01","u02"],"note":""}]}));
        // Each unit: its lesson, then its graded work, then a check. u01's check reports a major issue once -> redrafted.
        answer(&conn, &paths, &sealer, lesson_json("u01"));
        answer(&conn, &paths, &sealer, lesson_json("u02"));
        answer(&conn, &paths, &sealer, unit_json("u01", false));
        answer(&conn, &paths, &sealer, unit_json("u02", true));
        answer(&conn, &paths, &sealer, json!({"ok":false,"issues":[{"item_key":"u01-quiz","question_id":"q1","problem":"wrong","severity":"major"}]}));
        answer(&conn, &paths, &sealer, json!({"ok":true,"issues":[]})); // u02 validated
        assert_eq!(next_kind(&conn), Some(("lesson".into(), "u01".into()))); // the redraft starts with the lesson
        answer(&conn, &paths, &sealer, lesson_json("u01"));
        // The redraft's graded work is told what the reviewer found.
        let (_, req) = jobs::claim_next(&conn, Utc::now()).unwrap().unwrap();
        assert!(req.prompt.contains("u01-quiz q1: wrong"));
        conn.execute("UPDATE jobs SET status='queued' WHERE status='running'", []).unwrap();
        answer(&conn, &paths, &sealer, unit_json("u01", false)); // regenerated u01
        let n = answer(&conn, &paths, &sealer, json!({"ok":true,"issues":[]})).expect("course ready notice");
        assert!(n.title.contains("ready"));
        assert_eq!(status(&conn, &id), "active");

        // Weights: homework 0.4, quiz 0.2, exam 0.4 -> sum of item weights is 1.
        let w: f64 = conn.query_row("SELECT sum(weight) FROM items WHERE course_id=?1", [&id], |r| r.get(0)).unwrap();
        assert!((w - 1.0).abs() < 1e-9, "{w}");
        // Exam content is sealed on disk; the quiz isn't.
        let exam_ref: String = conn.query_row("SELECT content_ref FROM items WHERE course_id=?1 AND kind='exam'", [&id], |r| r.get(0)).unwrap();
        assert!(std::fs::read(paths.course_dir(&id).join(&exam_ref)).unwrap().starts_with(b"SSv1"));

        // Week 1 releases now (start was yesterday).
        let notes = tick(&conn, Utc::now()).unwrap();
        assert!(notes.iter().any(|n| n.title.starts_with("New lesson")));
        let quiz: String = conn.query_row("SELECT id FROM items WHERE course_id=?1 AND kind='quiz' AND state='open' LIMIT 1", [&id], |r| r.get(0)).unwrap();
        let out = marking::submit(&conn, &paths, &sealer, &quiz, "", &json!({"q1":"4","q2":"Rome"}), &[], Utc::now()).unwrap();
        assert_eq!(out.status, "marked");
        let pct: f64 = conn.query_row("SELECT percent FROM marks WHERE item_id=?1", [&quiz], |r| r.get(0)).unwrap();
        assert_eq!(pct, 50.0);
        assert!(marking::submit(&conn, &paths, &sealer, &quiz, "", &json!({"q1":"4"}), &[], Utc::now()).is_err()); // only once

        // Written homework goes to Claude; pretend Claude marked it 8/10, submitted on time.
        let hw: String = conn.query_row("SELECT id FROM items WHERE course_id=?1 AND kind='homework' AND state='open' LIMIT 1", [&id], |r| r.get(0)).unwrap();
        let out = marking::submit(&conn, &paths, &sealer, &hw, "Waves wave.", &json!({}), &[], Utc::now()).unwrap();
        assert_eq!(out.status, "queued");
        let n = answer(&conn, &paths, &sealer, json!({"lines":[{"criterion":"clarity","awarded":8,"possible":10,"comment":"ok"}],"overall_comment":"Good","revise":[]}));
        assert_eq!(n.unwrap().title, "Marks returned");
        let g = marking::grades(&conn, &id).unwrap();
        assert!(g.current.is_some() && !g.complete);

        // Far in the future everything is released and every unsubmitted item is missed -> course completes.
        let later = Utc::now() + Duration::days(60);
        tick(&conn, later).unwrap();
        tick(&conn, later).unwrap();
        let archive = marking::maybe_complete(&conn, &paths, &sealer, &id).unwrap().expect("completed");
        assert_eq!(status(&conn, &id), "completed");
        assert!(archive.join("00 Course summary.md").is_file());
        assert!(archive.join("05 Reference list.md").is_file());
        let on_transcript: i64 = conn.query_row("SELECT count(*) FROM transcript_entries WHERE course_id=?1", [&id], |r| r.get(0)).unwrap();
        assert_eq!(on_transcript, 1);
    }

    /// Builds demo data for README screenshots from saved stage outputs (1-intake.json, 2-plan.json,
    /// 3-sources.json, 4-unit.json, as written by `live_compile_stages`). Makes two separate homes for
    /// `SELFSEMESTER_HOME`: `<out>/review` (a plan waiting for approval) and `<out>/active` (a running course).
    /// `SS_DEMO_DATA=<stage outputs> SS_DEMO_OUT=<dir> cargo test --lib -- --ignored seed_demo`
    #[test]
    #[ignore]
    fn seed_demo() {
        let data = std::path::PathBuf::from(std::env::var("SS_DEMO_DATA").expect("SS_DEMO_DATA"));
        let out = std::path::PathBuf::from(std::env::var("SS_DEMO_OUT").expect("SS_DEMO_OUT"));
        let load = |f: &str| -> Value { serde_json::from_str(&std::fs::read_to_string(data.join(f)).unwrap()).unwrap() };
        let (intake, plan, sources, unit) = (load("1-intake.json"), load("2-plan.json"), load("3-sources.json"), load("4-unit.json"));
        let answers = json!({"goal":"Use Git for my own personal projects","level":"Never used either","hours_per_week":"3",
            "finish_date":"2026-11-12","equipment":"Windows","git_installed":"Git is installed","online_offline":"Mostly online",
            "remote_hosting":"Willing to create one"});

        let home = |name: &str| {
            let h = out.join(name);
            let _ = std::fs::remove_dir_all(&h);
            let paths = AppPaths::rooted(&h.join("AppData"), &h.join("Documents"));
            paths.ensure().unwrap();
            let conn = db::open(&paths.db_file()).unwrap();
            let sealer = Sealer::load(&conn).unwrap();
            (paths, conn, sealer)
        };

        // 1. A plan waiting for review: shows the readiness report.
        let (paths, conn, sealer) = home("review");
        let id = create(&conn, "Git basics", "Keep it to one week.").unwrap();
        answer(&conn, &paths, &sealer, intake.clone());
        answer_intake(&conn, &id, &answers).unwrap();
        answer(&conn, &paths, &sealer, plan.clone());
        drop(conn);

        // 2. A course part way through building (first unit written, waiting to be checked). Run the app with
        //    SELFSEMESTER_NO_CLAUDE=1 so it stays there.
        let (paths, conn, sealer) = home("building");
        let id = create(&conn, "Git basics", "Keep it to one week.").unwrap();
        answer(&conn, &paths, &sealer, intake.clone());
        answer_intake(&conn, &id, &answers).unwrap();
        answer(&conn, &paths, &sealer, plan.clone());
        approve(&conn, &id, Utc::now().date_naive(), &LatePolicy::LockZero, Strictness::Structured, true).unwrap();
        answer(&conn, &paths, &sealer, sources.clone());
        answer(&conn, &paths, &sealer, unit.clone());
        drop(conn);

        // 3. A running course built from the first unit, with the quiz already taken.
        let (paths, conn, sealer) = home("active");
        let mut one_unit = plan.clone();
        one_unit["units"] = json!([plan["units"][0].clone()]);
        let id = create(&conn, "Git basics", "Keep it to one week.").unwrap();
        answer(&conn, &paths, &sealer, intake);
        answer_intake(&conn, &id, &answers).unwrap();
        answer(&conn, &paths, &sealer, one_unit);
        let start = (Utc::now() - Duration::days(1)).date_naive();
        approve(&conn, &id, start, &LatePolicy::Penalty { per_day: 10.0, max_days: 2 }, Strictness::Structured, true).unwrap();
        answer(&conn, &paths, &sealer, sources);
        answer(&conn, &paths, &sealer, unit.clone());
        answer(&conn, &paths, &sealer, json!({"ok": true, "issues": [{"item_key":"u01-assign","question_id":"a2",
            "problem":"Rubric points for the setup steps could be split more clearly.","severity":"minor"}]}));
        tick(&conn, Utc::now()).unwrap();
        // Take the quiz: right answers for the first seven questions, wrong for the rest.
        let quiz = unit["items"].as_array().unwrap().iter().find(|i| i["module"] == "quiz").unwrap();
        let mut given = serde_json::Map::new();
        for (n, k) in quiz["answer_key"].as_array().unwrap().iter().enumerate() {
            let a = if n < 7 { k["answer"].as_str().unwrap().to_string() } else { "0".into() };
            given.insert(k["question_id"].as_str().unwrap().into(), json!(a));
        }
        let quiz_id: String = conn
            .query_row("SELECT id FROM items WHERE course_id=?1 AND module='quiz'", [&id], |r| r.get(0))
            .unwrap();
        marking::submit(&conn, &paths, &sealer, &quiz_id, "", &Value::Object(given), &[], Utc::now()).unwrap();
        println!("demo homes in {}", out.display());
    }

    #[test]
    fn placeholder_drafts_fail_and_never_replace_a_unit() {
        let (_tmp, paths, conn, sealer) = setup();
        let id = compiling_course(&conn, &paths, &sealer);
        // A stub lesson fails its job: no graded-work job is queued for it.
        let stub = json!({"lesson":{"title":"test","markdown":"PLACEHOLDER","est_minutes":480,"sources_used":[]}});
        let (_, r) = try_answer(&conn, &paths, &sealer, stub);
        assert!(r.unwrap_err().contains("unusable lesson"));
        let n: i64 = conn.query_row("SELECT count(*) FROM jobs WHERE kind='unit' AND unit_key='u01'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        // Empty graded work fails too, and nothing is sealed or marked generated.
        answer(&conn, &paths, &sealer, lesson_json("u02"));
        let (_, r) = try_answer(&conn, &paths, &sealer, json!({"items": []}));
        assert!(r.unwrap_err().contains("no graded work"));
        assert!(!paths.course_dir(&id).join("units").join("u02.json").exists());
        let st: String = conn.query_row("SELECT state FROM units WHERE course_id=?1 AND unit_key='u02'", [&id], |r| r.get(0)).unwrap();
        assert_eq!(st, "pending");
    }

    #[test]
    fn retry_rebuilds_old_style_and_stalled_units() {
        let (_tmp, paths, conn, sealer) = setup();
        let id = compiling_course(&conn, &paths, &sealer);
        // u01 finishes. u02 is an old one-call unit job that keeps timing out.
        answer(&conn, &paths, &sealer, lesson_json("u01"));
        conn.execute("UPDATE jobs SET status='cancelled' WHERE kind='lesson' AND unit_key='u02'", []).unwrap();
        let plan = plan_of(&conn, &id).unwrap();
        let mut old = crate::course::prompts::unit_lesson(&plan, &[], "u02", None);
        old.schema = json!({"type":"object","properties":{"lesson":{},"items":{}}});
        let old_job = jobs::enqueue_with(&conn, Some(&id), "unit", Some("u02"), jobs::PRIORITY_COMPILE, &old).unwrap();
        conn.execute("UPDATE jobs SET status='failed', error='Claude Code timed out after 1200 s' WHERE id=?1", [old_job]).unwrap();
        answer(&conn, &paths, &sealer, unit_json("u01", false));
        answer(&conn, &paths, &sealer, json!({"ok":true,"issues":[]}));
        // Retry cancels the old job and starts u02 again from its lesson.
        assert_eq!(retry(&conn, &id).unwrap(), 1);
        assert_eq!(jobs::get(&conn, old_job).unwrap().unwrap().status, "cancelled");
        assert_eq!(next_kind(&conn), Some(("lesson".into(), "u02".into())));
        // A unit marked validated by mistake can be reset to pending, and Retry rebuilds it too.
        conn.execute("UPDATE units SET state='pending' WHERE course_id=?1 AND unit_key='u01'", [&id]).unwrap();
        assert_eq!(retry(&conn, &id).unwrap(), 1);
        // Nothing is queued twice.
        assert_eq!(retry(&conn, &id).unwrap(), 0);
        let lessons: i64 = conn.query_row("SELECT count(*) FROM jobs WHERE kind='lesson' AND status='queued'", [], |r| r.get(0)).unwrap();
        assert_eq!(lessons, 2);
        // A failed lesson is rebuilt from the current prompt rather than re-run as stored.
        conn.execute("UPDATE jobs SET status='failed', request_json='{}' WHERE kind='lesson' AND unit_key='u02' AND status='queued'", []).unwrap();
        assert_eq!(retry(&conn, &id).unwrap(), 1);
        let req: String = conn
            .query_row("SELECT request_json FROM jobs WHERE kind='lesson' AND unit_key='u02' AND status='queued'", [], |r| r.get(0))
            .unwrap();
        assert!(req.contains("NOW WRITE THE LESSON"));
    }

    #[test]
    fn bundle_choice_replans() {
        let conn = db::open_in_memory().unwrap();
        let id = create(&conn, "QM 1, 2 and 3", "").unwrap();
        choose_bundle(&conn, &id, "first").unwrap();
        assert_eq!(status(&conn, &id), "scoping");
        assert!(choose_bundle(&conn, &id, "weird").is_err());
    }

    #[test]
    fn failure_sets_error_and_retry_clears_it() {
        let conn = db::open_in_memory().unwrap();
        let id = create(&conn, "Godot", "").unwrap();
        let (job, _) = jobs::claim_next(&conn, Utc::now()).unwrap().unwrap();
        jobs::finish(&conn, job, "sonnet", &Err(crate::claude::RunError::NotSignedIn), Utc::now()).unwrap();
        on_job_failed(&conn, job).unwrap();
        let err: Option<String> = conn.query_row("SELECT error FROM courses WHERE id=?1", [&id], |r| r.get(0)).unwrap();
        assert!(err.unwrap().contains("intake step failed"));
        assert_eq!(retry(&conn, &id).unwrap(), 1);
        assert!(jobs::claim_next(&conn, Utc::now()).unwrap().is_some());
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::claude::{ClaudeRunner, CliRunner};
    use serde_json::json;

    /// Real Claude Code calls for every compile stage on a tiny course. Uses plan usage; opt-in:
    /// `cargo test --lib -- --ignored live_compile --nocapture`. Writes results to $SS_LIVE_OUT (default: temp dir).
    #[test]
    #[ignore]
    fn live_compile_stages() {
        let out_dir = std::env::var("SS_LIVE_OUT").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join("ss-live"));
        std::fs::create_dir_all(&out_dir).unwrap();
        let work = tempfile::tempdir().unwrap();
        let r = CliRunner::new(work.path().to_path_buf());
        let save = |name: &str, v: &Value| std::fs::write(out_dir.join(format!("{name}.json")), serde_json::to_string_pretty(v).unwrap()).unwrap();
        let run = |name: &str, req: &crate::claude::StageRequest| {
            let t = std::time::Instant::now();
            let o = r.run(req).unwrap_or_else(|e| panic!("{name}: {e}"));
            println!("{name}: {} in {:.0}s, out {} tokens", o.model, t.elapsed().as_secs_f64(), o.usage.output_tokens);
            save(name, &o.value);
            o.value
        };

        let q: IntakeQuestions = serde_json::from_value(run("1-intake", &prompts::intake("Git basics", "Keep it to one week."))).unwrap();
        assert!((4..=8).contains(&q.questions.len()), "{} questions", q.questions.len());

        let answers = json!({"goal":"use git for my own projects","level":"never used it","hours":"3","finish":"in one week",
                             "equipment":"Windows laptop, Git installed","online":"online"});
        let plan: Plan = serde_json::from_value(run("2-plan", &prompts::plan("Git basics", "Keep it to one week.", &answers, None))).unwrap();
        assert!(!plan.units.is_empty());

        let src: SourceList = serde_json::from_value(run("3-sources", &prompts::sources(&plan))).unwrap();
        assert!(!src.sources.is_empty());

        let key = plan.units[0].key.clone();
        let lesson: LessonDraft = serde_json::from_value(run("4a-lesson", &prompts::unit_lesson(&plan, &src.sources, &key, None))).unwrap();
        let items: ItemsDraft =
            serde_json::from_value(run("4b-items", &prompts::unit_items(&plan, &src.sources, &key, &lesson.lesson, None))).unwrap();
        assert!(!items.items.is_empty());
        let unit = UnitContent { lesson: lesson.lesson, items: items.items };
        save("4-unit", &serde_json::to_value(&unit).unwrap());
        let _v: Validation = serde_json::from_value(run("5-validate", &prompts::validate(&plan, &key, &unit))).unwrap();
        println!("saved to {}", out_dir.display());
    }
}
