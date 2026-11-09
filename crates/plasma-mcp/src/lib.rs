//! A native MCP client: the servers of `[mcp.<name>]` config tables, their
//! tools as `mcp__<server>__<tool>`, and one `call`. It speaks the
//! `initialize` handshake revisions (2025-11-25 down to 2025-03-26) over stdio
//! and streamable HTTP. The kernel sees only `Servers`, so the whole crate can
//! move into a cell later.
//!
//! Not implemented: the stateless 2026-07-28 revision, resources, prompts,
//! sampling, roots, elicitation, OAuth and tasks. A server request other than
//! `ping` is answered with JSON-RPC error -32601.

mod config;
mod http;
mod rpc;
mod stdio;
mod tools;

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use config::{File, Server as ServerCfg, Transport, parse};
pub use rpc::Fail;
pub use tools::{PREFIX, RESULT_MAX, Tool};

const LATEST: &str = "2025-11-25";
const SUPPORTED: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const PAGES: usize = 100;

enum Link {
    Stdio(stdio::Link),
    Http(Arc<http::Link>),
}

impl Link {
    async fn call(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        match self {
            Self::Stdio(l) => l.call(method, params, cancel, limit).await,
            Self::Http(l) => l.call(method, params, cancel, limit).await,
        }
    }

    async fn notify(&self, method: &str, params: &Value) {
        match self {
            Self::Stdio(l) => l.notify(method, params).await,
            Self::Http(l) => l.notify(method, params).await,
        }
    }

    async fn closed(&self) -> String {
        match self {
            Self::Stdio(l) => l.closed().await,
            Self::Http(l) => l.closed().await,
        }
    }
}

enum State {
    Connecting,
    Ready(Vec<Tool>),
    Failed(String),
    Off,
}

struct Entry {
    cfg: ServerCfg,
    state: Mutex<State>,
    link: Mutex<Option<Arc<Link>>>,
    reported: AtomicBool,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Entry {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A server's state for `plasma doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub name: String,
    pub state: &'static str,
    pub error: Option<String>,
    pub transport: String,
    pub tools: usize,
    pub tokens: usize,
    pub tool_names: Vec<String>,
}

/// Why a call failed. `Display` is what the model sees.
#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    Unknown(String),
    Failed(String),
    Timeout(Duration),
    Cancelled,
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(n) => write!(f, "unknown tool: {n}"),
            Self::Failed(m) => f.write_str(m),
            Self::Timeout(d) => write!(f, "timed out after {}s", d.as_secs()),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for CallError {}

/// Every configured server, connected in the background.
pub struct Servers {
    entries: Vec<Arc<Entry>>,
    changed: Arc<Notify>,
    http: reqwest::Client,
    cwd: PathBuf,
}

impl Servers {
    /// Starts connecting and returns at once; a server that fails to start is
    /// reported by `take_failures` and its tools are absent. `cwd` is where a
    /// stdio server without its own `cwd` runs.
    pub fn start(cfgs: Vec<ServerCfg>, http: &reqwest::Client, cwd: PathBuf) -> Self {
        let this = Self {
            entries: cfgs
                .into_iter()
                .map(|cfg| {
                    Arc::new(Entry {
                        cfg,
                        state: Mutex::new(State::Connecting),
                        link: Mutex::new(None),
                        reported: AtomicBool::new(false),
                        task: Mutex::new(None),
                    })
                })
                .collect(),
            changed: Arc::new(Notify::new()),
            http: http.clone(),
            cwd,
        };
        for e in &this.entries {
            this.spawn(e);
        }
        this
    }

