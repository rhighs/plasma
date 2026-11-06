use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug)]
pub enum Error {
    Cell { path: PathBuf, msg: String },
    MissingKey { cell: String, env: String },
    Unsupported(String),
    Transport(String),
    Http { status: u16, body: String },
    Timeout(Duration),
    Decode(String),
    Provider(String),
    Truncated,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cell { path, msg } => write!(f, "invalid cell {}: {msg}", path.display()),
            Self::MissingKey { cell, env } => {
                write!(
                    f,
                    "no credential for {cell}: set {env} or connect the provider"
                )
            }
            Self::Unsupported(what) => write!(f, "not supported yet: {what}"),
            Self::Transport(msg) => write!(f, "transport error: {msg}"),
            Self::Http { status, body } => write!(f, "provider returned HTTP {status}: {body}"),
            Self::Timeout(d) => write!(f, "provider sent nothing for {}s", d.as_secs()),
            Self::Decode(msg) => write!(f, "malformed provider stream: {msg}"),
            Self::Provider(msg) => write!(f, "provider error: {msg}"),
            Self::Truncated => f.write_str("provider stream ended before it finished"),
        }
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        Self::Transport(err.to_string())
    }
}
