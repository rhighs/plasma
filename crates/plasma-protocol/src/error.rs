//! Typed failures for the wire client.
//!
//! Only [`Error::is_retryable`] errors are safe to feed back into a reconnect
//! loop: they either failed on the transport or the server reported a
//! transient condition. Everything else is a caller decision.

use std::fmt;

/// Result alias for the protocol crate.
pub type Result<T> = std::result::Result<T, Error>;

/// One failure talking to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The server rejected the credentials (HTTP 401).
    Unauthorized(String),
    /// The addressed resource does not exist (HTTP 404).
    NotFound(String),
    /// The request conflicts with server state (HTTP 409).
    Conflict(String),
    /// A transport failure or a 5xx response; reconnecting can succeed.
    Retryable(String),
    /// A declared client error the caller should surface without retrying.
    Rejected { status: u16, message: String },
    /// The endpoint is malformed or uses plaintext where it is not allowed.
    Endpoint(String),
    /// The registration file is missing, unreadable or malformed.
    Registration(String),
    /// The server answered with a body the client cannot decode.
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
            Error::Unauthorized(message)
            | Error::NotFound(message)
            | Error::Conflict(message)
            | Error::Retryable(message)
            | Error::Endpoint(message)
            | Error::Registration(message)
            | Error::Malformed(message) => message,
            Error::Rejected { message, .. } => message,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unauthorized(message) => write!(formatter, "unauthorized: {message}"),
            Error::NotFound(message) => write!(formatter, "not found: {message}"),
            Error::Conflict(message) => write!(formatter, "conflict: {message}"),
            Error::Retryable(message) => write!(formatter, "retryable: {message}"),
            Error::Rejected { status, message } => {
                write!(formatter, "request rejected ({status}): {message}")
            }
            Error::Endpoint(message) => write!(formatter, "endpoint: {message}"),
            Error::Registration(message) => write!(formatter, "registration: {message}"),
            Error::Malformed(message) => write!(formatter, "malformed response: {message}"),
        }
    }
}

impl std::error::Error for Error {}
