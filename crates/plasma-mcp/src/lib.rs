//! A native MCP client: the servers of `[mcp.<name>]` config tables, their
//! tools as `mcp__<server>__<tool>`, and one `call`. It speaks the stateless
//! 2026-07-28 revision (per-request `_meta`, `server/discover`,
//! `subscriptions/listen`) and the `initialize` handshake revisions
//! (2025-11-25 down to 2025-03-26) over stdio and streamable HTTP. A server is
//! probed with `server/discover` first and falls back to `initialize` when it
//! does not answer like a 2026-07-28 server. The kernel sees only `Servers`.
//!
//! A remote server that answers 401 needs a login (OAuth with PKCE and
//! dynamic client registration); the tokens refresh themselves.
//!
//! Not implemented: resources, prompts, sampling, roots, elicitation and tasks. A legacy server request other than `ping` is answered with
//! JSON-RPC error -32601, and a 2026-07-28 `input_required` result becomes a
//! tool error.

mod config;
#[cfg(test)]
mod disconnect_tests;
mod http;
#[cfg(any(windows, test))]
mod launch;
mod oauth;
mod rpc;
mod stdio;
mod tools;

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use config::{
    File, Server as ServerCfg, Transport, check_name, parse, parse_with, read_secret,
};
pub use rpc::Fail;

/// Deletes the saved login of `name` under `dir`.
pub fn forget_login(dir: &std::path::Path, name: &str) {
    oauth::forget(dir, name);
}
pub use tools::{Catalog, PREFIX, RESULT_MAX, Tool, changes};

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const PROBE_MAX: Duration = Duration::from_secs(30);
const FOREVER: Duration = Duration::from_secs(365 * 24 * 3600);
const PAGES: usize = 100;
const HEADER_MISMATCH: i64 = -32020;

fn speaks() -> String {
    std::iter::once(MODERN)
        .chain(LEGACY)
        .collect::<Vec<_>>()
        .join(", ")
}

enum Wire {
    Stdio(Box<stdio::Link>),
    Http(Arc<http::Link>),
}

/// One server connection. `modern` is the era it settled on: with it every
/// request carries the 2026-07-28 `_meta` and, over HTTP, its headers.
struct Link {
    wire: Wire,
    modern: AtomicBool,
}

impl Link {
    fn new(wire: Wire) -> Self {
        Self {
            wire,
            modern: AtomicBool::new(false),
        }
    }

    fn modern(&self) -> bool {
        self.modern.load(Ordering::Acquire)
    }

    fn set_modern(&self, v: bool) {
        self.modern.store(v, Ordering::Release);
    }

    /// Whether tool definitions carry `x-mcp-header` parameters to mirror.
    fn mirrors(&self) -> bool {
        self.modern() && matches!(self.wire, Wire::Http(_))
    }

    async fn call(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        self.call_with(method, params, &[], cancel, limit).await
    }

    async fn call_with(
        &self,
        method: &str,
        params: Value,
        extra: &[(String, String)],
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        let modern = self.modern();
        let params = if modern {
            rpc::with_meta(params)
        } else {
            params
        };
        match &self.wire {
            Wire::Stdio(l) => l.call(method, params, cancel, limit).await,
            Wire::Http(l) if modern => {
                let mut h = vec![
                    ("MCP-Protocol-Version".to_owned(), MODERN.to_owned()),
                    ("Mcp-Method".to_owned(), method.to_owned()),
                ];
                if method == "tools/call"
                    && let Some(n) = params.get("name").and_then(Value::as_str)
                {
                    h.push(("Mcp-Name".to_owned(), http::header_value(n)));
                }
                h.extend_from_slice(extra);
                l.call(method, params, &h, true, cancel, limit).await
            }
            Wire::Http(l) => l.call(method, params, &[], false, cancel, limit).await,
        }
    }

    async fn notify(&self, method: &str, params: &Value, limit: Duration) {
        match &self.wire {
            Wire::Stdio(l) => l.notify(method, params).await,
            Wire::Http(l) => l.notify(method, params, limit).await,
        }
    }

    async fn closed(&self) -> String {
        match &self.wire {
            Wire::Stdio(l) => l.closed().await,
            Wire::Http(l) => l.closed().await,
        }
    }

    async fn close(&self) {
        match &self.wire {
            Wire::Stdio(l) => l.close().await,
            Wire::Http(l) => l.close().await,
        }
    }

