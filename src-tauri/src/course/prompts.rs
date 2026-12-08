//! Prompts and JSON Schemas for every Claude stage.
//!
//! Prompts put the stable course context first (subject, plan) and the stage-specific part last, so repeated
//! calls for one course share as much leading text as possible.

use super::build::{Content, Detail};
use super::types::*;
use crate::claude::{StageRequest, Tier};
use serde_json::{Value, json};

// ---------- schema helpers (strict: every property required, no extras) ----------

fn obj(props: &[(&str, Value)]) -> Value {
    let mut p = serde_json::Map::new();
    for (k, v) in props {
        p.insert((*k).to_string(), v.clone());
    }
    let req: Vec<&str> = props.iter().map(|(k, _)| *k).collect();
    json!({"type": "object", "properties": p, "required": req, "additionalProperties": false})
}
fn s() -> Value {
    json!({"type": "string"})
}
fn n() -> Value {
    json!({"type": "number"})
}
fn int() -> Value {
    json!({"type": "integer"})
}
fn b() -> Value {
    json!({"type": "boolean"})
}
fn arr(v: Value) -> Value {
    json!({"type": "array", "items": v})
}
fn one_of(vals: &[&str]) -> Value {
    json!({"type": "string", "enum": vals})
}

const BANDS: &[&str] = &["Low", "Low–medium", "Medium", "Medium–high", "High"];

/// Rules shared by every course-writing stage.
pub const HOUSE_RULES: &str = "\
You work inside SelfSemester, a desktop app that turns a subject into a complete, university-style course with hard \
deadlines and marks. The learner studies alone; you are not available while they study, so everything you write must \
stand on its own. Rules: prefer free and openly licensed sources (OpenStax, MIT OpenCourseWare, LibreTexts, arXiv, \
official documentation); only mention paid or copyrighted material when nothing free covers a topic, and mark it \
\"get this yourself\"; never suggest bypassing paywalls. Explain in your own words, with short quotes at most. Never copy figures, diagrams, photos, \
screenshots or logos from a source: draw your own original figure instead, or point the learner to the source's \
figure by title and number. Use Markdown, and LaTeX for maths ($inline$, $$display$$). Be accurate; when unsure, say \
so rather than guess. \
In examples use made-up names, usernames, emails and folder paths (such as Alex or C:\\Users\\alex), never the \
learner's real name, username, email or anything else about this computer. \
Answer only with JSON matching the given schema.";

/// How to put figures in a lesson. The app draws plots itself and cleans diagrams before showing them
/// (src/lib/figures.ts); figures are numbered in order of appearance.
pub const FIGURES_GUIDE: &str = r#"FIGURES. Lessons can show figures, and in many subjects they are essential: maths, physics, chemistry, engineering, statistics, economics, computing, music theory, geography, biology, and any course about using a particular app or tool. Use a figure wherever a picture explains better than words (graphs, geometry, vectors and forces, circuits, processes and flowcharts, data, the layout of an app's window), and skip it where it adds nothing. Two kinds, each a fenced block on its own:

1. Plots, drawn exactly by the app from the maths (prefer these for any graph of a function or data):
```plot
caption: y = x^2 and its tangent line at x = 1
{"x": [-3, 3], "y": [-2, 9], "xlabel": "x", "ylabel": "y", "curves": [{"f": "x^2", "label": "y = x^2"}, {"f": "2x - 1", "label": "tangent", "dashed": true}], "points": [{"x": 1, "y": 1, "label": "(1, 1)"}]}
```
The JSON may use: x [min, max] (required); y [min, max]; xlabel; ylabel; equal (true for geometry and vectors so circles stay round); curves [{f, label, dashed, domain}]; data [{points: [[x, y], ...], label, line}]; points [{x, y, label}]; vectors [{from, to, label}]; fills [{f, g, from, to, label}] to shade the area between f and g (g defaults to 0); lines [{x} or {y}, label] for reference lines such as asymptotes. Expressions use x with + - * / ^, parentheses, pi, e, and sin cos tan asin acos atan sinh cosh tanh exp ln log sqrt abs. Use exact values; the app computes the curve.

2. Diagrams, an original SVG you draw:
```diagram
caption: Forces on a block resting on a slope
<svg viewBox="0 0 480 300" xmlns="http://www.w3.org/2000/svg">...</svg>
```
Draw with stroke="currentColor" and fill="none" (or fill="currentColor" for text and arrowheads) so it works in light and dark themes, and use class="c1" to "c6" for coloured strokes, "f1" to "f6" for coloured fills, "a1" to "a6" for soft shaded areas, "t1" to "t6" for coloured text, "dash" for dashed lines and "muted" for faint guides. Plain shapes, lines, paths, polygons, text and arrowhead markers only: no scripts, links, external images, embedded fonts or CSS. Keep text at font-size 13 to 16, label everything the text refers to, and check every coordinate against the maths or physics it shows. For a course about an app, draw a simple labelled outline of the relevant part of the window in your own style, not a copy of the real interface, logo or icons.

Every figure needs a caption line. The app adds the number itself (Figure 1, Figure 2, ... in order of appearance), so don't write "Figure 1" in the caption. Refer to each figure in the text by that number, and explain what the learner should notice. If a figure is closely based on one in an openly licensed source (for example CC BY), add a line after the caption: "credit: Adapted from <title>, <author or organisation>, <licence>". For copyrighted figures, screenshots or photos, never reproduce them: draw an original figure that teaches the same idea, or tell the learner where to look ("see Figure 2.4 in <title>"). Write all maths in LaTeX, including symbols in captions ($F = ma$)."#;

