//! The v1 tool surface: files, search, shell and questions, behind one
//! execution path with deterministic permissions. No kernel, store or PTY; MCP
//! tools live in `plasma-mcp` and only borrow `permit`.

mod chain;
mod flavor;
mod form;
mod fs;
mod html;
mod permission;
mod scope;
mod search;
mod shell;
pub mod vcs;
mod web;
mod websearch;

use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use flavor::shell_command;
pub use fs::{Change, restore};
pub use permission::{Action, Rule, Rules, default_action};
pub use scope::{home, walk_allows};
#[doc(hidden)]
pub use web::Web;
pub use websearch::{Provider, Search};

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
    /// Resolved paths the session has read or written. When set, edit and
    /// write refuse an existing file outside it.
    pub read: Option<HashSet<PathBuf>>,
    pub web: Arc<Web>,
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
    pub metadata: Value,
    /// The resolved file a read, write or edit acted on and its `mtime` then.
    pub file: Option<(PathBuf, u64)>,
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

impl Error {
    pub fn metadata(&self) -> Value {
        match self {
            Self::Timeout(..) => json!({ "timed_out": true }),
            Self::Cancelled => json!({ "cancelled": true }),
            _ => Value::Null,
        }
    }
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
                "timed out after {}ms; the process was killed. {}",
                d.as_millis(),
                retry(*d)
            ),
            Self::Timeout(d, out) => write!(
                f,
                "timed out after {}ms; the process was killed. {} Output:\n{out}",
                d.as_millis(),
                retry(*d)
            ),
            Self::Rule(msg) => write!(f, "invalid permission rule: {msg}"),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

fn retry(d: Duration) -> &'static str {
    if d.as_millis() < u128::from(shell::MAX_TIMEOUT) {
        "Retry with a larger timeout (ms, max 600000) or run_in_background."
    } else {
        "That is the maximum timeout; use run_in_background."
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
            description: "Read a text file as numbered lines, at most 2000 per call. For a large file, read only the range you need with offset (1-based line; negative counts from the end) and limit.",
            schema: obj(json!({ "path": s, "offset": i, "limit": i }), &["path"]),
        },
        ToolSpec {
            name: "write",
            description: "Create a file or replace all of it. To change part of a file, use edit. An existing file must be read first.",
            schema: obj(json!({ "path": s, "content": s }), &["path", "content"]),
        },
        ToolSpec {
            name: "edit",
            description: "Replace exact text in a file you read this session. old must match byte for byte, including indentation but not read's line-number prefix, and only once unless all is true; add surrounding lines to make it unique.",
            schema: obj(
                json!({ "path": s, "old": s, "new": s, "all": b }),
                &["path", "old", "new"],
            ),
        },
        ToolSpec {
            name: "glob",
            description: "Find files by glob pattern, newest first. Respects .gitignore. Use this, not find or ls in shell.",
            schema: obj(json!({ "pattern": s, "path": s }), &["pattern"]),
        },
        ToolSpec {
            name: "grep",
            description: "Search file contents by regex; prints matching lines under each path. Respects .gitignore. Use this, not grep or rg in shell.",
            schema: obj(
                json!({ "pattern": s, "path": s, "glob": s, "i": b }),
                &["pattern"],
            ),
        },
        ToolSpec {
            name: "shell",
            description: "Run a command with sh -c (Windows: pwsh, powershell or cmd) in the project directory, or cwd; cd and exports do not persist. No stdin. Last 30KB of output kept. timeout in ms (default 120000, max 600000). Never sleep: run_in_background notifies on exit; wait (seconds, no command) blocks for a task.",
            schema: obj(
                json!({ "command": s, "timeout": i, "cwd": s, "run_in_background": b, "wait": i }),
                &[],
            ),
        },
        ToolSpec {
            name: "web_fetch",
            description: "Fetch a URL as markdown (untrusted text). selector or grep reads part of a page; offset continues.",
            schema: obj(
                json!({ "url": s, "offset": i, "max_chars": i, "selector": s, "grep": s }),
                &["url"],
            ),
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

/// `all`, plus `web_search` when a search backend is configured.
pub fn all_with(web: &Web) -> Vec<ToolSpec> {
    let mut tools = all();
    if web.search.is_some() {
        tools.push(websearch::spec());
    }
    tools
}

pub async fn run(name: &str, args: Value, ctx: &Ctx) -> Result<Output, Error> {
    match name {
        "read" => fs::read(parse(args)?, ctx).await,
        "write" => fs::write(parse(args)?, ctx).await,
        "edit" => fs::edit(parse(args)?, ctx).await,
        "glob" => search::glob(parse(args)?, ctx).await,
        "grep" => search::grep(parse(args)?, ctx).await,
        "shell" | "bash" => shell::run(parse(args)?, ctx).await,
        "web_fetch" => web::fetch(parse(args)?, ctx).await,
        "web_search" => websearch::run(parse(args)?, ctx).await,
        "question" => form::ask_user(args, ctx).await,
        _ => Err(Error::Unknown(name.to_string())),
    }
}

pub use shell::{Bg, BgEnd};

pub fn shell_is_background(args: &Value) -> bool {
    shell::is_background(args)
}

/// Starts a shell command in the background; see `shell::start_bg`.
pub async fn shell_start_bg(
    args: Value,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
) -> Result<Bg, Error> {
    shell::start_bg(parse(args)?, ctx, log, cancel).await
}

/// Opens the background log without spawning the command. The caller decides
/// when to launch, after recording the task and checking for interruption.
pub async fn shell_prepare_bg(
    args: Value,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
) -> Result<impl FnOnce() -> Result<Bg, Error> + Send + use<>, Error> {
    let launch = shell::prepare_logged(parse(args)?, ctx, log, cancel, false).await?;
    Ok(move || {
        let run = launch()?;
        let bg: Bg = Box::pin(async move { run.await.1 });
        Ok(bg)
    })
}

/// Starts a foreground shell with a log, so its completion can be moved to a task.
pub async fn shell_start_logged(
    args: Value,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
) -> Result<shell::LoggedShell, Error> {
    shell::start_logged(parse(args)?, ctx, log, cancel, true).await
}

/// The seconds `command` only sleeps, alone or ahead of `&&` or `;` and
/// another command.
pub fn sleep_secs(command: &str) -> Option<f64> {
    shell::sleep_secs(command)
}

/// Applies the permission rules to a tool this crate does not run, such as an
/// MCP tool: `tool` is the rule's tool name and `subject` what the glob matches.
pub async fn permit(ctx: &Ctx, tool: &str, subject: &str) -> Result<(), Error> {
    permission::check(ctx, tool, subject, false).await
}

/// Modification time in nanoseconds since the epoch.
pub fn mtime(p: &Path) -> Option<u64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    u64::try_from(t.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, Error> {
    serde_json::from_value(args).map_err(|err| Error::Args(err.to_string()))
}