    async fn close_dead(&self) {
        match &self.wire {
            Wire::Stdio(l) => l.close().await,
            Wire::Http(l) => l.stop_reader().await,
        }
    }
}

enum State {
    Idle,
    Connecting,
    Ready(Vec<Tool>),
    Failed(String),
    NeedsAuth {
        challenge: String,
        note: Option<String>,
    },
    Off,
}

struct Entry {
    cfg: ServerCfg,
    state: Mutex<State>,
    link: Mutex<Option<Arc<Link>>>,
    protocol: Mutex<String>,
    reported: AtomicBool,
    task: Mutex<Option<JoinHandle<()>>>,
    auth: Option<Arc<oauth::Auth>>,
    login: Mutex<Option<JoinHandle<()>>>,
}

impl Entry {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn protocol(&self) -> String {
        self.protocol
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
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
    /// The protocol revision negotiated, empty until the server connected.
    pub protocol: String,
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
            Self::Timeout(d) => rpc::fmt_timeout(f, *d),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for CallError {}

/// Every configured server, connected in the background.
pub struct Servers {
    entries: RwLock<Vec<Arc<Entry>>>,
    changed: Arc<Notify>,
    http: reqwest::Client,
    cwd: PathBuf,
    creds: Option<PathBuf>,
    started: AtomicBool,
    start_lock: Mutex<()>,
}

impl Servers {
    /// Starts connecting and returns at once; a server that fails to start is
    /// reported by `take_failures` and its tools are absent. `cwd` is where a
    /// stdio server without its own `cwd` runs.
    pub fn start(cfgs: Vec<ServerCfg>, http: &reqwest::Client, cwd: PathBuf) -> Self {
        Self::start_with(cfgs, http, cwd, None)
    }

    /// `start`, with a directory for the OAuth tokens of remote servers; with
    /// none, a server that wants a login just fails.
    pub fn start_with(
        cfgs: Vec<ServerCfg>,
        http: &reqwest::Client,
        cwd: PathBuf,
        creds: Option<PathBuf>,
    ) -> Self {
        Self::init(cfgs, http, cwd, creds, false)
    }

    /// Registers configured servers without spawning child processes or HTTP
    /// handshakes until [`Self::ensure_started`] or [`Self::connect`] is
    /// called.
    pub fn start_lazy(
        cfgs: Vec<ServerCfg>,
        http: &reqwest::Client,
        cwd: PathBuf,
        creds: Option<PathBuf>,
    ) -> Self {
        Self::init(cfgs, http, cwd, creds, true)
    }

    fn init(
        cfgs: Vec<ServerCfg>,
        http: &reqwest::Client,
        cwd: PathBuf,
        creds: Option<PathBuf>,
        lazy: bool,
    ) -> Self {
        let started = !lazy || cfgs.is_empty();
        let entry = |c| {
            let initial = if lazy { State::Idle } else { State::Connecting };
            entry_of(c, creds.as_deref(), initial)
        };
        let entries = cfgs.into_iter().map(entry).collect();
        let this = Self {
            entries: RwLock::new(entries),
            changed: Arc::new(Notify::new()),
            http: http.clone(),
            cwd,
            creds,
            started: AtomicBool::new(started),
            start_lock: Mutex::new(()),
        };
        if !lazy {
            for e in &this.all() {
                this.spawn(e);
            }
        }
        this
    }

    /// Spawns any configured servers that are still idle. Idempotent; once all
    /// initial servers have started, subsequent calls return after a single
    /// atomic load.
    pub fn ensure_started(&self) {
        if self.started.load(Ordering::Acquire) {
            return;
        }
        let _guard = self
            .start_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.started.load(Ordering::Acquire) {
            return;
        }
        for e in &self.all() {
            let spawn = {
                let mut state = e.state();
                if matches!(*state, State::Idle) {
                    *state = State::Connecting;
                    e.reported.store(false, Ordering::Release);
                    true
                } else {
                    false
                }
            };
            if spawn {
                self.spawn(e);
            }
        }
        self.started.store(true, Ordering::Release);
    }

    fn all(&self) -> Vec<Arc<Entry>> {
        self.entries
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Starts `cfg` in place of the server of the same name, if any: the old
    /// connection ends and a stdio child is killed first.
    pub async fn replace(&self, cfg: ServerCfg) {
        self.remove(&cfg.name).await;
        let e = entry_of(cfg, self.creds.as_deref(), State::Connecting);
        self.entries
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::clone(&e));
        self.spawn(&e);
    }

