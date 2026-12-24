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

    pub fn thinking_mismatch(&self) -> bool {
        matches!(
            self,
            Self::Http { body: text, .. } | Self::Provider(text) | Self::Request(text)
                if text.contains("bound to a different conversation")
        )
    }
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