/// How to put sounds in a lesson. The app fills each clip itself (src/course/audio.rs): a freely licensed recording
/// from Wikimedia Commons, otherwise a computer voice or synthesised notes.
pub const AUDIO_GUIDE: &str = r#"AUDIO. Lessons can play sounds, and wherever hearing matters they are essential: every language course (each new sound, tone, word and phrase, so the learner never has to look up a pronunciation), music (intervals, chords, scales, rhythms), and subjects where a sound is the thing being learned (bird and animal calls, heart and lung sounds, engine faults, phonetics). Put an audio block right where the text explains the sound, and skip audio where it adds nothing. Each block is a fenced block on its own:
```audio
caption: The four tones on ma
{"lang": "zh-CN", "clips": [{"say": "妈", "romanization": "mā", "label": "1st tone: mother"}, {"say": "麻", "romanization": "má", "label": "2nd tone: hemp"}]}
```
Each clip is exactly one of:
- speech: "say" is the word or phrase in the language's own script, "romanization" its romanised form with tone or accent marks when the script isn't Latin (pinyin, romaji), and "lang" its BCP 47 tag (zh-CN, fr-FR, es-MX), set once on the block or per clip. One word or short phrase per clip (up to a short sentence), as a native speaker would say it, so a recording of it is likely to exist;
- notes: "notes" is a list such as ["C4", "E4", "G4"] (sharps "F#4", flats "Bb3", "rest" for silence), played one after another, or together with "chord": true; "seconds" sets the length of each note;
- another sound: "sound" is a short search phrase for a real recording ("song of the European robin", "normal heart sounds").
Every clip can have a "label" (what to listen for, shown next to the play button) and "commons", a Wikimedia Commons file name when you know one that fits exactly ("Zh-xièxie.ogg"); the app checks it. The app finds a freely licensed recording by a native speaker for each clip and credits its author, and only when none exists reads speech with a computer voice or synthesises the notes, so never claim a recording is by a native speaker. Don't link to audio elsewhere or tell the learner to search for pronunciations: put the clips in the lesson. Refer to blocks in the text ("listen to the tones below") and say what to notice. For a listening test, add "test": true to the block: the app then hides romanisations and labels (keep them in the JSON so recordings can be found) and you give the answers in the text after it. Lessons only: questions and answer keys can't play sounds yet."#;

/// How to put interactive figures in a lesson. Shown in a sandboxed frame with no network (src/widget.rs,
/// src/lib/widgets.ts) and numbered with the other figures.
pub const WIDGETS_GUIDE: &str = r#"INTERACTIVE FIGURES. Where a learner understands by trying things rather than reading (moving a slider to see a graph, angle or circuit change, stepping through an algorithm, a small simulation, placing pieces on a board, a drill that checks itself), add an interactive figure. Use them where they teach something a still figure can't, at most a few per lesson, and prefer a plot or diagram when nothing needs to move. Each is a fenced block on its own:
```widget
caption: Change the slope m and the intercept c and watch the line move
height: 300
<label>m <input id="m" type="range" min="-3" max="3" step="0.1" value="1"></label> <span id="eq"></span>
<svg id="g" viewBox="0 0 400 240"></svg>
<script>/* draw with plain JavaScript */</script>
```
The body is a fragment of HTML with inline <script> and <style>, written by you for this lesson. It runs in a sealed frame: plain JavaScript, SVG, canvas and HTML controls, no libraries except the installed TOOLS listed below, no network (no fetch, images, fonts or links from the internet), no storage, and nothing outside the frame. Embed any small data inline. Use the theme's colours through CSS variables so it reads in light and dark themes: var(--text), var(--muted), var(--line), var(--panel), var(--accent), var(--good), var(--bad) and var(--chart-1) to var(--chart-6); plain buttons, sliders and inputs are styled already. "height" is the starting height in pixels (the frame grows to fit). Keep it small (under 30 KB), make it work with mouse and keyboard, show the current value next to every slider, and check that the maths or physics it computes is right. Refer to it by its figure number like any other figure and say what to try and what to notice. Lessons only."#;

/// The app can currently capture these kinds of work.
pub const SUPPORTED_MODULES: &str = "written answers (typed text, Markdown, LaTeX), photo or PDF uploads \
(e.g. handwritten working), and auto-marked quizzes (multiple choice, numeric). Not yet supported: audio recording, \
camera capture, running code or projects locally, external tool checks.";

fn req(tier: Tier, system: &str, prompt: String, schema: Value, tools: &[&str]) -> StageRequest {
    StageRequest {
        tier,
        system: Some(system.to_string()),
        prompt,
        schema,
        tools: tools.iter().map(|t| t.to_string()).collect(),
        add_dirs: vec![],
        effort: None,
    }
}

// ---------- 1. Intake ----------

pub fn intake_schema() -> Value {
    obj(&[(
        "questions",
        arr(obj(&[
            ("id", s()),
            ("text", s()),
            ("kind", one_of(&["text", "choice", "number", "date"])),
            ("options", arr(s())),
        ])),
    )])
}

pub fn intake(subject: &str, notes: &str) -> StageRequest {
    let prompt = format!(
        "A learner wants a course on:\n\n{subject}\n\nTheir extra notes: {notes}\n\n\
         Write 4 to 8 short questions you need answered before you can plan the course. Always cover: their goal, \
         current level, hours per week they can study, the date they want to finish by, equipment or software they \
         have, and whether they will study offline or online. Add subject-specific questions only if they change the \
         plan. Use kind 'choice' with 2-5 options where sensible (options empty otherwise), 'number' for hours, \
         'date' for dates (YYYY-MM-DD). Ids are short snake_case."
    );
    req(Tier::Sonnet, HOUSE_RULES, prompt, intake_schema(), &[])
}

// ---------- 2. Scope / plan ----------