    /// Makes the running servers match `cfgs`: one that is gone stops, one
    /// whose config changed restarts, one that is new starts, the rest are
    /// left alone.
    pub async fn apply(&self, cfgs: Vec<ServerCfg>) {
        let have: Vec<(String, ServerCfg)> = self
            .all()
            .iter()
            .map(|e| (e.cfg.name.clone(), e.cfg.clone()))
            .collect();
        for (name, _) in &have {
            if !cfgs.iter().any(|c| c.name == *name) {
                self.remove(name).await;
            }
        }
        for cfg in cfgs {
            if !have.iter().any(|(n, c)| *n == cfg.name && *c == cfg) {
                self.replace(cfg).await;
            }
        }
    }

    /// Stops and forgets one server. `false` when no server has this name.
    pub async fn remove(&self, name: &str) -> bool {
        if !self.disconnect(name).await {
            return false;
        }
        self.entries
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|e| e.cfg.name != name);
        self.changed.notify_waiters();
        true
    }

    fn spawn(&self, e: &Arc<Entry>) {
        if let Err(err) = check_name(&e.cfg.name) {
            *e.state() = State::Failed(err);
            return;
        }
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
        replace_task(e, task);
    }

    fn entry(&self, name: &str) -> Option<Arc<Entry>> {
        self.all().into_iter().find(|e| e.cfg.name == name)
    }

    /// Connects a server that is off or failed; a connecting or ready one is
    /// left alone. `false` when no server has this name.
    pub fn connect(&self, name: &str) -> bool {
        let Some(e) = self.entry(name) else {
            return false;
        };
        {
            let mut state = e.state();
            if matches!(*state, State::Connecting | State::Ready(_)) {
                return true;
            }
            *state = State::Connecting;
            e.reported.store(false, Ordering::Release);
        }
        stop_login(&e);
        self.spawn(&e);
        true
    }

    /// Stops one server: its connection ends, a stdio child is killed and its
    /// tools leave the next request. `false` when no server has this name.
    pub async fn disconnect(&self, name: &str) -> bool {
        let Some(e) = self.entry(name) else {
            return false;
        };
        stop_login(&e);
        stop_connection(&e).await;
        e.protocol
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        *e.state() = State::Off;
        self.changed.notify_waiters();
        true
    }

    pub fn is_empty(&self) -> bool {
        self.all().is_empty()
    }

