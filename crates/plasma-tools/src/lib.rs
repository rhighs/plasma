//! The v1 tool surface: files, search, shell and questions, behind one
//! execution path with deterministic permissions. No kernel, store, PTY or MCP.

mod form;
mod fs;
mod permission;
mod search;
mod shell;
pub mod vcs;

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use fs::{Change, restore};
pub use permission::{Action, Rule, Rules};

/// What a tool needs from its caller. `ask` turns a permission check or a
/// question into an inline request; the caller resolves it.
#[derive(Clone)]
pub struct Ctx {
    pub root: PathBuf,
    pub cwd: PathBuf,
    pub rules: Rules,
    pub cancel: CancellationToken,
    pub ask: Ask,
    pub out: Option<mpsc::Sender<Chunk>>,
}

pub type Ask = Arc<dyn Fn(Request) -> Pin<Box<dyn Future<Output = Reply> + Send>> + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Permission {
        tool: String,
        subject: String,
        outside: bool,
    },
    Question(Value),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Allow,
    Deny(Option<String>),
    Answer(Value),
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub stream: Stream,
    pub data: String,
}

/// A finished call. `text` is what the model sees.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {
    pub text: String,
    pub change: Option<Change>,
    pub exit: Option<i32>,
}

/// A failed call. `Display` is the message the model receives.
#[derive(Debug)]
pub enum Error {
    Unknown(String),
    Args(String),
    Denied(String),
    Cancelled,
    /// Carries the command's kept output tail.
    Timeout(Duration, String),
    Rule(String),
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(f, "unknown tool: {name}"),
            Self::Args(msg) => write!(f, "invalid arguments: {msg}"),
            Self::Denied(msg) => write!(f, "denied: {msg}"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Timeout(d, out) if out.is_empty() => write!(
                f,
                "timed out after {}ms; the process was killed",
                d.as_millis()
            ),
            Self::Timeout(d, out) => write!(
                f,
                "timed out after {}ms; the process was killed. Output:\n{out}",
                d.as_millis()
            ),
            Self::Rule(msg) => write!(f, "invalid permission rule: {msg}"),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

pub fn all() -> Vec<ToolSpec> {
    let s = json!({ "type": "string" });
    let i = json!({ "type": "integer" });
    let b = json!({ "type": "boolean" });
    let obj = |props: Value, req: &[&str]| json!({ "type": "object", "properties": props, "required": req });
    vec![
        ToolSpec {
            name: "read",
            description: "Read a text file as numbered lines. Use offset and limit for large files.",
            schema: obj(json!({ "path": s, "offset": i, "limit": i }), &["path"]),
        },
        ToolSpec {
            name: "write",
            description: "Create or overwrite a file.",
            schema: obj(json!({ "path": s, "content": s }), &["path", "content"]),
        },
        ToolSpec {
            name: "edit",
            description: "Replace exact text in a file. old must match once unless all is true.",
            schema: obj(
                json!({ "path": s, "old": s, "new": s, "all": b }),
                &["path", "old", "new"],
            ),
        },
        ToolSpec {
            name: "glob",
            description: "Find files by glob pattern, newest first. Respects .gitignore.",
            schema: obj(json!({ "pattern": s, "path": s }), &["pattern"]),
        },
        ToolSpec {
            name: "grep",
            description: "Search file contents by regex; returns path:line:text. Respects .gitignore.",
            schema: obj(
                json!({ "pattern": s, "path": s, "glob": s, "i": b }),
                &["pattern"],
            ),
        },
        ToolSpec {
            name: "shell",
            description: "Run a shell command in the project directory. timeout is in ms (default 120000, max 600000).",
            schema: obj(json!({ "command": s, "timeout": i }), &["command"]),
        },
        ToolSpec {
            name: "question",
            description: "Ask the user questions, each optionally with options to pick from.",
            schema: obj(
                json!({ "questions": { "type": "array", "items": obj(
                    json!({ "question": s, "options": { "type": "array", "items": s }, "multiple": b }),
                    &["question"],
                ) } }),
                &["questions"],
            ),
        },
    ]
}

pub async fn run(name: &str, args: Value, ctx: &Ctx) -> Result<Output, Error> {
    match name {
        "read" => fs::read(parse(args)?, ctx).await,
        "write" => fs::write(parse(args)?, ctx).await,
        "edit" => fs::edit(parse(args)?, ctx).await,
        "glob" => search::glob(parse(args)?, ctx).await,
        "grep" => search::grep(parse(args)?, ctx).await,
        "shell" => shell::run(parse(args)?, ctx).await,
        "question" => form::ask_user(args, ctx).await,
        _ => Err(Error::Unknown(name.to_string())),
    }
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, Error> {
    serde_json::from_value(args).map_err(|err| Error::Args(err.to_string()))
}
