//! Typed requests, responses and events for the local Plasma kernel adapter.

pub mod client;
pub mod error;
pub mod events;
pub mod incident;
pub mod input;
pub mod location;
pub mod tool_metadata;
pub mod types;

pub use client::{
    Client, MessageListQuery, Method, OPERATIONS, OperationSpec, Order, PromptRequest, SchemaCheck,
    SessionListQuery,
};
pub use client::{
    CommandRequest, PromptFile, PromptMention, ResponseKind, SessionCreateRequest, SessionUpdate,
    SyntheticRequest, UNSUPPORTED, supported,
};
pub use error::{Error, Result};
pub use events::EventClient;
pub use input::*;
pub use location::LocationQuery;
pub use tool_metadata::ToolOutputMetadata;
pub use types::*;
