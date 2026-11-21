//! Typed wire types and the HTTP/SSE client for the plasma server.
//!
//! The surface is a hand-written subset of `crates/plasma-protocol/openapi.json`.
//! [`client::OPERATIONS`] is the committed operation table; the contract test
//! fails when an operation, method, path or required field the client uses
//! disappears from the document.

pub mod client;
pub mod error;
pub mod incident;
pub mod input;
pub mod location;
pub mod sse;
pub mod tool_metadata;
pub mod types;

pub use client::{
    Client, MessageListQuery, Method, OPERATIONS, OperationSpec, Order, PromptRequest,
    Registration, SchemaCheck, SessionListQuery, USERNAME, WorkflowRecentQuery,
    WorkflowSaveRequest, WorkflowStartRequest, basic_authorization,
};
pub use client::{
    CommandRequest, Endpoint, PromptFile, PromptMention, ResponseKind, SessionCreateRequest,
    SessionUpdate, SyntheticRequest, UNSUPPORTED, supported,
};
pub use error::{Error, Result};
pub use input::*;
pub use location::LocationQuery;
pub use sse::{EventClient, EventSource, Frame, MAX_FRAME_BYTES, SseDecoder};
pub use tool_metadata::ToolOutputMetadata;
pub use types::*;
