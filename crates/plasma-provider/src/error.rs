use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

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
                retryable_status(*status) && !body.contains("insufficient_quota")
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

    pub fn code(&self) -> Option<String> {
        let Self::Http { body, .. } = self else {
            return None;
        };
        let err = detail(body)?;
        let field = |name| {
            err.get(name)
                .and_then(Value::as_str)
                .filter(|s| identifier(s))
        };
        let kind = field("type").or_else(|| field("status"));
        let code = field("code").filter(|c| Some(*c) != kind);
        let parts: Vec<_> = kind.into_iter().chain(code).collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    pub fn thinking_mismatch(&self) -> bool {
        matches!(
            self,
            Self::Http { body: text, .. } | Self::Provider(text) | Self::Request(text)
                if text.contains("bound to a different conversation")
        )
    }
}

fn identifier(s: &str) -> bool {
    s.len() <= 40
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !s.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn detail(body: &str) -> Option<Value> {
    let body = body.trim();
    let json = if body.starts_with(['{', '[']) {
        body
    } else {
        body.lines().find_map(|l| l.strip_prefix("data:"))?
    };
    let mut val: Value = serde_json::from_str(json).ok()?;
    if let Value::Array(items) = val {
        val = items.into_iter().next()?;
    }
    match val.get_mut("error").map(Value::take) {
        None | Some(Value::Null) => Some(val),
        err => err,
    }
}

pub(crate) fn body_message(body: &str) -> Option<String> {
    let err = detail(body)?;
    err.as_str()
        .or_else(|| err.get("message")?.as_str())
        .map(str::to_owned)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_bodies_give_a_short_code_and_the_message() {
        let long = format!(r#"{{"error":{{"type":"{}"}}}}"#, "a".repeat(41));
        for (body, code, msg) in [
            (
                r#"[{"error":{"code":400,"message":"bad","status":"INVALID_ARGUMENT"}}]"#,
                Some("INVALID_ARGUMENT"),
                Some("bad"),
            ),
            (
                r#"{"error":{"type":"insufficient_quota","code":"insufficient_quota"}}"#,
                Some("insufficient_quota"),
                None,
            ),
            (r#"{"error":"no such model"}"#, None, Some("no such model")),
            (
                r#"{"object":"error","type":"BadRequestError","code":"400","message":"bad"}"#,
                Some("BadRequestError"),
                Some("bad"),
            ),
            (long.as_str(), None, None),
            ("<html>bad gateway</html>", None, None),
        ] {
            let err = Error::Http {
                status: 400,
                body: body.into(),
                retry_after: None,
            };
            assert_eq!(err.code().as_deref(), code, "{body}");
            assert_eq!(body_message(body).as_deref(), msg, "{body}");
        }
    }
}