    fn spawn(&self, e: &Arc<Entry>) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            *e.state() = State::Failed("there is no async runtime".into());
            return;
        };
        let task = rt.spawn(connect(
            Arc::clone(e),
            self.http.clone(),
            self.cwd.clone(),
            Arc::clone(&self.changed),
        ));
        *e.task.lock().unwrap_or_else(PoisonError::into_inner) = Some(task);
    }

    fn entry(&self, name: &str) -> Option<&Arc<Entry>> {
        self.entries.iter().find(|e| e.cfg.name == name)
    }

    /// Connects a server that is off or failed; a connecting or ready one is
    /// left alone. `false` when no server has this name.
    pub fn connect(&self, name: &str) -> bool {
        let Some(e) = self.entry(name) else {
            return false;
        };
        if matches!(*e.state(), State::Connecting | State::Ready(_)) {
            return true;
        }
        *e.state() = State::Connecting;
        e.reported.store(false, Ordering::Release);
        self.spawn(e);
        true
    }

    /// Stops one server: its connection ends, a stdio child is killed and its
    /// tools leave the next request. `false` when no server has this name.
    pub async fn disconnect(&self, name: &str) -> bool {
        let Some(e) = self.entry(name) else {
            return false;
        };
        let task = e.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(t) = task {
            t.abort();
        }
        let link = e.link.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(l) = link
            && let Link::Http(h) = &*l
        {
            h.close().await;
        }
        *e.state() = State::Off;
        self.changed.notify_waiters();
        true
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Waits until every server is ready or failed, at most `wait`.
    pub async fn settled(&self, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let n = self.changed.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if !self
                .entries
                .iter()
                .any(|e| matches!(*e.state(), State::Connecting))
            {
                return;
            }
            tokio::select! {
                () = &mut n => {}
                () = tokio::time::sleep_until(deadline) => return,
            }
        }
    }

    /// The tools of every ready server, in config order.
    pub fn tools(&self) -> Vec<Tool> {
        self.entries
            .iter()
            .flat_map(|e| match &*e.state() {
                State::Ready(t) => t.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    pub fn status(&self) -> Vec<Status> {
        self.entries
            .iter()
            .map(|e| {
                let (state, error, tools, tokens, tool_names) = match &*e.state() {
                    State::Connecting => ("connecting", None, 0, 0, Vec::new()),
                    State::Ready(t) => (
                        "ready",
                        None,
                        t.len(),
                        t.iter().map(Tool::tokens).sum(),
                        t.iter().map(|t| t.name.clone()).collect(),
                    ),
                    State::Failed(m) => ("failed", Some(m.clone()), 0, 0, Vec::new()),
                    State::Off => ("off", None, 0, 0, Vec::new()),
                };
                Status {
                    name: e.cfg.name.clone(),
                    state,
                    error,
                    transport: e.cfg.transport.label(),
                    tools,
                    tokens,
                    tool_names,
                }
            })
            .collect()
    }

    /// Servers that failed since the last call, each named once.
    pub fn take_failures(&self) -> Vec<(String, String)> {
        self.entries
            .iter()
            .filter_map(|e| match &*e.state() {
                State::Failed(m) if !e.reported.swap(true, Ordering::AcqRel) => {
                    Some((e.cfg.name.clone(), m.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub async fn call(
        &self,
        name: &str,
        args: Value,
        cancel: &CancellationToken,
    ) -> Result<String, CallError> {
        let found = self.entries.iter().find_map(|e| match &*e.state() {
            State::Ready(t) => t
                .iter()
                .find(|t| t.name == name)
                .map(|t| (Arc::clone(e), t.tool.clone())),
            _ => None,
        });
        let (e, tool) = found.ok_or_else(|| CallError::Unknown(name.to_owned()))?;
        let link = e
            .link
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| CallError::Failed("the server is not connected".into()))?;
        let res = link
            .call(
                "tools/call",
                json!({ "name": tool, "arguments": args }),
                cancel,
                e.cfg.timeout,
            )
            .await
            .map_err(|f| match f {
                Fail::Timeout(d) => CallError::Timeout(d),
                Fail::Cancelled => CallError::Cancelled,
                other => CallError::Failed(other.to_string()),
            })?;
        tools::render(&res).map_err(CallError::Failed)
    }

    /// Ends HTTP sessions. Stdio children die when the servers drop.
    pub async fn shutdown(&self) {
        for e in &self.entries {
            let link = e
                .link
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(l) = link
                && let Link::Http(h) = &*l
            {
                h.close().await;
            }
        }
    }
}

impl Drop for Servers {
    fn drop(&mut self) {
        for e in &self.entries {
            if let Some(t) = e.task.lock().unwrap_or_else(PoisonError::into_inner).take() {
                t.abort();
            }
        }
    }
}

fn fail(e: &Entry, changed: &Notify, why: String) {
    *e.state() = State::Failed(why);
    changed.notify_waiters();
}

async fn connect(e: Arc<Entry>, http: reqwest::Client, cwd: PathBuf, changed: Arc<Notify>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let link = match &e.cfg.transport {
        Transport::Stdio {
            command,
            args,
            env,
            cwd: own,
        } => stdio::Link::open(command, args, env, own.as_deref().unwrap_or(&cwd), tx)
            .map(Link::Stdio),
        Transport::Http { url, headers } => Ok(Link::Http(Arc::new(http::Link::open(
            http, url, headers, tx,
        )))),
    };
    let link = match link {
        Ok(l) => Arc::new(l),
        Err(f) => return fail(&e, &changed, f.to_string()),
    };
    *e.link.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&link));
    let listed = match handshake(&link).await {
        Ok(()) => list(&link, e.cfg.timeout).await,
        Err(f) => Err(f),
    };
    let tools = match listed
        .map_err(|f| f.to_string())
        .and_then(|raw| tools::build(&e.cfg.name, &raw, e.cfg.tools.as_deref()))
    {
        Ok(t) => t,
        Err(why) => return fail(&e, &changed, why),
    };
    *e.state() = State::Ready(tools);
    changed.notify_waiters();
    loop {
        tokio::select! {
            Some(()) = rx.recv() => {
                while rx.try_recv().is_ok() {}
                let again = list(&link, e.cfg.timeout)
                    .await
                    .map_err(|f| f.to_string())
                    .and_then(|raw| tools::build(&e.cfg.name, &raw, e.cfg.tools.as_deref()));
                if let Ok(t) = again {
                    *e.state() = State::Ready(t);
                    changed.notify_waiters();
                }
            }
            why = link.closed() => return fail(&e, &changed, format!("server closed: {why}")),
        }
    }
}

async fn handshake(link: &Link) -> Result<(), Fail> {
    let init = link
        .call(
            "initialize",
            json!({
                "protocolVersion": LATEST,
                "capabilities": {},
                "clientInfo": { "name": "plasma", "version": env!("CARGO_PKG_VERSION") },
            }),
            &CancellationToken::new(),
            CONNECT_TIMEOUT,
        )
        .await
        .map_err(|f| match f {
            Fail::Rpc { code, message } => Fail::Rpc {
                code,
                message: format!(
                    "{message}; plasma speaks MCP {} and not the stateless 2026-07-28 revision",
                    SUPPORTED.join(", ")
                ),
            },
            other => other,
        })?;
    let v = init
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !SUPPORTED.contains(&v) {
        return Err(Fail::Proto(format!(
            "it speaks MCP {v:?}; plasma speaks {}",
            SUPPORTED.join(", ")
        )));
    }
    if let Link::Http(h) = link {
        h.set_version(v);
    }
    link.notify("notifications/initialized", &json!({})).await;
    if let Link::Http(h) = link {
        h.listen();
    }
    Ok(())
}

async fn list(link: &Link, limit: Duration) -> Result<Vec<Value>, Fail> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..PAGES {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |c| json!({ "cursor": c }));
        let page = link
            .call("tools/list", params, &CancellationToken::new(), limit)
            .await?;
        if let Some(t) = page.get("tools").and_then(Value::as_array) {
            out.extend(t.iter().cloned());
        }
        cursor = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            return Ok(out);
        }
    }
    Err(Fail::Proto(format!(
        "tools/list has more than {PAGES} pages"
    )))
}
