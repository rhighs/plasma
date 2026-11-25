//! Errors returned by local operations and subscriptions.

use std::fmt;

/// Result alias for the protocol crate.
pub type Result<T> = std::result::Result<T, Error>;

/// One failure in the local adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The addressed resource does not exist (HTTP 404).
    NotFound(String),
    /// The request conflicts with server state (HTTP 409).
    Conflict(String),
    /// A transient failure; retrying can succeed.
    Retryable(String),
    /// A declared client error the caller should surface without retrying.
    Rejected { status: u16, message: String },
    /// A request or result does not match its expected type.
    Malformed(String),
}

impl Error {
    /// Whether a reconnect loop may retry this failure.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Error::Retryable(_))
    }

    /// A short message without the variant name.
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