    /// Waits until every server is ready or failed, at most `wait`.
    pub async fn settled(&self, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let n = self.changed.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if !self
                .all()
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
        self.all()
            .iter()
            .flat_map(|e| match &*e.state() {
                State::Ready(t) => t.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// The ready servers and their tool names.
    pub fn catalog(&self) -> Catalog {
        self.all()
            .iter()
            .filter_map(|e| match &*e.state() {
                State::Ready(t) => Some((
                    e.cfg.name.clone(),
                    t.iter().map(|t| t.name.clone()).collect(),
                )),
                _ => None,
            })
            .collect()
    }

    pub fn status(&self) -> Vec<Status> {
        self.all()
            .iter()
            .map(|e| {
                let (state, error, tools, tokens, tool_names) = match &*e.state() {
                    State::Idle => ("idle", None, 0, 0, Vec::new()),
                    State::Connecting => ("connecting", None, 0, 0, Vec::new()),
                    State::Ready(t) => (
                        "ready",
                        None,
                        t.len(),
                        t.iter().map(Tool::tokens).sum(),
                        t.iter().map(|t| t.name.clone()).collect(),
                    ),
                    State::Failed(m) => ("failed", Some(m.clone()), 0, 0, Vec::new()),
                    State::NeedsAuth { note, .. } => ("needs_auth", note.clone(), 0, 0, Vec::new()),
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
                    protocol: e.protocol(),
                }
            })
            .collect()
    }

    /// Servers that failed since the last call, each named once.
    pub fn take_failures(&self) -> Vec<(String, String)> {
        self.all()
            .iter()
            .filter_map(|e| match &*e.state() {
                State::Failed(m) if !e.reported.swap(true, Ordering::AcqRel) => {
                    Some((e.cfg.name.clone(), m.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn find(&self, name: &str) -> Option<(Arc<Entry>, Tool)> {
        self.all().iter().find_map(|e| match &*e.state() {
            State::Ready(t) => t
                .iter()
                .find(|t| t.name == name)
                .map(|t| (Arc::clone(e), t.clone())),
            _ => None,
        })
    }

    pub async fn call(
        &self,
        name: &str,
        args: Value,
        cancel: &CancellationToken,
    ) -> Result<String, CallError> {
        if cancel.is_cancelled() {
            return Err(CallError::Cancelled);
        }
        let (mut e, mut tool) = self
            .find(name)
            .ok_or_else(|| CallError::Unknown(name.to_owned()))?;
        let mut retried = false;
        let (link, res) = loop {
            let link = e
                .link
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
                .ok_or_else(|| CallError::Failed("the server is not connected".into()))?;
            let res = link
                .call_with(
                    "tools/call",
                    json!({ "name": tool.tool, "arguments": args }),
                    &tool.param_headers(&args),
                    cancel,
                    e.cfg.timeout,
                )
                .await;
            let stale = matches!(&res, Err(f) if f.modern_code() == Some(HEADER_MISMATCH));
            if stale && link.mirrors() && !retried {
                retried = true;
                if relist(&e, &link, &self.changed, cancel).await.is_ok()
                    && let Some(found) = self.find(name)
                {
                    (e, tool) = found;
                    continue;
                }
            }
            break (link, res);
        };
        let res = match res {
            Ok(v) => v,
            Err(Fail::Timeout(d)) => return Err(CallError::Timeout(d)),
            Err(Fail::Cancelled) => return Err(CallError::Cancelled),
            Err(Fail::Auth(challenge)) => {
                if let Some(task) = transition_if_current(
                    &e,
                    &link,
                    &self.changed,
                    State::NeedsAuth {
                        challenge,
                        note: None,
                    },
                ) {
                    if let Some(t) = task {
                        t.abort();
                        let _ = t.await;
                    }
                    link.close().await;
                }
                return Err(CallError::Failed(format!(
                    "{} needs a login; run `plasma mcp login {}`",
                    e.cfg.name, e.cfg.name
                )));
            }
            Err(Fail::Closed(why)) => {
                let msg = format!("server closed: {why}");
                if let Some(task) =
                    transition_if_current(&e, &link, &self.changed, State::Failed(msg.clone()))
                {
                    if let Some(t) = task {
                        t.abort();
                        let _ = t.await;
                    }
                    link.close_dead().await;
                }
                return Err(CallError::Failed(msg));
            }
            Err(other) => return Err(CallError::Failed(other.to_string())),
        };
        tools::render(&res).map_err(CallError::Failed)
    }

    /// Starts a login for a remote server that needs one: the URL for the
    /// browser comes back at once, and the server connects when the browser
    /// returns to the loopback port. A newer login replaces an older one.
    pub async fn login(&self, name: &str) -> Result<String, String> {
        let e = self.entry(name).ok_or("no server has this name")?;
        let Transport::Http { url, .. } = &e.cfg.transport else {
            return Err("login applies to HTTP servers".into());
        };
        let auth = e
            .auth
            .clone()
            .ok_or("this server has no login (it sets its own Authorization header)")?;
        let challenge = match &*e.state() {
            State::NeedsAuth { challenge, .. } => challenge.clone(),
            _ => String::new(),
        };
        let (open, flow) = oauth::begin(url, &challenge).await?;
        stop_login(&e);
        let (http, cwd, changed) = (
            self.http.clone(),
            self.cwd.clone(),
            Arc::clone(&self.changed),
        );
        let task = {
            let e = Arc::clone(&e);
            tokio::spawn(async move {
                match flow.finish(&auth).await {
                    Ok(()) => {
                        stop_connection(&e).await;
                        *e.state() = State::Connecting;
                        e.reported.store(false, Ordering::Release);
                        let t =
                            tokio::spawn(connect(Arc::clone(&e), http, cwd, Arc::clone(&changed)));
                        replace_task(&e, t);
                    }
                    Err(why) => {
                        *e.state() = State::NeedsAuth {
                            challenge,
                            note: Some(why),
                        };
                    }
                }
                changed.notify_waiters();
            })
        };
        *e.login.lock().unwrap_or_else(PoisonError::into_inner) = Some(task);
        Ok(open)
    }

    /// Forgets a server's tokens and reconnects it, which asks for a login
    /// again. `false` when no server has this name.
    pub async fn logout(&self, name: &str) -> bool {
        let Some(e) = self.entry(name) else {
            return false;
        };
        if let Some(a) = &e.auth {
            a.forget();
        }
        self.disconnect(name).await;
        self.connect(name)
    }

    /// Ends every server connection, all at once and within [`CLOSE_WAIT`] in
    /// all: aborts background tasks and pending logins, closes HTTP sessions,
    /// and kills and reaps stdio child processes.
    pub async fn shutdown(&self) {
        let stops: Vec<_> = self
            .all()
            .into_iter()
            .map(|e| async move {
                stop_login(&e);
                stop_connection(&e).await;
                e.protocol
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clear();
                let mut state = e.state();
                if matches!(*state, State::Connecting | State::Ready(_)) {
                    *state = State::Off;
                }
            })
            .collect();
        if stops.is_empty() {
            return;
        }
        let _ = tokio::time::timeout(CLOSE_WAIT, futures_util::future::join_all(stops)).await;
        self.changed.notify_waiters();
    }
}

const CLOSE_WAIT: Duration = Duration::from_secs(3);

impl Drop for Servers {
    fn drop(&mut self) {
        for e in &self.all() {
            if let Some(t) = e.task.lock().unwrap_or_else(PoisonError::into_inner).take() {
                t.abort();
            }
            stop_login(e);
        }
    }
}

fn entry_of(cfg: ServerCfg, creds: Option<&std::path::Path>, initial: State) -> Arc<Entry> {
    let auth = match (&cfg.transport, creds) {
        (Transport::Http { url, headers }, Some(dir))
            if !headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("authorization")) =>
        {
            Some(Arc::new(oauth::Auth::open(dir, &cfg.name, url)))
        }
        _ => None,
    };
    Arc::new(Entry {
        cfg,
        state: Mutex::new(initial),
        link: Mutex::new(None),
        protocol: Mutex::new(String::new()),
        reported: AtomicBool::new(false),
        task: Mutex::new(None),
        auth,
        login: Mutex::new(None),
    })
}

fn replace_task(e: &Entry, task: JoinHandle<()>) {
    if let Some(prev) = e
        .task
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace(task)
    {
        prev.abort();
    }
}

async fn stop_connection(e: &Entry) {
    let task = e.task.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(t) = task {
        t.abort();
        let _ = t.await;
    }
    let link = e.link.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(l) = link {
        l.close().await;
    }
}

fn clear_link(e: &Entry, link: &Arc<Link>) -> bool {
    let mut slot = e.link.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, link)) {
        *slot = None;
        true
    } else {
        false
    }
}

/// Atomically clears `e.link`, transitions `e` to `next`, and takes `e.task`
/// if `link` is still the active connection. Lock order matches
/// `stop_connection` (`task` -> `link` -> `state`).
fn transition_if_current(
    e: &Entry,
    link: &Arc<Link>,
    changed: &Notify,
    next: State,
) -> Option<Option<JoinHandle<()>>> {
    let mut task_slot = e.task.lock().unwrap_or_else(PoisonError::into_inner);
    let mut link_slot = e.link.lock().unwrap_or_else(PoisonError::into_inner);
    if !link_slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, link)) {
        return None;
    }
    *link_slot = None;
    *e.state() = next;
    let task = task_slot.take();
    drop(link_slot);
    drop(task_slot);
    changed.notify_waiters();
    Some(task)
}

fn stop_login(e: &Entry) {
    if let Some(t) = e
        .login
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        t.abort();
    }
}

fn denied(e: &Entry, changed: &Notify, f: Fail) {
    match f {
        Fail::Auth(challenge) => {
            *e.state() = State::NeedsAuth {
                challenge,
                note: None,
            };
            changed.notify_waiters();
        }
        other => fail(e, changed, other.to_string()),
    }
}

fn fail(e: &Entry, changed: &Notify, why: String) {
    *e.state() = State::Failed(why);
    changed.notify_waiters();
}

async fn connect(e: Arc<Entry>, http: reqwest::Client, cwd: PathBuf, changed: Arc<Notify>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let wire = match &e.cfg.transport {
        Transport::Stdio {
            command,
            args,
            env,
            cwd: own,
        } => stdio::Link::open(
            command,
            args,
            env,
            own.as_deref().unwrap_or(&cwd),
            tx.clone(),
        )
        .map(|l| Wire::Stdio(Box::new(l))),
        Transport::Http { url, headers } => Ok(Wire::Http(Arc::new(http::Link::open(
            http,
            url,
            headers,
            e.auth.clone(),
            tx.clone(),
        )))),
    };
    let link = match wire {
        Ok(w) => Arc::new(Link::new(w)),
        Err(f) => return fail(&e, &changed, f.to_string()),
    };
    *e.link.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&link));
    let connect_limit = e.cfg.timeout.min(CONNECT_TIMEOUT);
    let era = match negotiate(&link, connect_limit).await {
        Ok(era) => era,
        Err(f) => {
            let current = clear_link(&e, &link);
            link.close_dead().await;
            if current {
                denied(&e, &changed, f);
            }
            return;
        }
    };
    *e.protocol.lock().unwrap_or_else(PoisonError::into_inner) = era.version().to_owned();
    let raw = match list(&link, e.cfg.timeout, &CancellationToken::new()).await {
        Ok(raw) => raw,
        Err(f) => {
            let current = clear_link(&e, &link);
            link.close_dead().await;
            if current {
                denied(&e, &changed, f);
            }
            return;
        }
    };
    let tools = match tools::build(&e.cfg.name, &raw, e.cfg.tools.as_deref(), link.mirrors()) {
        Ok(t) => t,
        Err(why) => {
            let current = clear_link(&e, &link);
            link.close_dead().await;
            if current {
                fail(&e, &changed, why);
            }
            return;
        }
    };
    {
        let link_slot = e.link.lock().unwrap_or_else(PoisonError::into_inner);
        if !link_slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &link)) {
            return;
        }
        *e.state() = State::Ready(tools);
    }
    changed.notify_waiters();
    let listen = matches!(era, Era::Modern { listen: true });
    let sub = async {
        if listen {
            subscribe(&link, &tx).await;
        }
        std::future::pending::<()>().await;
    };
    tokio::pin!(sub);
    loop {
        tokio::select! {
            Some(()) = rx.recv() => {
                while rx.try_recv().is_ok() {}
                if let Err(Fail::Closed(why)) = relist(&e, &link, &changed, &CancellationToken::new()).await {
                    let msg = format!("server closed: {why}");
                    if transition_if_current(&e, &link, &changed, State::Failed(msg)).is_some() {
                        link.close_dead().await;
                    }
                    return;
                }
            }
            why = link.closed() => {
                let msg = format!("server closed: {why}");
                if transition_if_current(&e, &link, &changed, State::Failed(msg)).is_some() {
                    link.close_dead().await;
                }
                return;
            }
            () = &mut sub => {}
        }
    }
}