pub fn plan_schema() -> Value {
    let step = obj(&[("step", s()), ("band", one_of(BANDS)), ("percent", n()), ("note", s())]);
    obj(&[
        ("title", s()),
        ("summary", s()),
        ("bundle", obj(&[("detected", b()), ("parts", arr(s())), ("recommendation", s())])),
        ("mode", one_of(&["offline", "online"])),
        ("dependencies", arr(s())),
        (
            "pacing",
            obj(&[("total_weeks", int()), ("hours_per_week", n()), ("fits_user_hours", b()), ("note", s())]),
        ),
        (
            "units",
            arr(obj(&[
                ("key", s()),
                ("title", s()),
                ("week", int()),
                ("topics", arr(s())),
                ("exam", one_of(&["none", "midterm", "final"])),
            ])),
        ),
        (
            "weights",
            obj(&[
                ("homework", n()),
                ("assignment", n()),
                ("quiz", n()),
                ("test", n()),
                ("exam", n()),
                ("project", n()),
            ]),
        ),
        (
            "readiness",
            obj(&[
                ("delivery", arr(step.clone())),
                ("marking", arr(step)),
                ("overall_delivery", one_of(BANDS)),
                ("overall_marking", one_of(BANDS)),
                ("weak_spots", arr(s())),
                ("basis", s()),
            ]),
        ),
        ("domain_family", s()),
        ("unsupported_inputs", arr(s())),
        ("tools", arr(s())),
        ("standards", arr(obj(&[("id", s()), ("text", s()), ("units", arr(s()))]))),
    ])
}

