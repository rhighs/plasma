//! Inference providers: one request shape, one delta stream, three
//! wire adapters (Anthropic Messages, OpenAI Chat Completions, OpenAI
//! Responses). A provider names a wire, a base URL and how to authenticate.

mod auth;
mod effort;
mod error;
mod models;
mod provider;
mod sse;
mod stream;
mod types;
mod wire;

pub use auth::{
    Credential, Login, OAuth, access, callback, complete_login, credential, key, login_url, logout,
    save_key,
};
pub use effort::{Levels, Source, TTL, Think};
pub use error::Error;
pub use models::{Listed, discover, forget, models, saved};
pub use provider::{
    Auth, AuthSpec, Discovery, Key, Model, Patch, Patches, Price, Provider, Reasoning, Spec, Wire,
    builtins, catalog, install, parse_provider,
};
pub use stream::{DeltaStream, http_client, stream};
pub use types::{
    Clear, Delta, Effort, Finish, Message, ModelRequest, Part, Role, Style, Tool, Usage,
};