async fn relist(
    e: &Entry,
    link: &Arc<Link>,
    changed: &Notify,
    cancel: &CancellationToken,
) -> Result<(), Fail> {
    let raw = list(link, e.cfg.timeout, cancel).await?;
    let t = tools::build(&e.cfg.name, &raw, e.cfg.tools.as_deref(), link.mirrors())
        .map_err(Fail::Proto)?;
    let updated = {
        let link_slot = e.link.lock().unwrap_or_else(PoisonError::into_inner);
        if link_slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, link)) {
            *e.state() = State::Ready(t);
            true
        } else {
            false
        }
    };
    if updated {
        changed.notify_waiters();
    }
    Ok(())
}

/// What a server turned out to speak.
enum Era {
    Modern { listen: bool },
    Legacy(String),
}

impl Era {
    fn version(&self) -> &str {
        match self {
            Self::Modern { .. } => MODERN,
            Self::Legacy(v) => v,
        }
    }
}

fn pick_legacy(supported: &[String]) -> Result<(), Fail> {
    if supported.iter().any(|v| LEGACY.contains(&v.as_str())) {
        return Ok(());
    }
    Err(Fail::Proto(format!(
        "it supports MCP {}; plasma speaks {}",
        supported.join(", "),
        speaks()
    )))
}

