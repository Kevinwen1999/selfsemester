//! The Claude layer, and the AI service the learner can use instead.
//!
//! By default SelfSemester runs the user's own, unmodified Claude Code CLI (`claude -p`), which the user signed in
//! to through Claude Code's own flow, so usage comes out of their own Claude subscription. The app never calls the
//! Claude API with those credentials and never handles them. A learner who'd rather use another service (OpenAI,
//! OpenRouter, a model on their own computer...) can set one up in Settings; see `endpoint.rs`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod backend;
pub mod cli;
pub mod endpoint;
pub mod fit;
pub mod output;
pub mod styles;

pub use backend::Backend;
pub use cli::CliRunner;

/// Model tier by job (passed to `--model` as an alias, so it follows the latest model of each tier).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// The most capable model. Only used when the learner picks it for a build.
    Fable,
    /// Scope check, syllabus, exams, final-exam marking.
    Opus,
    /// Intake, source discovery, lessons, most marking.
    Sonnet,
    /// Tagging chunks, summaries, validation checks.
    Haiku,
}

impl Tier {
    pub fn alias(self) -> &'static str {
        match self {
            Tier::Fable => "fable",
            Tier::Opus => "opus",
            Tier::Sonnet => "sonnet",
            Tier::Haiku => "haiku",
        }
    }
}

/// How hard the model thinks on a call (passed to `--effort`). Higher uses more of the plan's usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// One stage call: a prompt in, JSON matching `schema` out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageRequest {
    pub tier: Tier,
    /// Short role/rules text. Replaces Claude Code's default system prompt, which keeps calls small.
    pub system: Option<String>,
    /// Sent on stdin, so it can be long.
    pub prompt: String,
    /// JSON Schema the answer must match.
    pub schema: Value,
    /// Built-in Claude Code tools the stage may use, e.g. `["WebSearch", "WebFetch"]`. Empty = no tools.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Extra folders Claude Code may read (e.g. a submission's uploads). Passed as `--add-dir`.
    #[serde(default)]
    pub add_dirs: Vec<String>,
    /// None leaves the effort to Claude Code's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub web_searches: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageOutput {
    pub value: Value,
    pub usage: Usage,
    pub model: String,
}

/// What the app knows about the local Claude Code install, or about the other service when one is in use.
/// Deliberately holds no account details, tokens or keys.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ClaudeStatus {
    /// "claude_code", "endpoint" (services do every job) or "mixed". For "endpoint", `path` is the address and
    /// `version` the model of the first service in use.
    pub provider: String,
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub logged_in: bool,
    /// As reported by `claude auth status`, e.g. "claude.ai" (subscription) or an API-key method.
    pub auth_method: Option<String>,
    /// True when Claude Code is signed in with a Claude subscription, i.e. no per-use API billing.
    pub on_subscription: bool,
    pub problem: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("Claude Code isn't installed or couldn't be found")]
    NotInstalled,
    #[error("Claude Code isn't signed in. Open a terminal, run `claude`, and sign in with your Claude account")]
    NotSignedIn,
    /// The plan's usage limit was hit. The job should wait, not retry straight away.
    #[error("Claude usage limit reached{}", .retry_at.map(|t| format!(", resets at {t}")).unwrap_or_default())]
    UsageLimited {
        retry_at: Option<chrono::DateTime<chrono::Utc>>,
        message: String,
    },
    #[error("the step timed out after {0} s")]
    Timeout(u64),
    #[error("Claude Code returned an error: {0}")]
    Claude(String),
    /// Claude Code gave up after the model's answers failed the schema several times. Often fine on another try.
    #[error("Claude couldn't produce a valid answer: {0}")]
    NoValidOutput(String),
    /// Something the other AI service said no to (a wrong key or model, say). Retrying won't help.
    #[error("the AI service returned an error: {0}")]
    Endpoint(String),
    #[error("couldn't read the answer: {0}")]
    BadOutput(String),
    #[error("request too large for the command line: {0}")]
    TooLarge(String),
    /// The call was stopped on purpose (its course was paused). It goes back in the queue.
    #[error("stopped because building was paused")]
    Stopped,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl RunError {
    /// Worth retrying later without changing the request.
    pub fn is_transient(&self) -> bool {
        matches!(self, RunError::UsageLimited { .. } | RunError::Timeout(_) | RunError::NoValidOutput(_) | RunError::Io(_))
    }
}

/// Anything that can run a stage: Claude Code, another AI service, or a fake in tests.
pub trait ClaudeRunner: Send + Sync {
    fn status(&self) -> ClaudeStatus;
    fn run(&self, req: &StageRequest) -> Result<StageOutput, RunError>;
    /// Stop the call that's running now, if any (it returns `RunError::Stopped`).
    fn stop_current(&self) {}
}
