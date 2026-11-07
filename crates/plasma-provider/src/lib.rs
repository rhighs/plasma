//! Inference providers as cells: one request shape, one delta stream, three
//! wire adapters (Anthropic Messages, OpenAI Chat Completions, OpenAI
//! Responses). A cell names a wire, a base URL and how to authenticate.

mod auth;
mod cell;
mod error;
mod models;
mod sse;
mod stream;
mod types;
mod wire;

pub use auth::{
    Credential, Login, OAuth, access, callback, complete_login, credential, key, login_url, logout,
    save_key,
};
pub use cell::{Auth, Cell, Key, Model, Price, Spec, Wire, builtins, catalog, install, parse_cell};
pub use error::Error;
pub use models::{Listed, models};
pub use stream::{DeltaStream, http_client, stream};
pub use types::{Clear, Delta, Effort, Finish, Message, ModelRequest, Part, Role, Tool, Usage};