/// Probes with `server/discover`, as the 2026-07-28 backward-compatibility
/// rules say. A discover result, or a 2026-07-28 protocol error, is a modern
/// server. Any other answer, or silence, is a legacy server, which gets the
/// `initialize` handshake on the same connection; only a failed connection or
/// refused credentials end it here.
async fn negotiate(link: &Link, limit: Duration) -> Result<Era, Fail> {
    let deadline = tokio::time::Instant::now() + limit;
    let probe = (limit / 2).min(PROBE_MAX).max(Duration::from_millis(1));
    link.set_modern(true);
    let found = link
        .call(
            "server/discover",
            json!({}),
            &CancellationToken::new(),
            probe,
        )
        .await;
    match found {
        Ok(r) if r.get("supportedVersions").is_some_and(Value::is_array) => {
            let versions = rpc::strings(r.get("supportedVersions"));
            if versions.iter().any(|v| v == MODERN) {
                let listen = r
                    .pointer("/capabilities/tools/listChanged")
                    .and_then(Value::as_bool)
                    == Some(true);
                return Ok(Era::Modern { listen });
            }
            pick_legacy(&versions)?;
        }
        Ok(_) => {}
        Err(f) => match f.modern_code() {
            Some(rpc::UNSUPPORTED_VERSION) => pick_legacy(&f.supported())?,
            Some(_) => return Err(f),
            None => match f {
                Fail::Closed(_)
                | Fail::Cancelled
                | Fail::Auth(_)
                | Fail::Status {
                    status: 401 | 403 | 407 | 429,
                    ..
                } => return Err(f),
                _ => {}
            },
        },
    }
    link.set_modern(false);
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining.is_zero() {
        return Err(Fail::Timeout(limit));
    }
    handshake(link, remaining, limit).await.map(Era::Legacy)
}

