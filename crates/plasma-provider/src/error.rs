use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug)]
pub enum Error {
    Config {
        path: PathBuf,
        msg: String,
    },
    MissingKey {
        provider: String,
        env: String,
    },
    Auth(String),
    Transport(String),
    Request(String),
    Http {
        status: u16,
        body: String,
        retry_after: Option<Duration>,
    },
    Timeout(Duration),
    Decode(String),
    Provider(String),
    Overloaded(String),
    Truncated,
    Refused(String),
    PlanLimit(String),
}

impl Error {
    pub fn retryable(&self) -> bool {
        match self {
            Self::Http { status, body, .. } => {
                retryable_status(*status)
                    && !crate::wire::google_interactions::is_non_retryable_quota_body(body)
            }
            Self::Overloaded(_) | Self::Truncated | Self::Transport(_) => true,
            _ => false,
        }
    }

    pub fn context_overflow(&self) -> bool {
        let (status, text) = match self {
            Self::Http { status, body, .. } => (Some(*status), body.as_str()),
            Self::Provider(msg) | Self::Request(msg) => (None, msg.as_str()),
            _ => return false,
        };
        if status == Some(413) {
            return true;
        }
        if status.is_some_and(|s| s != 400) {
            return false;
        }
        let lower = text.to_ascii_lowercase();
        [
            "prompt is too long",
            "context_length_exceeded",
            "maximum context length",
            "context window",
            "input is too long",
            "too many input tokens",
            "exceeds the maximum number of tokens",
            "input token count",
            "request_too_large",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }
}

pub(crate) fn reset_in(seconds: u64) -> String {
    let total_minutes = seconds.div_ceil(60).max(1);
    let days = total_minutes / 1440;
    let hours = (total_minutes % 1440) / 60;
    let minutes = total_minutes % 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

pub(crate) fn plan_limit(
    status: u16,
    headers: &reqwest::header::HeaderMap,
    body: &str,
    now: std::time::SystemTime,
) -> Option<Error> {
    if status != 429 {
        return None;
    }
    let header = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
    let unix_now = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let until = |at: u64| at.saturating_sub(unix_now);
    if header("anthropic-ratelimit-unified-status") == Some("rejected") {
        let reset = header("anthropic-ratelimit-unified-reset")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(until)
            .map_or_else(String::new, |s| format!(" Resets in {}.", reset_in(s)));
        return Some(Error::PlanLimit(format!(
            "Claude plan usage limit reached.{reset}"
        )));
    }
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let e = v.get("error")?;
    if e.get("type").and_then(serde_json::Value::as_str) != Some("usage_limit_reached") {
        return None;
    }
    let plan = e
        .get("plan_type")
        .and_then(serde_json::Value::as_str)
        .filter(|p| !p.is_empty())
        .map_or_else(String::new, |p| format!(" ({p})"));
    let secs = e
        .get("resets_in_seconds")
        .and_then(serde_json::Value::as_u64)
        .or_else(|| {
            e.get("resets_at")
                .and_then(serde_json::Value::as_u64)
                .map(until)
        });
    let reset = secs.map_or_else(String::new, |s| format!(" Resets in {}.", reset_in(s)));
    Some(Error::PlanLimit(format!(
        "ChatGPT plan usage limit reached{plan}.{reset}"
    )))
}

pub(crate) fn retryable_status(status: u16) -> bool {
    matches!(
        status,
        408 | 409 | 429 | 500 | 502 | 503 | 504 | 520..=524 | 529
    )
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config { path, msg } => {
                write!(f, "invalid provider config {}: {msg}", path.display())
            }
            Self::MissingKey { provider, env } => {
                write!(
                    f,
                    "no credential for {provider}: set {env} or connect the provider"
                )
            }
            Self::Auth(msg) => write!(f, "login failed: {msg}"),
            Self::Transport(msg) => write!(f, "transport error: {msg}"),
            Self::Request(msg) => write!(f, "invalid request: {msg}"),
            Self::Http { status, body, .. } => write!(f, "provider returned HTTP {status}: {body}"),
            Self::Timeout(d) => write!(f, "provider sent nothing for {}s", d.as_secs()),
            Self::Decode(msg) => write!(f, "malformed provider stream: {msg}"),
            Self::Provider(msg) => write!(f, "provider error: {msg}"),
            Self::Overloaded(msg) => write!(f, "provider is overloaded: {msg}"),
            Self::Truncated => f.write_str("provider stream ended before it finished"),
            Self::Refused(reason) => {
                write!(f, "the provider refused or blocked this reply ({reason})")
            }
            Self::PlanLimit(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        if err.is_builder() {
            Self::Request(err.to_string())
        } else if err.is_decode() {
            Self::Decode(err.to_string())
        } else {
            Self::Transport(err.to_string())
        }
    }
}
