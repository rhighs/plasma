use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotFound(String),
    Conflict(String),
    Retryable(String),
    Rejected { status: u16, message: String },
    Malformed(String),
}

impl Error {
    pub fn is_retryable(&self) -> bool {
        matches!(self, Error::Retryable(_))
    }

    pub fn message(&self) -> &str {
        match self {
            Error::NotFound(message)
            | Error::Conflict(message)
            | Error::Retryable(message)
            | Error::Malformed(message) => message,
            Error::Rejected { message, .. } => message,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(message) => write!(formatter, "not found: {message}"),
            Error::Conflict(message) => write!(formatter, "conflict: {message}"),
            Error::Retryable(message) => write!(formatter, "retryable: {message}"),
            Error::Rejected { status, message } => {
                write!(formatter, "request rejected ({status}): {message}")
            }
            Error::Malformed(message) => write!(formatter, "malformed response: {message}"),
        }
    }
}

impl std::error::Error for Error {}