/// The `initialize` handshake of 2025-11-25 and earlier; the negotiated
/// revision.
async fn handshake(
    link: &Link,
    remaining: Duration,
    total_limit: Duration,
) -> Result<String, Fail> {
    let deadline = tokio::time::Instant::now() + remaining;
    let init = link
        .call(
            "initialize",
            json!({
                "protocolVersion": LEGACY[0],
                "capabilities": {},
                "clientInfo": { "name": "plasma", "version": env!("CARGO_PKG_VERSION") },
            }),
            &CancellationToken::new(),
            remaining,
        )
        .await
        .map_err(|f| match f {
            Fail::Timeout(_) => Fail::Timeout(total_limit),
            Fail::Rpc {
                code,
                message,
                data,
            } => Fail::Rpc {
                code,
                message: format!("{message}; plasma speaks MCP {}", speaks()),
                data,
            },
            other => other,
        })?;
    let v = init
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !LEGACY.contains(&v) {
        return Err(Fail::Proto(format!(
            "it speaks MCP {v:?}; plasma speaks {}",
            speaks()
        )));
    }
    if let Wire::Http(h) = &link.wire {
        h.set_version(v);
    }
    let notify_limit = deadline
        .saturating_duration_since(tokio::time::Instant::now())
        .max(Duration::from_millis(1));
    link.notify("notifications/initialized", &json!({}), notify_limit)
        .await;
    if let Wire::Http(h) = &link.wire {
        h.listen();
    }
    Ok(v.to_owned())
}

/// Holds a `subscriptions/listen` stream open for tool list changes, which
/// reach the connection's change channel as they arrive. A dropped stream is
/// reopened after a growing pause, with a re-list to catch what it missed.
async fn subscribe(link: &Link, changed: &mpsc::UnboundedSender<()>) {
    let mut wait = Duration::from_secs(1);
    let mut again = false;
    loop {
        if again {
            let _ = changed.send(());
        }
        again = true;
        let started = tokio::time::Instant::now();
        let res = link
            .call(
                "subscriptions/listen",
                json!({ "notifications": { "toolsListChanged": true } }),
                &CancellationToken::new(),
                FOREVER,
            )
            .await;
        if matches!(res, Err(Fail::Closed(_) | Fail::Auth(_) | Fail::Cancelled)) {
            return;
        }
        wait = if started.elapsed() > Duration::from_secs(30) {
            Duration::from_secs(1)
        } else {
            (wait * 2).min(Duration::from_secs(60))
        };
        tokio::time::sleep(wait).await;
    }
}

async fn list(link: &Link, limit: Duration, cancel: &CancellationToken) -> Result<Vec<Value>, Fail> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..PAGES {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |c| json!({ "cursor": c }));
        let page = link.call("tools/list", params, cancel, limit).await?;
        if let Some(t) = page.get("tools").and_then(Value::as_array) {
            out.extend(t.iter().cloned());
        }
        cursor = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        if cursor.is_none() {
            return Ok(out);
        }
    }
    Err(Fail::Proto(format!(
        "tools/list has more than {PAGES} pages"
    )))
}

#[cfg(test)]
mod lazy_tests {
    use super::*;

    type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

    fn stdio_cfg(name: &str, command: &str, args: Vec<String>) -> ServerCfg {
        ServerCfg {
            name: name.to_owned(),
            transport: Transport::Stdio {
                command: command.to_owned(),
                args,
                env: Vec::new(),
                cwd: None,
            },
            tools: None,
            timeout: Duration::from_secs(5),
        }
    }