/// The standards a unit must meet, as prompt lines ("- id: text"), or "" when the plan has none for it.
fn unit_standards(plan: &Plan, unit_key: &str) -> String {
    plan.standards
        .iter()
        .filter(|s| s.units.iter().any(|u| u == unit_key))
        .map(|s| format!("- {}: {}", s.id, s.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Standards the plan lists but gives no existing unit, so nothing would teach them.
pub fn uncovered_standards(plan: &Plan) -> Vec<String> {
    plan.standards
        .iter()
        .filter(|s| !s.units.iter().any(|k| plan.units.iter().any(|u| &u.key == k)))
        .map(|s| s.id.clone())
        .collect()
}

pub fn plan(subject: &str, notes: &str, answers: &Value, bundle_choice: Option<&str>) -> StageRequest {
    let bundle = match bundle_choice {
        Some("combined") => "The learner chose ONE combined course covering every part.",
        Some("first") => "The learner chose to take ONLY THE FIRST part now; plan just that.",
        Some("sequence") => "The learner chose separate courses in sequence; plan ONLY THE FIRST course now.",
        _ => "If the request bundles several courses (e.g. 'QM 1, 2 and 3'), set bundle.detected=true, list the parts, \
              and recommend combined vs one at a time (one major topic at a time when the load is heavy). Still plan \
              your recommended option.",
    };
    let prompt = format!(
        "Subject requested: {subject}\nLearner notes: {notes}\nIntake answers (JSON): {answers}\n\n\
         Plan the whole course like a university syllabus.\n\
         - {bundle}\n\
         - Pace it to fit the subject and the learner's hours and finish date (a small tool course may be 1-2 weeks; \
           a university subject 8-16 weeks). Set fits_user_hours=false and explain in pacing.note if their hours can't \
           fit.\n\
         - Units: one per week or so, keys u01, u02, ...; week = the course week it starts (1-based). Mark a midterm \
           around the middle of longer courses and a final in the last unit.\n\
         - Weights: share of the final grade per kind, summing to 1 (use 0 for kinds you won't use).\n\
         - The app can capture: {SUPPORTED_MODULES} List anything this course needs beyond that in \
           unsupported_inputs and plan a reduced version without it.\n\
         - tools: the ids of any of these optional tools the lessons would clearly use, or none. The learner is asked \
           before anything is installed, so list only what makes a real difference to this course:\n{catalog}\n\
         - standards: if the learner's materials or request set out official standards, learning outcomes or \
           exam requirements the course must meet (a curriculum framework, a syllabus, an exam specification), \
           read that source itself and list EVERY standard that applies to the level the learner chose, with its \
           exact id and its full text word for word, and the keys of the units that teach it. Every one must be \
           taught by at least one unit, and the units' topics must cover them. Never list a standard from memory: \
           if you can't read the source, say so in weak_spots. Empty when there are none.\n\
         - mode 'online' if the learner needs internet, accounts or software during the course; list each in \
           dependencies.\n\
         - Readiness report: rough estimates of how well you can DELIVER this course (lesson accuracy, coverage by \
           free sources) and how accurately you can MARK it (per assessment type). Never 100%. Bands: Low, \
           Low–medium, Medium, Medium–high, High. Name weak spots plainly. basis = one sentence on where the \
           numbers come from (they are starting estimates, not measurements).\n\
         - If mistakes in this subject could cause harm (health, medicine, law, money, electrical or mechanical \
           work, chemistry, driving, flying, safety), make the FIRST weak spot say plainly that the course is \
           general self-study, not professional advice or training, and that anything acted on must be checked \
           with a qualified professional.",
        catalog = crate::tools::plan_catalog()
    );
    req(Tier::Opus, HOUSE_RULES, prompt, plan_schema(), &[])
}

// ---------- 3. Sources ----------

pub fn sources_schema() -> Value {
    obj(&[(
        "sources",
        arr(obj(&[
            ("url", s()),
            ("title", s()),
            ("licence", s()),
            ("attribution", s()),
            ("free", b()),
            ("unit_keys", arr(s())),
            ("note", s()),
        ])),
    )])
}

pub fn sources(plan: &Plan) -> StageRequest {
    sources_up_to(plan, 10)
}

/// The reading-list stage, asking for at most `max` sources (the build level sets how many).
pub fn sources_up_to(plan: &Plan, max: u8) -> StageRequest {
    let max = max.max(2);
    let min = (max / 3).max(2).min(max);
    let units: Vec<String> = plan.units.iter().map(|u| format!("{} {}: {}", u.key, u.title, u.topics.join(", "))).collect();
    let prompt = format!(
        "Course: {}\n{}\nUnits:\n{}\n\n\
         Find a reading list for this course using web search. Free and openly licensed first; for each source give \
         the exact URL, title, licence (e.g. 'CC BY 4.0', 'CC BY-NC-SA 4.0', 'all rights reserved'), a one-line \
         attribution, which unit keys it covers, and a short note on what to read. Mark free=false for anything paid \
         or copyrighted (only include those when nothing free covers a topic). Aim for {min}-{max} sources that together \
         cover every unit. Only list URLs you actually found.",
        plan.title,
        plan.summary,
        units.join("\n")
    );
    req(Tier::Sonnet, HOUSE_RULES, prompt, sources_schema(), &["WebSearch", "WebFetch"])
}

// ---------- 4. Unit content ----------
//
// A unit is written in two calls: the lesson, then the graded work built on that lesson. One call for both made
// responses too long to finish (a long lesson plus a final exam with full answer keys), so they timed out or were
// cut off. A lessons-only course skips the second call.

fn lesson_obj() -> Value {
    obj(&[("title", s()), ("markdown", s()), ("est_minutes", int()), ("sources_used", arr(s()))])
}

pub fn lesson_schema() -> Value {
    obj(&[("lesson", lesson_obj())])
}

pub fn items_schema() -> Value {
    obj(&[("items", arr(item_obj()))])
}

fn item_obj() -> Value {
    obj(&[
        ("key", s()),
        ("kind", one_of(&["homework", "assignment", "quiz", "test", "exam", "project"])),
        ("title", s()),
        ("module", one_of(&["written", "upload", "quiz"])),
        ("instructions", s()),
        (
            "questions",
            arr(obj(&[
                ("id", s()),
                ("prompt", s()),
                ("type", one_of(&["mcq", "numeric", "short", "long"])),
                ("options", arr(s())),
                ("points", n()),
            ])),
        ),
        ("rubric", arr(obj(&[("criterion", s()), ("points", n()), ("description", s())]))),
        ("answer_key", arr(obj(&[("question_id", s()), ("answer", s()), ("explanation", s()), ("tolerance", n())]))),
        ("due_days", int()),
    ])
}

/// Shared course context: identical for every unit of a course, so it leads the prompt.
fn course_context(plan: &Plan, sources: &[SourceEntry]) -> String {
    let units: Vec<String> = plan
        .units
        .iter()
        .map(|u| format!("- {} (week {}) {}: {}{}", u.key, u.week, u.title, u.topics.join(", "),
            if u.exam == "none" { String::new() } else { format!(" [{} exam]", u.exam) }))
        .collect();
    let srcs: Vec<String> = sources
        .iter()
        .map(|s| format!("- {} <{}> ({}{}) units: {}", s.title, s.url, s.licence, if s.free { "" } else { ", get this yourself" }, s.unit_keys.join(",")))
        .collect();
    format!(
        "COURSE: {}\n{}\nPacing: {} weeks, about {} hours per week.\nGrade weights: homework {}, assignment {}, quiz {}, \
         test {}, exam {}, project {}.\nSyllabus:\n{}\nReading list:\n{}\n",
        plan.title, plan.summary, plan.pacing.total_weeks, plan.pacing.hours_per_week,
        plan.weights.homework, plan.weights.assignment, plan.weights.quiz, plan.weights.test, plan.weights.exam,
        plan.weights.project, units.join("\n"), srcs.join("\n")
    )
}

/// Minutes of reading to ask for in a Standard lesson, at most. A share of the week's hours, capped: the reading
/// list covers the rest of the week, and a lesson much longer than this doesn't fit in one response (Claude Code
/// stops a response at its output-token limit, thinking included, and the answer is lost).
pub const MAX_LESSON_MINUTES: f64 = 60.0;
/// The cap for an in-depth lesson.
pub const MAX_IN_DEPTH_MINUTES: f64 = 90.0;

/// Reading speed used to turn minutes into a word budget (technical text, read carefully).
const WORDS_PER_MINUTE: f64 = 150.0;

/// How the learner's choice of detail shapes a unit: lesson length, and what to tell the lesson and the graded work.
fn depth(detail: Detail) -> (f64, &'static str, &'static str) {
    match detail {
        Detail::Brief => (
            0.5,
            "\nKEEP IT BRIEF: the key ideas, one worked example for each, and a short summary.\n",
            "\nKEEP IT BRIEF: a few questions per item.\n",
        ),
        Detail::Standard => (1.0, "", ""),
        Detail::InDepth => (
            1.6,
            "\nWRITE IN DEPTH, like a demanding university course: full derivations or reasoning, several worked \
             examples of rising difficulty, edge cases, common mistakes and short extension notes.\n",
            "\nIN DEPTH, like a demanding university course: more questions, from routine to challenging.\n",
        ),
    }
}

fn lesson_minutes(plan: &Plan, scale: f64) -> f64 {
    let base = (plan.pacing.hours_per_week * 60.0 * 0.4).clamp(20.0, MAX_LESSON_MINUTES);
    (base * scale).min(MAX_IN_DEPTH_MINUTES).round()
}

fn unit_of<'a>(plan: &'a Plan, unit_key: &str) -> &'a PlanUnit {
    plan.units.iter().find(|u| u.key == unit_key).expect("unit in plan")
}

/// False for a lessons-only course (every kind of graded work left out).
pub fn has_graded_work(plan: &Plan) -> bool {
    let w = &plan.weights;
    w.homework + w.assignment + w.quiz + w.test + w.exam + w.project > 0.0
}

fn fix_line(feedback: Option<&str>) -> String {
    feedback
        .map(|f| format!("\nA reviewer found these problems in the previous draft of this unit; fix any that concern your part:\n{f}\n"))
        .unwrap_or_default()
}

/// Step 4a: the unit's lesson, shaped by the learner's content choices (detail, media). Prose, not assessment, so
/// the build's writer even for exam units. `tools`: how lessons can use the installed tools (tools::lesson_guide).
pub fn unit_lesson(
    plan: &Plan,
    sources: &[SourceEntry],
    unit_key: &str,
    feedback: Option<&str>,
    tools: &str,
    content: &Content,
) -> StageRequest {
    let u = unit_of(plan, unit_key);
    let (scale, depth, _) = depth(content.detail);
    let mins = lesson_minutes(plan, scale);
    let media_line = if content.media {
        "figures where the subject needs them (see FIGURES below), sound clips wherever hearing matters (see AUDIO \
         below), "
    } else {
        ""
    };
    let guides = if content.media {
        format!("{FIGURES_GUIDE}\n\n{WIDGETS_GUIDE}\n\n{tools}\n\n{AUDIO_GUIDE}")
    } else {
        "TEXT ONLY: the learner chose plain lessons. Write no ```plot, ```diagram, ```widget or ```audio blocks; \
         explain in words, tables and LaTeX instead."
            .to_string()
    };
    let standards = match unit_standards(plan, unit_key) {
        s if s.is_empty() => String::new(),
        s => format!(
            "\nSTANDARDS THIS UNIT MUST MEET (from the learner's reference; the course is built to cover them):\n{s}\n\
             Teach every one of them explicitly, name each by its id in the lesson where it's covered (for example \
             \"(Standard {})\"), and end the lesson with a short \"Standards covered\" list saying where each one \
             is met. The graded work, written next, will assess them.\n",
            plan.standards.iter().find(|x| x.units.iter().any(|u| u == unit_key)).map_or("", |x| x.id.as_str())
        ),
    };
    let graded_line = if has_graded_work(plan) {
        "The graded work is written separately from this lesson, so cover every topic it may test."
    } else {
        "This course is lessons only, with no graded work: end the lesson with practice questions and worked answers."
    };
    let prompt = format!(
        "{ctx}\nNOW WRITE THE LESSON FOR UNIT {key}: {title} (topics: {topics}).\n{standards}{fix}{depth}\n\
         - lesson.markdown: a complete self-study lesson of roughly {mins} minutes of reading (at most about {words} \
           words; with many topics, cover each one more briefly rather than going over): explanations, worked \
           examples with full working, {media_line}common mistakes, a short summary, and which reading-list sources \
           to read for the rest of the week's study (cite by title). {graded_line} Subject family: {family}.\n\
         - lesson.est_minutes: your estimate of the reading time. lesson.sources_used: the URLs you relied on.\n\n\
         {guides}",
        ctx = course_context(plan, sources),
        key = u.key,
        title = u.title,
        topics = u.topics.join(", "),
        fix = fix_line(feedback),
        words = (mins * WORDS_PER_MINUTE).round(),
        family = if plan.domain_family.is_empty() { "general" } else { plan.domain_family.as_str() },
    );
    req(Tier::Sonnet, HOUSE_RULES, prompt, lesson_schema(), &[])
}

/// Step 4b: the unit's graded work, written against the finished lesson. Opus when the unit has an exam (the build
/// level can change both). Not used for a lessons-only course.
pub fn unit_items(
    plan: &Plan,
    sources: &[SourceEntry],
    unit_key: &str,
    lesson: &Lesson,
    feedback: Option<&str>,
    content: &Content,
) -> StageRequest {
    let u = unit_of(plan, unit_key);
    let (_, _, depth) = depth(content.detail);
    let tier = if u.exam == "none" { Tier::Sonnet } else { Tier::Opus };
    let exam_line = match u.exam.as_str() {
        "midterm" => "This unit also includes the MIDTERM exam (kind 'exam') covering every unit so far.",
        "final" => "This unit also includes the FINAL exam (kind 'exam') covering the whole course.",
        _ => "No exam in this unit.",
    };
    let figures = if content.media {
        format!("Questions and answer keys can use figures too, in the format below.\n\n{FIGURES_GUIDE}")
    } else {
        "TEXT ONLY: the learner chose plain lessons. Write no ```plot, ```diagram, ```widget or ```audio blocks.".to_string()
    };
    let standards = match unit_standards(plan, unit_key) {
        s if s.is_empty() => String::new(),
        s => format!("\nSTANDARDS THIS UNIT MUST MEET (the lesson teaches them); make sure the graded work assesses each one:\n{s}\n"),
    };
    let prompt = format!(
        "{ctx}\nTHE LESSON FOR UNIT {key}: {title} (already written; the learner studies this and the readings):\n\
         <lesson>\n{lesson}\n</lesson>\n\n\
         NOW WRITE THE GRADED WORK FOR UNIT {key}.\n{exam_line}\n{standards}{fix}{depth}\n\
         - items: the graded work released with this unit, using only kinds with a non-zero weight. Usually one \
           homework or assignment plus a short quiz; add the exam if this unit has one. Keys like '{key}-hw', \
           '{key}-quiz', '{key}-exam'.\n\
         - module: 'quiz' for auto-marked items (every question mcq or numeric, with an exact answer_key entry); \
           'written' for typed answers; 'upload' when working is best done by hand and photographed.\n\
         - questions: clear and solvable from the lesson and readings. For mcq give 3-5 options and put the exact \
           correct option text in answer_key.answer. For numeric give the number and a sensible tolerance.\n\
         - rubric: modelled on real university marking schemes (method marks, final answer, communication). Rubric \
           points must sum to the item's total question points.\n\
         - answer_key: a full worked answer for EVERY question (this stays sealed and is used for marking). Keep \
           each one to the working a marker needs, not a second lesson.\n\
         - due_days: 2-14 days after release, matching the workload; quizzes 2-4, exams 1-3.\n\
         - The app can capture: {SUPPORTED_MODULES} Don't set work it can't capture.\n\n{figures}",
        ctx = course_context(plan, sources),
        key = u.key,
        title = u.title,
        lesson = lesson.markdown,
        fix = fix_line(feedback),
    );
    req(tier, HOUSE_RULES, prompt, items_schema(), &[])
}

/// Why a lesson is unusable (empty or a placeholder), if it is. Claude sometimes fills the schema with a stub
/// when it can't finish; that must never replace a real draft.
pub fn lesson_problem(l: &Lesson) -> Option<String> {
    let text = l.markdown.trim();
    if text.chars().count() < MIN_LESSON_CHARS {
        return Some(format!("the lesson is only {} characters long", text.chars().count()));
    }
    None
}

/// Why a unit's graded work is unusable (missing or empty), if it is.
pub fn items_problem(items: &[GenItem]) -> Option<String> {
    if items.is_empty() {
        return Some("it has no graded work".into());
    }
    if let Some(i) = items.iter().find(|i| i.questions.is_empty()) {
        return Some(format!("'{}' has no questions", i.key));
    }
    if let Some(i) = items.iter().find(|i| i.answer_key.is_empty()) {
        return Some(format!("'{}' has no answer key", i.key));
    }
    None
}

/// Shortest lesson accepted. Real lessons run to thousands of characters; stubs are a few words.
pub const MIN_LESSON_CHARS: usize = 1500;

// ---------- 5. Validation ----------

pub fn validation_schema() -> Value {
    obj(&[
        ("ok", b()),
        (
            "issues",
            arr(obj(&[("item_key", s()), ("question_id", s()), ("problem", s()), ("severity", one_of(&["minor", "major"]))])),
        ),
    ])
}

pub fn validate(plan: &Plan, unit_key: &str, content: &UnitContent) -> StageRequest {
    let standards = match unit_standards(plan, unit_key) {
        s if s.is_empty() => String::new(),
        s => format!(
            "\nThis unit must meet these standards:\n{s}\nFor each one: does the lesson really teach it (not just name \
             it), and does the graded work assess it? A standard that isn't met is a major issue (put its id in \
             question_id).\n"
        ),
    };
    let prompt = format!(
        "Course: {}. Unit {unit_key}.{standards}\nCheck this generated unit as a careful second marker:\n{}\n\n\
         For every question: is it solvable from the lesson, is the answer key correct (re-derive numeric answers), \
         does the mcq answer exactly match one option, and do rubric points add up to the question points? Is the \
         lesson accurate? For every figure (```plot or ```diagram block): does it match the maths or facts it shows \
         (re-check plotted functions, points and labels), does it have a caption, is it referred to by its number \
         (the app adds \"Figure N.\" to each caption itself, in order, so a caption without a number is correct), and is it original rather than a copy of a source's figure, screenshot or \
         logo? Is every formula written in LaTeX? Would a figure be clearly needed where there is none (for \
         example a graph described only in words)? For every ```audio block: is it valid JSON, does each clip's \"say\" \
         text, romanisation (with correct tone or accent marks) and language tag match what the lesson teaches, and \
         are the notes right for any interval, chord or scale it names? Would audio be clearly needed where there is \
         none (a language lesson that teaches sounds or words without clips)? For every ```widget block: \
         does its script run without errors, is what it computes correct, does it stay inside its frame (no \
         network, libraries or storage), and does the text say what to try? Report each problem; severity 'major' for wrong answers, unsolvable questions or factual \
         errors, 'minor' for wording. ok=true only if there are no major issues.",
        plan.title,
        serde_json::to_string(content).unwrap_or_default()
    );
    req(Tier::Haiku, HOUSE_RULES, prompt, validation_schema(), &[])
}

// ---------- 6. Marking ----------

pub fn mark_schema() -> Value {
    obj(&[
        ("lines", arr(obj(&[("criterion", s()), ("awarded", n()), ("possible", n()), ("comment", s())]))),
        ("overall_comment", s()),
        ("revise", arr(s())),
    ])
}

pub fn mark(
    course_title: &str,
    item: &ItemPublic,
    key: &ItemKey,
    text_answer: &str,
    answers: &Value,
    files: &[String],
    final_exam: bool,
) -> StageRequest {
    let file_part = if files.is_empty() {
        String::new()
    } else {
        format!(
            "\nThe learner also uploaded these files; open each with the Read tool before marking:\n{}\n",
            files.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n")
        )
    };
    let prompt = format!(
        "Course: {course_title}\nMark this submission fairly and strictly, like a university marker, using the rubric \
         and the sealed answer key. Give one line per rubric criterion (awarded <= possible), specific comments \
         pointing at what was right or wrong, an overall comment, and concrete things to revise. Award method marks \
         for correct working even when the final answer is wrong. Don't reveal more of the answer key than needed \
         to explain mistakes.\n\nITEM: {}\n\nRUBRIC + QUESTIONS (JSON): {}\n\nANSWER KEY (JSON): {}\n\n\
         LEARNER'S TYPED ANSWER:\n{}\n\nLEARNER'S PER-QUESTION ANSWERS (JSON): {}\n{file_part}",
        item.title,
        json!({"instructions": item.instructions, "questions": item.questions, "rubric": item.rubric}),
        serde_json::to_string(&key.answer_key).unwrap_or_default(),
        if text_answer.trim().is_empty() { "(none)" } else { text_answer },
        answers,
    );
    let tools: &[&str] = if files.is_empty() { &[] } else { &["Read"] };
    let mut r = req(if final_exam { Tier::Opus } else { Tier::Sonnet }, HOUSE_RULES, prompt, mark_schema(), tools);
    let mut dirs: Vec<String> = files
        .iter()
        .filter_map(|f| std::path::Path::new(f).parent().map(|p| p.display().to_string()))
        .collect();
    dirs.dedup();
    r.add_dirs = dirs;
    r
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every schema must be strict, or Claude's structured output may add or skip fields.
    fn assert_strict(v: &Value, path: &str) {
        if v.get("type") == Some(&json!("object")) {
            assert_eq!(v["additionalProperties"], json!(false), "{path} allows extra properties");
            let props = v["properties"].as_object().unwrap();
            let req: Vec<&str> = v["required"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
            for (k, sub) in props {
                assert!(req.contains(&k.as_str()), "{path}.{k} not required");
                assert_strict(sub, &format!("{path}.{k}"));
            }
        }
        if let Some(items) = v.get("items") {
            assert_strict(items, &format!("{path}[]"));
        }
    }

    #[test]
    fn schemas_are_strict() {
        for (name, s) in [
            ("intake", intake_schema()),
            ("plan", plan_schema()),
            ("sources", sources_schema()),
            ("lesson", lesson_schema()),
            ("items", items_schema()),
            ("validation", validation_schema()),
            ("mark", mark_schema()),
        ] {
            assert_strict(&s, name);
        }
    }

    #[test]
    fn schemas_fit_command_line() {
        for s in [plan_schema(), lesson_schema(), items_schema(), sources_schema()] {
            assert!(s.to_string().len() + HOUSE_RULES.len() < 24_000);
        }
    }

    #[test]
    fn schema_matches_types() {
        // A value shaped by the schema must parse into the Rust type.
        let unit = json!({"lesson":{"title":"t","markdown":"m","est_minutes":30,"sources_used":[]},
            "items":[{"key":"u01-quiz","kind":"quiz","title":"Q","module":"quiz","instructions":"i",
            "questions":[{"id":"q1","prompt":"2+2?","type":"numeric","options":[],"points":1}],
            "rubric":[{"criterion":"correct","points":1,"description":""}],
            "answer_key":[{"question_id":"q1","answer":"4","explanation":"","tolerance":0}],"due_days":3}]});
        let u: UnitContent = serde_json::from_value(unit).unwrap();
        assert_eq!(u.items[0].questions[0].kind, "numeric");
    }

    #[test]
    fn lessons_are_asked_for_figures_and_checked_for_them() {
        let plan: Plan = serde_json::from_value(sample_plan()).unwrap();
        let unit = unit_lesson(&plan, &[], "u01", None, &crate::tools::lesson_guide(&crate::tools::catalog().tools.iter().filter(|t| t.id == "maps").collect::<Vec<_>>()), &Content::default());
        assert!(unit.prompt.contains("```plot") && unit.prompt.contains("```diagram"));
        assert!(unit.prompt.contains("Subject family: theory-maths"));
        assert!(unit.prompt.contains("never reproduce them"));
        assert!(HOUSE_RULES.contains("Never copy figures"));
        let content: UnitContent = serde_json::from_value(json!({
            "lesson": {"title": "Waves", "markdown": "x", "est_minutes": 30, "sources_used": []}, "items": []
        }))
        .unwrap();
        let check = validate(&plan, "u01", &content);
        assert!(check.prompt.contains("For every figure"));
        assert!(check.prompt.contains("For every ```audio block"));
        assert!(unit.prompt.contains("```audio") && unit.prompt.contains("\"romanization\""));
        assert!(unit.prompt.contains("```widget") && check.prompt.contains("For every ```widget block"));
        assert!(unit.prompt.contains("tools: <id>") && unit.prompt.contains("WORLD_110M"), "installed tools are described");
        let p = super::plan("Geography", "", &json!({}), None);
        assert!(p.prompt.contains("- maps: ") && p.prompt.contains("- chess: ") && !p.prompt.contains("- maths: "));
        assert!(unit.prompt.contains("never claim a recording is by a native speaker"));
    }

    #[test]
    fn tools_only_where_needed() {
        assert!(intake("x", "").tools.is_empty());
        let p: Plan = serde_json::from_value(sample_plan()).unwrap();
        assert_eq!(sources(&p).tools, vec!["WebSearch", "WebFetch"]);
        let c = Content::default();
        assert!(unit_lesson(&p, &[], "u01", None, "", &c).tools.is_empty());
        assert!(unit_items(&p, &[], "u01", &lesson("t"), None, &c).tools.is_empty());
        assert_eq!(unit_items(&p, &[], "u02", &lesson("t"), None, &c).tier, Tier::Opus); // final exam unit
    }

    fn lesson(text: &str) -> Lesson {
        Lesson { title: "t".into(), markdown: text.into(), est_minutes: 30, sources_used: vec![], files: vec![] }
    }

    #[test]
    fn unit_is_written_in_two_calls() {
        let p: Plan = serde_json::from_value(sample_plan()).unwrap();
        let c = Content::default();
        // The lesson is prose: the writer even for the final-exam unit. The exam itself needs Opus.
        assert_eq!(unit_lesson(&p, &[], "u02", None, "", &c).tier, Tier::Sonnet);
        assert_eq!(unit_items(&p, &[], "u01", &lesson("t"), None, &c).tier, Tier::Sonnet);
        // The graded work is written against the finished lesson; reviewer feedback reaches both calls.
        let items = unit_items(&p, &[], "u01", &lesson("THE-LESSON-TEXT"), Some("FIX-ME"), &c).prompt;
        assert!(items.contains("THE-LESSON-TEXT") && items.contains("FIX-ME"));
        assert!(unit_lesson(&p, &[], "u01", Some("FIX-ME"), "", &c).prompt.contains("FIX-ME"));
        // Figures may appear in questions, unless the learner chose text only.
        assert!(items.contains("```plot"));
        let text = Content { media: false, ..Content::default() };
        let l = unit_lesson(&p, &[], "u01", None, "", &text).prompt;
        assert!(l.contains("TEXT ONLY") && !l.contains("INTERACTIVE FIGURES"));
        assert!(unit_items(&p, &[], "u01", &lesson("t"), None, &text).prompt.contains("TEXT ONLY"));
    }

    #[test]
    fn lesson_length_is_capped() {
        let mut p: Plan = serde_json::from_value(sample_plan()).unwrap();
        let mins = |p: &Plan, detail| unit_lesson(p, &[], "u01", None, "", &Content { detail, ..Content::default() }).prompt;
        p.pacing.hours_per_week = 20.0; // 40% of 20 h would be an 8-hour lesson
        let l = mins(&p, Detail::Standard);
        assert!(l.contains("roughly 60 minutes") && l.contains("about 9000 words"), "{l}");
        assert!(mins(&p, Detail::InDepth).contains("roughly 90 minutes"));
        assert!(mins(&p, Detail::Brief).contains("roughly 30 minutes"));
        p.pacing.hours_per_week = 1.0;
        assert!(mins(&p, Detail::Standard).contains("roughly 24 minutes"));
        assert!(mins(&p, Detail::Brief).contains("roughly 12 minutes"));
    }

    #[test]
    fn lessons_only_course_puts_practice_in_the_lesson() {
        let mut p: Plan = serde_json::from_value(sample_plan()).unwrap();
        assert!(has_graded_work(&p));
        p.weights = Weights { homework: 0.0, assignment: 0.0, quiz: 0.0, test: 0.0, exam: 0.0, project: 0.0 };
        assert!(!has_graded_work(&p));
        assert!(unit_lesson(&p, &[], "u01", None, "", &Content::default()).prompt.contains("practice questions"));
    }

    #[test]
    fn placeholder_units_are_rejected() {
        let mut l = Lesson { title: "test".into(), markdown: "PLACEHOLDER".into(), est_minutes: 480, sources_used: vec![], files: vec![] };
        assert!(lesson_problem(&l).is_some());
        l.markdown = "x".repeat(MIN_LESSON_CHARS);
        assert!(lesson_problem(&l).is_none());

        assert!(items_problem(&[]).is_some());
        let item: GenItem = serde_json::from_value(json!({"key":"u01-quiz","kind":"quiz","title":"Q","module":"quiz","instructions":"i",
            "questions":[{"id":"q1","prompt":"2+2?","type":"numeric","options":[],"points":1}],
            "rubric":[], "answer_key":[{"question_id":"q1","answer":"4","explanation":"","tolerance":0}],"due_days":3})).unwrap();
        assert!(items_problem(std::slice::from_ref(&item)).is_none());
        let mut no_key = item.clone();
        no_key.answer_key.clear();
        assert!(items_problem(&[no_key]).unwrap().contains("answer key"));
        let mut no_q = item;
        no_q.questions.clear();
        assert!(items_problem(&[no_q]).unwrap().contains("no questions"));
    }

    #[test]
    fn standards_reach_their_units_and_checks() {
        let mut v = sample_plan();
        v["standards"] = json!([
            {"id": "HS-ALG-PS-01", "text": "Decompose problems into smaller parts.", "units": ["u01"]},
            {"id": "HS-PRO-PD-12", "text": "Design programs iteratively.", "units": ["u02", "u01"]},
            {"id": "HS-SOC-CE-46", "text": "Discuss careers in computing.", "units": ["u09"]}
        ]);
        let plan: Plan = serde_json::from_value(v).unwrap();
        let c = Content::default();
        let unit = |p: &Plan, k: &str| unit_lesson(p, &[], k, None, "", &c);
        let u1 = unit(&plan, "u01");
        assert!(u1.prompt.contains("- HS-ALG-PS-01: Decompose") && u1.prompt.contains("- HS-PRO-PD-12"));
        assert!(!u1.prompt.contains("HS-SOC-CE-46"));
        let u2 = unit(&plan, "u02");
        assert!(u2.prompt.contains("HS-PRO-PD-12") && !u2.prompt.contains("HS-ALG-PS-01"));
        // The graded work, written separately, is told to assess them too.
        let items = unit_items(&plan, &[], "u02", &lesson("t"), None, &c).prompt;
        assert!(items.contains("HS-PRO-PD-12") && items.contains("assesses") && !items.contains("HS-ALG-PS-01"));
        let content: UnitContent = serde_json::from_value(json!({
            "lesson": {"title": "t", "markdown": "m", "est_minutes": 30, "sources_used": []}, "items": []
        }))
        .unwrap();
        assert!(validate(&plan, "u01", &content).prompt.contains("must meet these standards"));
        assert_eq!(uncovered_standards(&plan), ["HS-SOC-CE-46"]);
        // Plans written before standards existed have none, and their prompts don't change.
        let old: Plan = serde_json::from_value(sample_plan()).unwrap();
        assert!(old.standards.is_empty() && uncovered_standards(&old).is_empty());
        assert!(!unit(&old, "u01").prompt.contains("STANDARDS"));
        assert!(!unit_items(&old, &[], "u01", &lesson("t"), None, &c).prompt.contains("STANDARDS"));
        assert!(!validate(&old, "u01", &content).prompt.contains("standards"));
    }

    pub fn sample_plan() -> Value {
        json!({"title":"QM 1","summary":"Intro","bundle":{"detected":false,"parts":[],"recommendation":""},
          "mode":"offline","dependencies":[],"pacing":{"total_weeks":2,"hours_per_week":6,"fits_user_hours":true,"note":""},
          "units":[{"key":"u01","title":"Waves","week":1,"topics":["wave function"],"exam":"none"},
                   {"key":"u02","title":"Operators","week":2,"topics":["operators"],"exam":"final"}],
          "weights":{"homework":0.4,"assignment":0,"quiz":0.2,"test":0,"exam":0.4,"project":0},
          "readiness":{"delivery":[],"marking":[],"overall_delivery":"High","overall_marking":"High","weak_spots":[],"basis":""},
          "domain_family":"theory-maths","unsupported_inputs":[]})
    }
}