    #[cfg(unix)]
    fn touch_cfg(name: &str, path: &std::path::Path) -> ServerCfg {
        stdio_cfg(
            name,
            "/bin/sh",
            vec![
                "-c".into(),
                format!("printf x >> '{}'", path.to_string_lossy()),
            ],
        )
    }

    #[tokio::test]
    async fn start_lazy_spawns_nothing_and_shuts_down_immediately() -> Result {
        let dir = tempfile::tempdir()?;
        let marker = dir.path().join("ran");
        let client = reqwest::Client::new();
        #[cfg(unix)]
        let cfg = touch_cfg("lazy", &marker);
        #[cfg(not(unix))]
        let cfg = stdio_cfg("lazy", "nonexistent-mcp-server", Vec::new());

        let servers = Servers::start_lazy(vec![cfg], &client, dir.path().to_path_buf(), None);
        assert_eq!(servers.status()[0].state, "idle");
        assert!(servers.tools().is_empty());
        assert!(servers.catalog().is_empty());
        assert!(servers.take_failures().is_empty());

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!marker.exists(), "lazy startup must not spawn processes");

        let started = tokio::time::Instant::now();
        servers.shutdown().await;
        assert!(started.elapsed() < Duration::from_millis(200));
        assert!(!marker.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ensure_started_starts_once_and_is_idempotent() -> Result {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("starts");
        let client = reqwest::Client::new();
        let servers = Servers::start_lazy(
            vec![touch_cfg("lazy", &log)],
            &client,
            dir.path().to_path_buf(),
            None,
        );
        assert_eq!(servers.status()[0].state, "idle");
        assert!(!log.exists());

        servers.ensure_started();
        servers.ensure_started();
        servers.ensure_started();
        servers.settled(Duration::from_secs(5)).await;

        assert_ne!(servers.status()[0].state, "idle");
        assert_eq!(std::fs::read_to_string(&log)?, "x");

        servers.ensure_started();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(std::fs::read_to_string(&log)?, "x");

        servers.shutdown().await;
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn connect_and_disconnect_single_lazy_entry() -> Result {
        let dir = tempfile::tempdir()?;
        let log_a = dir.path().join("a");
        let log_b = dir.path().join("b");
        let client = reqwest::Client::new();
        let servers = Servers::start_lazy(
            vec![touch_cfg("a", &log_a), touch_cfg("b", &log_b)],
            &client,
            dir.path().to_path_buf(),
            None,
        );

        assert!(servers.disconnect("a").await);
        assert_eq!(servers.status()[0].state, "off");
        assert!(!log_a.exists());

        assert!(servers.connect("b"));
        servers.settled(Duration::from_secs(5)).await;
        assert_eq!(std::fs::read_to_string(&log_b)?, "x");
        assert!(!log_a.exists());

        servers.ensure_started();
        servers.settled(Duration::from_secs(5)).await;
        assert_eq!(servers.status()[0].state, "off");
        assert!(!log_a.exists());
        assert_eq!(std::fs::read_to_string(&log_b)?, "x");

        servers.shutdown().await;
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_connect_spawns_only_once() -> Result {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("starts");
        let client = reqwest::Client::new();
        let servers = Arc::new(Servers::start_lazy(
            vec![touch_cfg("lazy", &log)],
            &client,
            dir.path().to_path_buf(),
            None,
        ));

        let barrier = Arc::new(tokio::sync::Barrier::new(8));
        let tasks: Vec<_> = (0..8)
            .map(|_| {
                let s = Arc::clone(&servers);
                let b = Arc::clone(&barrier);
                tokio::spawn(async move {
                    b.wait().await;
                    assert!(s.connect("lazy"));
                })
            })
            .collect();
        for t in tasks {
            t.await?;
        }
        servers.settled(Duration::from_secs(5)).await;
        assert_eq!(std::fs::read_to_string(&log)?, "x");
        servers.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn replace_task_aborts_previous_join_handle() -> Result {
        let cfg = stdio_cfg("a", "/bin/true", Vec::new());
        let entry = entry_of(cfg, None, State::Idle);
        let first = tokio::spawn(std::future::pending::<()>());
        let first_abort = first.abort_handle();
        replace_task(&entry, first);
        assert!(!first_abort.is_finished());

        let second = tokio::spawn(std::future::pending::<()>());
        let second_abort = second.abort_handle();
        replace_task(&entry, second);
        tokio::task::yield_now().await;
        assert!(first_abort.is_finished());
        assert!(!second_abort.is_finished());

        stop_connection(&entry).await;
        assert!(second_abort.is_finished());
        Ok(())
    }
}
