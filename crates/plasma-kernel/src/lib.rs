//! The session kernel: prompt admission, the turn and step loop, restart
//! recovery and the live event bus. One writer thread owns the store; every
//! durable event is broadcast after it commits.

pub mod agent;
mod bgshell;
pub mod bindings;
pub mod board;
pub mod cache;
mod compact;
mod context;
mod ends;
mod goal;
mod history;
mod hooks;
mod input;
pub mod mcpcfg;
pub mod mcpimport;
#[cfg(unix)]
mod memory;
mod notify;
pub mod permission;
pub mod prompt;
mod questions;
mod readers;
pub mod resources;
mod session_errors;
mod session_inspect;
mod session_resume;
pub mod skill;
pub mod skills;
mod suggestion;
mod task;
mod turn;
mod warm;
pub mod wording;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aclp::events::{
    ErrorOccurredParams, Failure, ModelChangedParams, ModelRef, RunCancellationRequestedParams,
    SessionEndedParams, SessionStartedParams, WorkspaceChange, WorkspaceChangedParams,
    WorkspaceRef,
};
pub use compact::Buffer;
pub use context::{ContextBreakdown, ContextCategory, ContextItem, ContextLimit};
use plasma_provider::{Effort, Key};
use plasma_store::{Event, NewEvent, Reader, SessionRecovery, Store};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, broadcast, mpsc as queue, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use hooks::{
    Binding, Delivery, EMITTED, GUARDED, Hook, Lifecycle, OnError, Outcome, Seen, Stats, Title,
    result_schema,
};
pub use plasma_mcp::Status as McpStatus;
pub use suggestion::PROMPT_SUGGESTED;

/// Opens `url` with `$BROWSER`, else the default browser (`termux-open-url`
/// under Termux); no answer is waited for.
pub fn open_url(url: &str) {
    let browser = std::env::var("BROWSER").ok();
    let tool = browser.clone().unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(target_os = "android") {
            "termux-open-url"
        } else if cfg!(windows) {
            "rundll32"
        } else {
            "xdg-open"
        }
        .to_owned()
    });
    let mut cmd = std::process::Command::new(tool);
    if browser.is_none() && cfg!(windows) {
        cmd.arg("url.dll,FileProtocolHandler");
    }
    let _ = cmd
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}
pub use plasma_store::{Message, Part, Session, Snapshot, Tail};
pub use plasma_tools::{Action, Provider, Reply, Rule, Rules, Search, Web};
pub use questions::{Asked, Question, Status as QuestionStatus, validate as validate_answer};
pub use task::{AgentResult, AgentSpec, Task, attached as attached_tasks};

pub mod kind {
    pub use plasma_store::kind::{
        MESSAGE_CREATED, MESSAGE_PART_UPDATED, PERMISSION_GRANTED, SESSION_COMPACTED,
        SESSION_CREATED, SESSION_DELETED, SESSION_UPDATED,
    };
    pub const PROMPT_QUEUED: &str = "prompt.queued";
    pub const PROMPT_CANCELLED: &str = "prompt.cancelled";
    pub const QUEUE_CLEARED: &str = "queue.cleared";
    pub const TURN_STARTED: &str = "turn.started";
    pub const TURN_FINISHED: &str = "turn.finished";
    pub const STEP_STARTED: &str = "step.started";
    pub const STEP_FINISHED: &str = "step.finished";
    pub const STEP_FAILED: &str = "step.failed";
    pub const STEP_RETRYING: &str = "step.retrying";
    pub const REQUEST_OPENED: &str = "request.opened";
    pub const REQUEST_RESOLVED: &str = "request.resolved";
    pub const PART_DELTA: &str = "part.delta";
    pub const HOOK_DECISION: &str = "hook.decision";
    pub const HOOK_SKIPPED: &str = "hook.skipped";
    pub const MCP_FAILED: &str = "mcp.failed";
    pub const RESOURCES: &str = "resources.updated";
    pub const RESOURCES_NOTED: &str = "resources.noted";
    pub const TASK_UPDATED: &str = "task.updated";
    /// A post on an agent tree's team board, kept on the root session.
    pub const BOARD_POSTED: &str = "board.posted";
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Store(plasma_store::Error),
    Provider(plasma_provider::Error),
    /// No usable model; the message says what to connect or select.
    NoModel(String),
    UnknownSession(String),
    QueueFull(String),
    Busy(String),
    Config(String),
    /// A request the caller can fix, such as a move to a missing directory.
    Invalid(String),
    /// An unknown agent type or task.
    Agent(String),
    /// Something that is missing may only be missing for now; trying again can
    /// work.
    Unavailable(String),
    /// No skill or command by this name.
    UnknownCommand(String),
    /// An explicit background shell did not detach.
    ShellStart(plasma_tools::Error),
    UnknownQuestion(String),
    QuestionClosed(String),
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => e.fmt(f),
            Self::Provider(e) => e.fmt(f),
            Self::NoModel(msg) => f.write_str(msg),
            Self::UnknownSession(id) => write!(f, "unknown session {id}"),
            Self::QueueFull(id) => write!(f, "prompt queue is full for session {id}"),
            Self::Busy(id) => write!(f, "session {id} is running a turn"),
            Self::Config(msg)
            | Self::Invalid(msg)
            | Self::Agent(msg)
            | Self::Unavailable(msg)
            | Self::QuestionClosed(msg) => f.write_str(msg),
            Self::UnknownQuestion(id) => write!(f, "unknown question {id}"),
            Self::UnknownCommand(n) => write!(f, "no command or skill named {n}"),
            Self::ShellStart(e) => write!(f, "background shell: {e}"),
            Self::Stopped => f.write_str("kernel is shut down"),
        }
    }
}

impl std::error::Error for Error {}

impl From<plasma_store::Error> for Error {
    fn from(e: plasma_store::Error) -> Self {
        Self::Store(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    Off,
    ReadOnly,
    /// A local interactive client is available to answer each mutation request.
    Interactive,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub providers: Vec<plasma_provider::Provider>,
    pub cred_dir: PathBuf,
    /// Default `<provider>/<model>` for sessions without their own.
    pub model: Option<String>,
    pub system: Option<String>,
    pub rules: Rules,
    pub memory: Memory,
    /// Reasoning effort, clamped to what each model takes; a session model
    /// written `<provider>/<model>#<effort>` overrides it.
    pub effort: Effort,
    /// Global APPEND.md for opt-in prompt suggestions; None disables the extra model call.
    pub suggestion_preferences: Option<PathBuf>,
    pub queue: usize,
    pub idle: Duration,
    pub bus: usize,
    /// Native hooks, run before ACLP bindings, in order.
    pub hooks: Vec<Arc<dyn Hook>>,
    pub aclp: Vec<Binding>,
    /// MCP servers, connected lazily on first turn or `mcp.list` when
    /// `mcp_lazy` is true, or when the kernel opens otherwise.
    pub mcp: Vec<plasma_mcp::ServerCfg>,
    /// Defer connecting `mcp` servers until the first turn or `mcp.list`.
    /// Defaults to `true`.
    pub mcp_lazy: bool,
    /// Servers that are configured but do not run, each with the reason, so
    /// `mcp_status` can list them.
    pub mcp_off: Vec<(String, String)>,
    /// Deadline for a native request hook; ACLP bindings carry their own.
    pub hook_deadline: Duration,
    /// Bounded notification queue per hook; overflow is counted and dropped.
    pub hook_queue: usize,
    pub web: Arc<plasma_tools::Web>,
    /// Learn each ready provider's reasoning levels in the background when the
    /// kernel opens, unless a day-old result is saved.
    pub discover: bool,
    pub cache: cache::Cache,
    /// Context kept free before a step compacts.
    pub buffer: Buffer,
    pub skills: skills::Settings,
    /// Where skills come from; `skills::discover` outside tests.
    pub skill_load: skills::Load,
    /// Child sessions that run at once across every session; the rest wait
    /// their turn. `None` is unlimited.
    pub max_agents: Option<usize>,
    /// `[agents] fast` and `strong`: the `<provider>/<model>` a subagent gets
    /// when the model asks for that tier. Unset tiers inherit the parent.
    pub fast_model: Option<String>,
    pub strong_model: Option<String>,
    /// `[resources]`; off here so an embedded kernel never samples the host
    /// unless asked, while `plasma` turns it on by default.
    pub resources: resources::Settings,
    /// How long a model's shell call waits before it detaches as a background
    /// task; an operator's `!` command detaches after 2 s.
    pub shell_grace: Duration,
}

impl Config {
    pub fn new(providers: Vec<plasma_provider::Provider>, cred_dir: PathBuf) -> Self {
        Self {
            providers,
            cred_dir,
            model: None,
            system: None,
            rules: Rules::default(),
            memory: Memory::ReadOnly,
            effort: Effort::HIGH,
            suggestion_preferences: None,
            queue: 32,
            idle: Duration::from_secs(600),
            bus: 1024,
            hooks: vec![Arc::new(Title)],
            aclp: Vec::new(),
            mcp: Vec::new(),
            mcp_lazy: true,
            mcp_off: Vec::new(),
            hook_deadline: Duration::from_millis(50),
            hook_queue: 256,
            web: Arc::default(),
            discover: false,
            cache: cache::Cache::default(),
            buffer: Buffer::default(),
            skills: skills::Settings::default(),
            skill_load: skills::discover,
            max_agents: None,
            fast_model: None,
            strong_model: None,
            resources: resources::Settings {
                enabled: false,
                ..resources::Settings::default()
            },
            shell_grace: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct NewSession {
    pub title: String,
    pub directory: String,
    pub model: Option<String>,
    pub agent: Option<String>,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Started,
    Queued(usize),
    Duplicate,
}

/// `after` is the newest durable `stream_seq` when a live event was sent.
#[derive(Debug, Clone)]
pub enum Signal {
    Durable(Event),
    Live {
        after: i64,
        session_id: String,
        kind: &'static str,
        data: Value,
    },
}

#[derive(Clone)]
pub struct Kernel {
    inner: Arc<Inner>,
}

impl fmt::Debug for Kernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kernel")
            .field("epoch", &self.inner.epoch)
            .finish_non_exhaustive()
    }
}

const DISCOVERY: &str = "discovery";

struct Inner {
    cfg: Config,
    /// `cfg.providers` plus providers installed while the kernel runs.
    providers: std::sync::RwLock<Vec<plasma_provider::Provider>>,
    dir: PathBuf,
    http: reqwest::Client,
    tx: mpsc::Sender<Cmd>,
    readers: readers::Readers,
    model_selection: tokio::sync::Mutex<()>,
    bus: broadcast::Sender<Signal>,
    head: Arc<AtomicI64>,
    ends: Arc<ends::Ends>,
    runs: Mutex<HashMap<String, Run>>,
    asks: Mutex<HashMap<String, Pending>>,
    epoch: String,
    writer: Mutex<Option<thread::JoinHandle<()>>>,
    hooks: std::sync::RwLock<Arc<Vec<Arc<dyn Hook>>>>,
    mcp: plasma_mcp::Servers,
    mcp_off: std::sync::RwLock<Vec<(String, String)>>,
    mcp_seen: Mutex<HashMap<String, plasma_mcp::Catalog>>,
    #[cfg(unix)]
    memory_seen: Mutex<HashMap<String, String>>,
    /// One queue per hook that takes notifications; cleared on shutdown.
    notify: Mutex<Vec<Notifier>>,
    drops: Arc<AtomicU64>,
    /// Set by `shutdown`; nothing is admitted after it.
    stopping: AtomicBool,
    tasks: Mutex<HashMap<String, task::Live>>,
    /// A child holds one for its whole turn and children never wait on other
    /// children, so a full cap cannot deadlock. Waiters are served in order.
    slots: Arc<Semaphore>,
    resume: tokio::sync::Mutex<()>,
    snap: tokio::sync::Mutex<()>,
    question_lock: tokio::sync::Mutex<()>,
    notes: Mutex<HashMap<String, notify::Notes>>,
    resources: Mutex<resources::State>,
    resource_low: AtomicBool,
    skill_cfg: std::sync::RwLock<skills::Settings>,
    buffer: std::sync::RwLock<Buffer>,
    /// The skill index per session directory, rebuilt when a file it read
    /// changes.
    skill_index: Mutex<HashMap<PathBuf, Arc<skills::Index>>>,
}

enum Cmd {
    Append(
        Vec<NewEvent>,
        oneshot::Sender<plasma_store::Result<Vec<Event>>>,
    ),
    Reader(oneshot::Sender<plasma_store::Result<Reader>>),
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Forget {
    Deleted,
    Released,
}

#[derive(Default)]
struct Run {
    queue: VecDeque<Job>,
    /// Present only while a turn's steps run; taking it is the interrupt.
    cancel: Option<CancellationToken>,
    task: Option<JoinHandle<()>>,
    /// Set while `delete` waits for the turn; admission is refused.
    deleting: bool,
    /// What the turn's skills pre-approved with `allowed-tools`.
    grants: Vec<Rule>,
    /// The model a skill chose for the turn.
    model: Option<String>,
    /// Cancels the idle cache-warming pings.
    warm: Option<CancellationToken>,
    suggestion: Option<CancellationToken>,
    /// Present while a step waits out its retry backoff; notifying it retries now.
    wake: Option<Arc<tokio::sync::Notify>>,
}

impl Run {
    fn idle(&self) -> bool {
        self.queue.is_empty()
            && self.task.is_none()
            && !self.deleting
            && self.warm.is_none()
            && self.suggestion.is_none()
            && self.wake.is_none()
    }
}

/// An open permission or question request, answered through `reply`.
struct Pending {
    sid: String,
    call_id: String,
    /// `(tool, subject)` of a permission request, kept by `grant`.
    grant: Option<(String, String)>,
    tx: oneshot::Sender<Reply>,
}

#[derive(Default)]
struct Job {
    request_id: Option<String>,
    text: Option<String>,
    files: Vec<Attachment>,
    /// A command the user ran with `!`; it runs instead of a model turn.
    shell: Option<(String, bool)>,
    /// Joins the running turn at its next step boundary instead of waiting
    /// for the turn to end.
    steer: bool,
    /// `/compact`: the id of the summary it writes, instead of a model turn.
    compact: Option<String>,
    /// A message a client or the kernel wrote, shown by its description.
    synthetic: Option<Synthetic>,
    /// The agent type an operator prompt mentions; it runs instead of a
    /// model turn.
    agent: Option<String>,
    /// `/name args`: the skill expands into a message of its own when the
    /// turn starts.
    command: Option<Invocation>,
    done: Option<oneshot::Sender<Result<()>>>,
}

struct Invocation {
    name: String,
    args: String,
}

#[derive(Clone)]
struct Synthetic {
    description: Option<String>,
    metadata: Option<Value>,
}

/// A file attached to a prompt, already read and size-capped.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attachment {
    pub path: String,
    pub text: String,
}

impl Kernel {
    /// Opens the store and marks every turn a previous process left running
    /// as interrupted. Each interrupted top-level turn runs again, then the
    /// prompts still queued behind it, in order.
    pub fn compaction_buffer(&self) -> Buffer {
        *self
            .inner
            .buffer
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies a new compaction trigger from the next step on.
    pub fn set_compaction_buffer(&self, b: Buffer) {
        *self
            .inner
            .buffer
            .write()
            .unwrap_or_else(PoisonError::into_inner) = b;
    }

    pub fn providers(&self) -> Vec<plasma_provider::Provider> {
        self.inner
            .providers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Where each provider's discovered reasoning levels are kept.
    pub fn discovery_dir(&self) -> PathBuf {
        self.inner.dir.join(DISCOVERY)
    }

    pub fn cred_dir(&self) -> &Path {
        &self.inner.cfg.cred_dir
    }

    /// Adds a provider, replacing one of the same name, for the next request,
    /// clears stale discovery data, and triggers background discovery.
    pub fn put_provider(&self, provider: plasma_provider::Provider) {
        let dir = self.discovery_dir();
        {
            let mut providers = self
                .inner
                .providers
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(prev) = providers.iter().find(|c| c.name == provider.name) {
                plasma_provider::forget(&dir, prev);
            }
            plasma_provider::forget(&dir, &provider);
            providers.retain(|c| c.name != provider.name);
            providers.push(provider.clone());
        }
        self.spawn_discover(provider);
    }

    /// Removes a provider by name for subsequent requests and drops its cached
    /// discovery data. Returns `true` if a provider was removed.
    pub fn remove_provider(&self, name: &str) -> bool {
        let dir = self.discovery_dir();
        let mut providers = self
            .inner
            .providers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(pos) = providers.iter().position(|c| c.name == name) else {
            return false;
        };
        let old = providers.remove(pos);
        plasma_provider::forget(&dir, &old);
        true
    }

    /// Drops cached discovery data for `name` and reruns discovery in the
    /// background when discovery is enabled.
    pub fn discover_provider(&self, name: &str) {
        let provider = self
            .inner
            .providers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|c| c.name == name)
            .cloned();
        if let Some(provider) = provider {
            plasma_provider::forget(&self.discovery_dir(), &provider);
            self.spawn_discover(provider);
        }
    }

    fn spawn_discover(&self, provider: plasma_provider::Provider) {
        if self.inner.cfg.discover
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let (http, cred, dir) = (
                self.inner.http.clone(),
                self.inner.cfg.cred_dir.clone(),
                self.discovery_dir(),
            );
            rt.spawn(async move {
                let Ok(key) = plasma_provider::key(&http, &provider, &cred).await else {
                    return;
                };
                let _ = tokio::time::timeout(
                    Duration::from_secs(10),
                    plasma_provider::discover(&http, &provider, key.as_ref(), Some(&dir)),
                )
                .await;
            });
        }
    }

    pub fn open(dir: &Path, cfg: Config) -> Result<Self> {
        let drops = Arc::new(AtomicU64::new(0));
        let hooks = hooks(&cfg)?;
        let mut store = Store::open(dir)?;
        pin_legacy_session_models(&mut store, cfg.model.as_deref())?;
        // Resumed subagents answer their parent's agent call before recover
        // settles the tool calls no task will finish.
        let resume = task::recover(&mut store)?;
        let resumed: HashSet<String> = resume.iter().map(|t| t.session_id.clone()).collect();
        let mut queued = recover(&mut store, &resumed)?;
        queued.extend(notify::recover(&mut store)?);
        let read = store.reader()?;
        let head = Arc::new(AtomicI64::new(read.head()?));
        let (bus, _) = broadcast::channel(cfg.bus.max(1));
        let notify = notifiers(&hooks, &cfg, &drops, &bus, &head)?;
        let (tx, rx) = mpsc::channel();
        let ends = Arc::new(ends::Ends::default());
        let writer = {
            let bus = bus.clone();
            let head = Arc::clone(&head);
            let ends = Arc::clone(&ends);
            thread::Builder::new()
                .name("plasma-store".into())
                .spawn(move || write_loop(store, &rx, &bus, &head, &ends))
                .map_err(|e| Error::Store(e.into()))?
        };
        let http = plasma_provider::http_client().map_err(Error::Provider)?;
        let stale: Vec<plasma_provider::Provider> = cfg
            .providers
            .iter()
            .filter(|c| !plasma_provider::saved(&dir.join(DISCOVERY), c))
            .cloned()
            .collect();
        let cwd = std::env::current_dir().unwrap_or_else(|_| dir.to_owned());
        let creds = Some(dir.join("credentials"));
        let mcp = if cfg.mcp_lazy {
            plasma_mcp::Servers::start_lazy(cfg.mcp.clone(), &http, cwd, creds)
        } else {
            plasma_mcp::Servers::start_with(cfg.mcp.clone(), &http, cwd, creds)
        };
        let k = Self {
            inner: Arc::new(Inner {
                http,
                mcp,
                mcp_off: std::sync::RwLock::new(cfg.mcp_off.clone()),
                mcp_seen: Mutex::default(),
                #[cfg(unix)]
                memory_seen: Mutex::default(),
                providers: std::sync::RwLock::new(cfg.providers.clone()),
                skill_cfg: std::sync::RwLock::new(cfg.skills),
                buffer: std::sync::RwLock::new(cfg.buffer),
                skill_index: Mutex::default(),
                slots: Arc::new(Semaphore::new(
                    cfg.max_agents.map_or(Semaphore::MAX_PERMITS, |n| {
                        n.clamp(1, Semaphore::MAX_PERMITS)
                    }),
                )),
                cfg,
                dir: dir.to_owned(),
                tx,
                readers: readers::Readers::new(dir, read),
                model_selection: tokio::sync::Mutex::new(()),
                bus,
                head,
                ends,
                runs: Mutex::new(HashMap::new()),
                asks: Mutex::new(HashMap::new()),
                epoch: id("epoch"),
                writer: Mutex::new(Some(writer)),
                hooks: std::sync::RwLock::new(Arc::new(hooks)),
                notify: Mutex::new(notify),
                drops,
                stopping: AtomicBool::new(false),
                tasks: Mutex::new(HashMap::new()),
                resume: tokio::sync::Mutex::new(()),
                snap: tokio::sync::Mutex::new(()),
                question_lock: tokio::sync::Mutex::new(()),
                notes: Mutex::new(HashMap::new()),
                resources: Mutex::default(),
                resource_low: AtomicBool::new(false),
            }),
        };
        for (sid, job) in queued {
            k.admit(&sid, job)?;
        }
        for t in resume {
            k.resume_task(t);
        }
        if k.inner.cfg.discover
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            for provider in stale {
                let (http, cred, dir) = (
                    k.inner.http.clone(),
                    k.inner.cfg.cred_dir.clone(),
                    k.discovery_dir(),
                );
                rt.spawn(async move {
                    let Ok(key) = plasma_provider::key(&http, &provider, &cred).await else {
                        return;
                    };
                    let _ = tokio::time::timeout(
                        Duration::from_secs(10),
                        plasma_provider::discover(&http, &provider, key.as_ref(), Some(&dir)),
                    )
                    .await;
                });
            }
        }
        Ok(k)
    }

    fn hook_list(&self) -> Arc<Vec<Arc<dyn Hook>>> {
        Arc::clone(
            &self
                .inner
                .hooks
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Replaces the ACLP bindings for later events; native hooks stay. A
    /// binding that does not build leaves the current ones in place.
    pub fn set_aclp(&self, bindings: Vec<Binding>) -> Result<()> {
        let mut cfg = self.inner.cfg.clone();
        cfg.aclp = bindings;
        let hooks = hooks(&cfg)?;
        for (name, s) in self.aclp_stats() {
            if let Some(h) = hooks.iter().find(|h| h.actor() == name) {
                h.restore(s);
            }
        }
        let notify = notifiers(
            &hooks,
            &cfg,
            &self.inner.drops,
            &self.inner.bus,
            &self.inner.head,
        )?;
        if self.inner.stopping.load(Ordering::Acquire) {
            return Err(Error::Stopped);
        }
        *self
            .inner
            .hooks
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(hooks);
        *self
            .inner
            .notify
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = notify;
        Ok(())
    }

    /// Counters of every ACLP binding, by name, since it was loaded.
    pub fn aclp_stats(&self) -> Vec<(String, Stats)> {
        self.hook_list()
            .iter()
            .filter_map(|h| h.stats().map(|s| (h.actor().to_owned(), s)))
            .collect()
    }

    /// Starts any configured MCP servers whose startup was deferred by
    /// `mcp_lazy`.
    pub fn mcp_ensure_started(&self) {
        self.inner.mcp.ensure_started();
    }

    /// Every configured MCP server and its state, the ones that do not run
    /// last with the reason.
    pub fn mcp_status(&self) -> Vec<McpStatus> {
        let mut out = self.inner.mcp.status();
        out.extend(
            self.mcp_off()
                .into_iter()
                .map(|(name, why)| plasma_mcp::Status {
                    name,
                    state: "disabled",
                    error: Some(why),
                    transport: String::new(),
                    tools: 0,
                    tokens: 0,
                    tool_names: Vec::new(),
                    protocol: String::new(),
                }),
        );
        out
    }

    /// Connects one MCP server for this process; its tools join the next request.
    pub fn mcp_connect(&self, name: &str) -> Result<()> {
        if self.inner.mcp.connect(name) {
            return Ok(());
        }
        Err(self.mcp_unavailable(name))
    }

    /// Disconnects one MCP server: a stdio child is killed and its tools leave
    /// the next request.
    pub async fn mcp_disconnect(&self, name: &str) -> Result<()> {
        if self.inner.mcp.disconnect(name).await {
            return Ok(());
        }
        Err(self.mcp_unavailable(name))
    }

    /// Starts the OAuth login of a remote MCP server; the URL to open comes
    /// back at once.
    pub async fn mcp_login(&self, name: &str) -> Result<String> {
        if !self.inner.mcp.status().iter().any(|s| s.name == name) {
            return Err(self.mcp_unavailable(name));
        }
        self.inner
            .mcp
            .login(name)
            .await
            .map_err(|e| Error::Invalid(format!("mcp {name}: {e}")))
    }

    /// Forgets a remote MCP server's tokens and reconnects it.
    pub async fn mcp_logout(&self, name: &str) -> Result<()> {
        if self.inner.mcp.logout(name).await {
            return Ok(());
        }
        Err(self.mcp_unavailable(name))
    }

    fn mcp_off(&self) -> Vec<(String, String)> {
        self.inner
            .mcp_off
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Runs what the config layers resolve to now, starting, restarting and
    /// stopping only the servers that differ; their tools join the next request.
    pub async fn mcp_apply(&self, r: mcpcfg::Resolved) {
        *self
            .inner
            .mcp_off
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = r.off;
        self.inner.mcp.apply(r.run).await;
    }

    fn mcp_unavailable(&self, name: &str) -> Error {
        match self.mcp_off().into_iter().find(|(n, _)| n == name) {
            Some((_, why)) => Error::Invalid(format!("mcp {name}: {why}")),
            None => Error::Invalid(format!("no mcp server named {name}")),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Signal> {
        self.inner.bus.subscribe()
    }

    /// Receivers on the event bus, for tests of what attaches to it.
    #[doc(hidden)]
    pub fn bus_receivers(&self) -> usize {
        self.inner.bus.receiver_count()
    }

    /// A read-only connection of its own, for snapshots and SSE tails.
    pub async fn reader(&self) -> Result<Reader> {
        let (tx, rx) = oneshot::channel();
        self.inner
            .tx
            .send(Cmd::Reader(tx))
            .map_err(|_| Error::Stopped)?;
        Ok(rx.await.map_err(|_| Error::Stopped)??)
    }

    pub async fn create(&self, s: NewSession) -> Result<String> {
        let model = match &s.model {
            Some(m) => {
                self.resolve(m).await?;
                Some(m.clone())
            }
            None => self.model_selection()?.1,
        };
        let sid = session_id()?;
        let slug = (s.parent_id.is_some() || s.agent.is_some())
            .then(|| agent::slug(s.agent.as_deref().unwrap_or(&s.title), &sid));
        let data = json!({
            "parent_id": s.parent_id,
            "title": s.title,
            "directory": s.directory,
            "model": model,
            "model_scoped": true,
            "agent": s.agent,
            "slug": slug,
        });
        self.append(vec![ev(&sid, kind::SESSION_CREATED, data)])
            .await?;
        self.emit(
            &sid,
            Lifecycle::SessionStarted(SessionStartedParams {
                session_id: sid.clone(),
                run_id: None,
                agent_id: None,
                reason: None,
                parent_session_id: s.parent_id,
            }),
        );
        self.workspace(&sid, &s.directory, WorkspaceChange::Opened);
        Ok(sid)
    }

    /// Stops the session's turn, drops its queue, then deletes it.
    pub async fn delete(&self, sid: &str) -> Result<()> {
        self.session(sid)?;
        #[cfg(test)]
        let _ = bgshell::BEFORE_DELETE_RUN.try_with(|f| f());
        let task = {
            let mut runs = self.runs();
            let run = runs.entry(sid.to_owned()).or_default();
            run.deleting = true;
            run.queue.clear();
            run.stop_suggestion();
            if let Some(c) = run.warm.take() {
                c.cancel();
            }
            if let Some(c) = run.cancel.take() {
                c.cancel();
            }
            run.task.take()
        };
        // Shell startup registers its task before taking the runs lock to
        // detach. Close that handoff before sweeping the registered tasks.
        self.cancel_children(sid);
        if let Some(t) = task {
            let _ = t.await;
        }
        let deleted = self
            .append(vec![ev(sid, kind::SESSION_DELETED, json!({}))])
            .await;
        self.runs().remove(sid);
        self.forget(sid, Forget::Deleted);
        deleted?;
        self.emit(
            sid,
            Lifecycle::SessionEnded(SessionEndedParams {
                session_id: sid.to_owned(),
                run_id: None,
                agent_id: None,
                reason: Some("deleted".into()),
            }),
        );
        Ok(())
    }

    /// Drops what a subagent session keeps in memory once its queue is empty:
    /// its run slot, MCP baseline and notification state. Top-level sessions
    /// stay, and a later turn of a subagent starts them again.
    fn release(&self, sid: &str) {
        if self.session(sid).is_ok_and(|s| s.parent_id.is_none()) {
            return;
        }
        {
            let mut runs = self.runs();
            if let Some(run) = runs.get_mut(sid) {
                run.stop_suggestion();
                if !run.idle() {
                    return;
                }
            }
            runs.remove(sid);
        }
        self.forget(sid, Forget::Released);
    }

    fn forget(&self, sid: &str, why: Forget) {
        self.inner
            .mcp_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(sid);
        #[cfg(unix)]
        self.inner
            .memory_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(sid);
        self.resource_state().forget(sid);
        let mut notes = self.notes();
        if why == Forget::Deleted || notes.get(sid).is_some_and(notify::Notes::idle) {
            notes.remove(sid);
        }
    }

    /// Admits a prompt. A request id already admitted for this session is a
    /// no-op; a prompt while a turn runs joins the bounded queue and steers
    /// the turn at its next step boundary.
    pub async fn prompt(&self, sid: &str, request_id: &str, text: &str) -> Result<Admission> {
        self.prompt_files(sid, request_id, text, Vec::new(), true)
            .await
    }

    /// `steer` false waits for the running turn to end.
    pub async fn prompt_files(
        &self,
        sid: &str,
        request_id: &str,
        text: &str,
        files: Vec<Attachment>,
        steer: bool,
    ) -> Result<Admission> {
        let job = Job {
            files,
            steer,
            ..Job::default()
        };
        self.enqueue(sid, request_id, text, job, true).await
    }

    /// Admits `/name args`: the user message is the text as typed, and the
    /// skill, resolved now, expands when its turn starts. It waits for a
    /// running turn to end.
    pub async fn command(
        &self,
        sid: &str,
        request_id: &str,
        name: &str,
        args: &str,
    ) -> Result<Admission> {
        let s = self.session(sid)?;
        self.warm_index(Path::new(&s.directory)).await;
        let idx = self.skills(Path::new(&s.directory));
        let Some(skill) = idx.find(name).filter(|k| k.user) else {
            return Err(Error::UnknownCommand(name.to_owned()));
        };
        let args = args.trim();
        let text = if args.is_empty() {
            format!("/{name}")
        } else {
            format!("/{name} {args}")
        };
        let job = Job {
            command: Some(Invocation {
                name: skill.name.clone(),
                args: args.to_owned(),
            }),
            ..Job::default()
        };
        self.enqueue(sid, request_id, &text, job, true).await
    }

    pub fn skill_settings(&self) -> skills::Settings {
        *self
            .inner
            .skill_cfg
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies `[skills]` now; the index is read again on next use.
    pub fn set_skill_settings(&self, s: skills::Settings) {
        *self
            .inner
            .skill_cfg
            .write()
            .unwrap_or_else(PoisonError::into_inner) = s;
    }

    /// The skills a session in `dir` offers; none while `[skills] enabled` is
    /// off. The index is rebuilt once a file or folder it read changes.
    pub fn skills(&self, dir: &Path) -> Arc<skills::Index> {
        if !self.skill_settings().enabled {
            return Arc::default();
        }
        self.index(dir)
    }

    fn fresh_index(&self, dir: &Path) -> Option<Arc<skills::Index>> {
        let cached = self
            .inner
            .skill_index
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(dir)
            .cloned();
        cached.filter(|i| i.fresh())
    }

    /// Builds the index off the async runtime when the cached one is stale,
    /// so the synchronous reads that follow find it ready.
    pub(crate) async fn warm_index(&self, dir: &Path) {
        if self.fresh_index(dir).is_some() {
            return;
        }
        let (k, d) = (self.clone(), dir.to_owned());
        let _ = tokio::task::spawn_blocking(move || k.index(&d)).await;
    }

    fn index(&self, dir: &Path) -> Arc<skills::Index> {
        if let Some(idx) = self.fresh_index(dir) {
            return idx;
        }
        let idx = Arc::new(skills::build(dir, self.inner.cfg.skill_load));
        for w in &idx.warnings {
            log::warn!(target: "plasma_kernel::skills", "{w}");
        }
        let mut cache = self
            .inner
            .skill_index
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(dir.to_owned(), Arc::clone(&idx));
        idx
    }

    /// The agent types a session in `dir` offers: the built-in and `.plasma`
    /// ones, then those of plugins, which `[skills] enabled` does not hide: a
    /// running agent keeps the tool limits of its definition.
    pub fn agent_defs(&self, dir: &Path) -> Vec<agent::Def> {
        let mut defs = agent::defs(dir);
        for d in &self.index(dir).agents {
            defs.retain(|x| x.name != d.name);
            defs.push(d.clone());
        }
        defs
    }

    /// Applies what a loaded skill asks of the session's turn until it ends:
    /// the calls the `allowed-tools` of it and the skills it `uses`
    /// pre-approve, and its `model` and `effort` when they name a model the
    /// kernel can run.
    pub(crate) fn apply_for_turn(&self, sid: &str, chain: &[&skill::Skill]) {
        let Some(skill) = chain.first() else {
            return;
        };
        let rules: Vec<Rule> = chain
            .iter()
            .flat_map(|s| skills::grants(&s.allowed))
            .filter_map(|(tool, pattern)| Rule::new(tool, &pattern, Action::Allow).ok())
            .collect();
        let current = || self.session(sid).ok().and_then(|s| s.model);
        let model = match (&skill.with_model, &skill.with_effort) {
            (None, None) => None,
            (Some(m), None) => Some(m.clone()),
            (m, Some(e)) => m
                .clone()
                .or_else(current)
                .map(|b| format!("{}#{e}", b.split('#').next().unwrap_or(&b))),
        }
        .filter(|m| self.describe_model(m).is_ok());
        if let Some(run) = self.runs().get_mut(sid) {
            run.grants.extend(rules);
            if model.is_some() {
                run.model = model;
            }
        }
    }

    /// Admits a message the model reads like a prompt but the transcript
    /// shows by its `description`.
    pub async fn synthetic(
        &self,
        sid: &str,
        request_id: &str,
        text: &str,
        description: Option<String>,
        metadata: Option<Value>,
        steer: bool,
    ) -> Result<Admission> {
        let job = Job {
            steer,
            synthetic: Some(Synthetic {
                description,
                metadata,
            }),
            ..Job::default()
        };
        self.enqueue(sid, request_id, text, job, true).await
    }

    /// `bounded` false skips the queue limit, for task notifications that
    /// would otherwise be lost.
    async fn enqueue(
        &self,
        sid: &str,
        request_id: &str,
        text: &str,
        mut job: Job,
        bounded: bool,
    ) -> Result<Admission> {
        let s = self.session(sid)?;
        let event_id = format!("prompt:{sid}:{request_id}");
        if self.read(|r| Ok(r.has(&event_id)?))? {
            return Ok(Admission::Duplicate);
        }
        self.model_for(&s).await?;
        if bounded
            && self
                .runs()
                .get(sid)
                .is_some_and(|r| r.queue.len() >= self.inner.cfg.queue)
        {
            return Err(Error::QueueFull(sid.to_owned()));
        }
        let intent = if job.steer { "steer" } else { "queue" };
        if job.synthetic.is_none() && job.command.is_none() && s.parent_id.is_none() {
            self.warm_index(Path::new(&s.directory)).await;
            job.agent = agent::mentioned(&self.agent_defs(Path::new(&s.directory)), text)
                .map(|d| d.name.clone());
            job.steer &= job.agent.is_none();
        }
        let mut data = json!({
            "request_id": request_id, "text": text,
            "files": job.files, "steer": job.steer, "agent": job.agent, "intent": intent,
        });
        if let Some(c) = &job.command {
            data["command"] = json!({ "name": c.name, "args": c.args });
        }
        if let Some(s) = &job.synthetic {
            data["synthetic"] = json!(true);
            data["description"] = json!(s.description);
            data["metadata"] = json!(s.metadata);
        }
        let queued = NewEvent {
            id: event_id,
            aggregate_id: sid.to_owned(),
            kind: kind::PROMPT_QUEUED.to_owned(),
            version: 1,
            data,
        };
        if let Some(run) = self.runs().get_mut(sid) {
            run.stop_suggestion();
        }
        match self.append(vec![queued]).await {
            Err(Error::Store(plasma_store::Error::Duplicate(_))) => {
                return Ok(Admission::Duplicate);
            }
            r => r?,
        };
        job.request_id = Some(request_id.to_owned());
        job.text = Some(text.to_owned());
        let steer = job.steer;
        let admission = self.admit(sid, job)?;
        self.input_admitted(sid, request_id, admission, steer)
            .await?;
        Ok(admission)
    }

    /// Runs a user command in the session's directory as a turn of its own,
    /// queued like a prompt, and returns when it exits or is interrupted.
    pub async fn shell(&self, sid: &str, command: &str) -> Result<()> {
        self.user_shell(sid, command, false).await
    }

    pub async fn user_shell(&self, sid: &str, command: &str, background: bool) -> Result<()> {
        self.session(sid)?;
        if self
            .runs()
            .get(sid)
            .is_some_and(|r| r.queue.len() >= self.inner.cfg.queue)
        {
            return Err(Error::QueueFull(sid.to_owned()));
        }
        let (tx, rx) = oneshot::channel();
        self.admit(
            sid,
            Job {
                shell: Some((command.to_owned(), background)),
                done: Some(tx),
                ..Job::default()
            },
        )?;
        rx.await.map_err(|_| Error::Stopped)?
    }

    /// Queues a summary of the session's history, which then replaces that
    /// history as model input. Returns the summary's message id.
    pub async fn compact(&self, sid: &str) -> Result<String> {
        self.session(sid)?;
        if self
            .runs()
            .get(sid)
            .is_some_and(|r| r.queue.len() >= self.inner.cfg.queue)
        {
            return Err(Error::QueueFull(sid.to_owned()));
        }
        let cid = id("msg");
        self.admit(
            sid,
            Job {
                compact: Some(cid.clone()),
                ..Job::default()
            },
        )?;
        Ok(cid)
    }

    /// Drops a prompt still waiting in the queue. False when it already
    /// started or was never queued.
    pub async fn cancel_queued(&self, sid: &str, request_id: &str) -> Result<bool> {
        self.session(sid)?;
        let removed = self.runs().get_mut(sid).is_some_and(|r| {
            let n = r.queue.len();
            r.queue
                .retain(|j| j.request_id.as_deref() != Some(request_id));
            r.queue.len() < n
        });
        if removed {
            self.append(vec![ev(
                sid,
                kind::PROMPT_CANCELLED,
                json!({ "request_id": request_id }),
            )])
            .await?;
        }
        Ok(removed)
    }

    /// Allows an open permission request and keeps an allow rule for its
    /// tool and subject, for the session or for every session in its
    /// directory. False when the request is not open.
    pub async fn grant(&self, request_id: &str, project: bool) -> Result<bool> {
        let open = self
            .asks()
            .get(request_id)
            .and_then(|p| Some((p.sid.clone(), p.grant.clone()?)));
        let Some((sid, (tool, pattern))) = open else {
            return Ok(false);
        };
        let scope = if project {
            project_scope(&self.session(&sid)?.directory)
        } else {
            sid.clone()
        };
        self.append(vec![ev(
            &scope,
            kind::PERMISSION_GRANTED,
            json!({ "tool": tool, "pattern": pattern, "session_id": sid }),
        )])
        .await?;
        Ok(self.reply(request_id, Reply::Allow))
    }

    /// Moves the session to `directory`, resolved against its current one.
    /// Returns the new directory.
    pub async fn move_to(&self, sid: &str, directory: &str) -> Result<String> {
        let s = self.session(sid)?;
        let to = Path::new(&s.directory).join(directory);
        let to = std::fs::canonicalize(&to)
            .ok()
            .filter(|p| p.is_dir())
            .ok_or_else(|| Error::Invalid(format!("{} is not a directory", to.display())))?
            .to_string_lossy()
            .into_owned();
        self.append(vec![ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "directory": to }),
        )])
        .await?;
        self.workspace(sid, &to, WorkspaceChange::Updated);
        Ok(to)
    }

    /// Tells ACLP servers the project a session works in: its git root, else
    /// its directory.
    fn workspace(&self, sid: &str, dir: &str, change: WorkspaceChange) {
        let place = prompt::place(Path::new(dir));
        let root = place["root"].as_str().unwrap_or(dir);
        let name = place["repo"].as_str().map(str::to_owned).or_else(|| {
            Path::new(dir)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        });
        self.emit(
            sid,
            Lifecycle::WorkspaceChanged(WorkspaceChangedParams {
                session_id: Some(sid.to_owned()),
                run_id: None,
                agent_id: None,
                workspace: WorkspaceRef {
                    uri: format!("file://{root}"),
                    name,
                },
                change,
            }),
        );
    }

    /// Runs a new turn on the existing history, for a failed or interrupted
    /// turn.
    pub async fn retry(&self, sid: &str) -> Result<Admission> {
        let s = self.session(sid)?;
        self.model_for(&s).await?;
        if self.runs().get(sid).is_some_and(|r| r.task.is_some()) {
            return Err(Error::Busy(sid.to_owned()));
        }
        self.admit(sid, Job::default())
    }

    /// Ends the backoff of a step waiting to retry a failed model request.
    /// Returns false when no step is waiting.
    pub fn retry_now(&self, sid: &str) -> bool {
        let Some(w) = self.runs().get_mut(sid).and_then(|r| r.wake.take()) else {
            return false;
        };
        w.notify_one();
        true
    }

    /// True while a turn runs or a queued job waits to start.
    pub fn running(&self, sid: &str) -> bool {
        self.runs().get(sid).is_some_and(|r| r.task.is_some())
    }

    /// Cancels the running turn; the first queued prompt starts next. Returns
    /// false when nothing was running.
    pub fn interrupt(&self, sid: &str) -> bool {
        let Some(c) = self.runs().get_mut(sid).and_then(|r| r.cancel.take()) else {
            return false;
        };
        c.cancel();
        self.emit(
            sid,
            Lifecycle::RunCancellationRequested(RunCancellationRequestedParams {
                session_id: sid.to_owned(),
                run_id: None,
                agent_id: None,
                reason: Some("user".into()),
            }),
        );
        true
    }

    /// Answers an open permission or question request. Returns false when
    /// the request is not open, for example after its turn was interrupted.
    pub fn reply(&self, request_id: &str, reply: Reply) -> bool {
        self.asks()
            .remove(request_id)
            .is_some_and(|p| p.tx.send(reply).is_ok())
    }

    /// Applies from the next step on.
    pub async fn set_model(&self, sid: &str, model: &str) -> Result<()> {
        self.select_model_for(Some(sid), Some(model), None).await?;
        Ok(())
    }

    pub async fn set_title(&self, sid: &str, title: &str) -> Result<()> {
        self.session(sid)?;
        self.append(vec![ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "title": title }),
        )])
        .await?;
        Ok(())
    }

    /// Aborts every turn without writing an outcome, so the next start marks
    /// them interrupted, then stops the writer.
    pub async fn shutdown(&self) {
        self.inner.stopping.store(true, Ordering::Release);
        for run in self.runs().values_mut() {
            run.stop_suggestion();
            if let Some(c) = run.warm.take() {
                c.cancel();
            }
        }
        let tasks: Vec<_> = self
            .runs()
            .values_mut()
            .filter_map(|r| r.task.take())
            .collect();
        for t in &tasks {
            t.abort();
        }
        for t in tasks {
            let _ = t.await;
        }
        self.abort_tasks();
        self.inner
            .notify
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.inner.mcp.shutdown().await;
        let _ = self.inner.tx.send(Cmd::Stop);
        let writer = self
            .inner
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(h) = writer {
            let _ = tokio::task::spawn_blocking(move || h.join()).await;
        }
    }

    fn admit(&self, sid: &str, job: Job) -> Result<Admission> {
        let mut runs = self.runs();
        let run = runs.entry(sid.to_owned()).or_default();
        if self.inner.stopping.load(Ordering::Acquire) {
            return Err(Error::Stopped);
        }
        if run.deleting {
            return Err(Error::UnknownSession(sid.to_owned()));
        }
        if let Some(c) = run.warm.take() {
            c.cancel();
        }
        run.stop_suggestion();
        run.queue.push_back(job);
        if run.task.is_some() {
            return Ok(Admission::Queued(run.queue.len()));
        }
        run.task = Some(tokio::spawn(turn::drive(self.clone(), sid.to_owned())));
        Ok(Admission::Started)
    }

    /// Runs `f` on a read connection of its own, off the async workers.
    async fn query<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Reader) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let k = self.clone();
        tokio::task::spawn_blocking(move || k.read(f))
            .await
            .map_err(|_| Error::Stopped)?
    }

    async fn append(&self, evs: Vec<NewEvent>) -> Result<Vec<Event>> {
        let (tx, rx) = oneshot::channel();
        self.inner
            .tx
            .send(Cmd::Append(evs, tx))
            .map_err(|_| Error::Stopped)?;
        Ok(rx.await.map_err(|_| Error::Stopped)??)
    }

    /// A lifecycle event after the fact: queued to notification hooks and
    /// sent live under its ACLP method.
    fn emit(&self, sid: &str, ev: Lifecycle) {
        let method = ev.method();
        for (h, tx) in self
            .inner
            .notify
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            if h.delivery(method) == Some(Delivery::Notification)
                && tx.try_send(ev.clone()).is_err()
            {
                self.inner.drops.fetch_add(1, Ordering::Relaxed);
                self.live(
                    sid,
                    kind::HOOK_SKIPPED,
                    json!({ "method": method, "actor": h.actor(), "reason": "queue full" }),
                );
            }
        }
        self.live(sid, method, ev.params());
    }

    /// A guarded boundary: request hooks decide before the kernel continues.
    /// Each non-noop decision is durable; a title is a no-op on a titled
    /// session.
    async fn guard(
        &self,
        sid: &str,
        run_id: Option<&str>,
        mut lc: Lifecycle,
    ) -> Result<hooks::Decision> {
        let method = lc.method();
        let hooks = self.hook_list();
        let (mut d, mut ruled) = hooks::decide(
            &hooks,
            &mut lc,
            self.inner.cfg.hook_deadline,
            |actor, reason| {
                self.live(
                    sid,
                    kind::HOOK_SKIPPED,
                    json!({ "method": method, "actor": actor, "reason": reason }),
                );
            },
        )
        .await;
        if d.title.is_some() && !self.session(sid)?.title.is_empty() {
            d.title = None;
            ruled.retain(|r| !matches!(r.outcome, Outcome::Title(_)));
        }
        if !ruled.is_empty() {
            self.append(
                ruled
                    .iter()
                    .map(|r| ev(sid, kind::HOOK_DECISION, r.json(method, run_id)))
                    .collect(),
            )
            .await?;
        }
        self.emit(sid, lc);
        Ok(d)
    }

    fn error(&self, sid: &str, msg: &str) {
        self.emit(
            sid,
            Lifecycle::ErrorOccurred(ErrorOccurredParams {
                session_id: Some(sid.to_owned()),
                run_id: None,
                agent_id: None,
                error: Failure {
                    message: msg.to_owned(),
                    code: None,
                },
                operation: None,
            }),
        );
    }

    fn live(&self, sid: &str, kind: &'static str, data: Value) {
        let sig = Signal::Live {
            after: self.inner.head.load(Ordering::Acquire),
            session_id: sid.to_owned(),
            kind,
            data,
        };
        if kind == turn::UNRECORDED {
            self.inner.ends.unrecorded(&sig);
        }
        let _ = self.inner.bus.send(sig);
    }

    fn runs(&self) -> MutexGuard<'_, HashMap<String, Run>> {
        self.inner
            .runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn live_tasks(&self) -> MutexGuard<'_, HashMap<String, task::Live>> {
        self.inner
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn asks(&self) -> MutexGuard<'_, HashMap<String, Pending>> {
        self.inner
            .asks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f` on a pooled reader: an idle one at once, a new one while the
    /// pool is under its cap, else the next one returned.
    fn read<T>(&self, f: impl FnOnce(&Reader) -> Result<T>) -> Result<T> {
        self.inner.readers.with(f)
    }

    /// Configured rules plus the allow grants kept for the session, the
    /// sessions it descends from, and its directory. A subagent inherits what
    /// its parent was allowed always, so a delegated call the parent already
    /// approved does not ask again.
    fn rules(&self, sid: &str, dir: &str) -> Result<Rules> {
        let mut rules = self.inner.cfg.rules.clone();
        permission::project(Path::new(dir), &mut rules).map_err(Error::Config)?;
        let s = self.session(sid)?;
        let mut scopes = vec![sid.to_owned()];
        let mut seen = HashSet::from([sid.to_owned()]);
        let mut parent = s.parent_id.clone();
        while let Some(p) = parent {
            if !seen.insert(p.clone()) {
                break;
            }
            scopes.push(p.clone());
            parent = self.session(&p).ok().and_then(|s| s.parent_id);
        }
        scopes.push(project_scope(dir));
        let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
        for (tool, pattern) in self.read(|r| Ok(r.grants(&scopes)?))? {
            rules.push(
                Rule::exact(&tool, &pattern, Action::Allow)
                    .map_err(|e| Error::Config(e.to_string()))?,
            );
        }
        if let Some(run) = self.runs().get(sid) {
            for r in &run.grants {
                rules.push(r.clone());
            }
        }
        Ok(rules)
    }

    fn session(&self, sid: &str) -> Result<Session> {
        self.read(|r| Ok(r.session(sid)?.val))?
            .ok_or_else(|| Error::UnknownSession(sid.to_owned()))
    }

    fn model_choice(&self) -> Result<(i64, Option<String>, Option<String>)> {
        let event = self.read(|r| Ok(r.model_selection()?))?;
        let model = event
            .as_ref()
            .and_then(|e| e.data["model"].as_str())
            .map(str::to_owned)
            .or_else(|| {
                self.inner
                    .cfg
                    .model
                    .as_deref()
                    .map(|m| m.split('#').next().unwrap_or(m).to_owned())
            });
        let effort = event
            .as_ref()
            .and_then(|e| e.data["effort"].as_str())
            .map(str::to_owned)
            .or_else(|| {
                self.inner
                    .cfg
                    .model
                    .as_deref()
                    .and_then(|m| m.split_once('#'))
                    .map(|(_, e)| e.to_owned())
            });
        Ok((event.map_or(0, |e| e.stream_seq), model, effort))
    }

    fn resolve_choice(&self, model: &str, effort: Option<&str>) -> Result<String> {
        let chosen = self.describe_model(model)?;
        let want = effort
            .map(str::parse::<Effort>)
            .transpose()
            .map_err(Error::NoModel)?;
        let levels = chosen.provider.levels(&chosen.id);
        let effective = levels.resolve(want.as_ref().unwrap_or(&chosen.effort));
        Ok(match effective {
            Some(effort) => format!("{}#{effort}", chosen.full),
            None => chosen.full,
        })
    }

    pub fn model_selection(&self) -> Result<(i64, Option<String>)> {
        let (rev, model, effort) = self.model_choice()?;
        let effective = model
            .as_deref()
            .map(|m| self.resolve_choice(m, effort.as_deref()))
            .transpose()?;
        Ok((rev, effective))
    }

    pub async fn select_model(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<(i64, Option<String>)> {
        self.select_model_for(None, model, effort).await
    }

    pub async fn select_model_for(
        &self,
        sid: Option<&str>,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<(i64, Option<String>)> {
        let _guard = self.inner.model_selection.lock().await;
        let (_, remembered_model, remembered_effort) = self.model_choice()?;
        let session = sid.map(|sid| self.session(sid)).transpose()?;
        let old_model = session.as_ref().and_then(|s| s.model.as_deref());
        let (old_base, old_effort) = old_model.map_or((None, None), |old| {
            old.split_once('#')
                .map_or((Some(old), None), |(m, e)| (Some(m), Some(e)))
        });
        let (model, inline) = model.map_or((None, None), |value| {
            value
                .split_once('#')
                .map_or((Some(value), None), |(m, e)| (Some(m), Some(e)))
        });
        let active = model
            .or(old_base)
            .or(remembered_model.as_deref())
            .ok_or_else(|| Error::NoModel("no model selected: run /models first".into()))?;
        let chosen = self.resolve(active).await?;
        let explicit = effort
            .or(inline)
            .map(str::parse::<Effort>)
            .transpose()
            .map_err(Error::NoModel)?;
        if let Some(effort) = &explicit
            && !chosen.provider.levels(&chosen.id).efforts.contains(effort)
        {
            return Err(Error::NoModel(format!("{active} has no effort `{effort}`")));
        }
        let explicit = explicit.map(|effort| effort.to_string());
        let active_effort = explicit.as_deref().or(if old_base.is_some() {
            old_effort
        } else {
            remembered_effort.as_deref()
        });
        let effective = self.resolve_choice(active, active_effort)?;
        let mut events = vec![ev(
            "settings:model",
            plasma_store::kind::MODEL_SELECTED,
            json!({
                "model": model.or(remembered_model.as_deref()).unwrap_or(active),
                "effort": explicit.as_deref().or(remembered_effort.as_deref()),
            }),
        )];
        if let Some(sid) = sid {
            events.push(ev(
                sid,
                kind::SESSION_UPDATED,
                json!({ "model": effective }),
            ));
        }
        let events = self.append(events).await?;
        if let Some(sid) = sid {
            self.emit(
                sid,
                Lifecycle::ModelChanged(ModelChangedParams {
                    session_id: Some(sid.to_owned()),
                    run_id: None,
                    agent_id: None,
                    model: model_ref(&effective),
                    previous_model: old_model.map(model_ref),
                }),
            );
        }
        Ok((events.first().map_or(0, |e| e.stream_seq), Some(effective)))
    }

    fn selected_for(&self, s: &Session) -> Result<Option<String>> {
        let pinned = self.runs().get(&s.id).and_then(|r| r.model.clone());
        Ok(pinned.or_else(|| s.model.clone()))
    }

    async fn model_for(&self, s: &Session) -> Result<Resolved> {
        let model = self.selected_for(s)?.ok_or_else(|| {
            Error::NoModel(
                "no model selected: run /models, or set model in ~/.plasma/config.toml".into(),
            )
        })?;
        self.resolve(&model).await
    }

    async fn resolve(&self, model: &str) -> Result<Resolved> {
        let mut model = self.describe_model(model)?;
        model.key =
            plasma_provider::key(&self.inner.http, &model.provider, &self.inner.cfg.cred_dir)
                .await
                .map_err(Error::Provider)?;
        Ok(model)
    }

    fn describe_model(&self, model: &str) -> Result<Resolved> {
        let (model, effort) = match model.split_once('#') {
            Some((m, e)) => (m, Some(e.parse::<Effort>().map_err(Error::NoModel)?)),
            None => (model, None),
        };
        let (name, id) = model.split_once('/').ok_or_else(|| {
            Error::NoModel(format!(
                "model `{model}` must be written `<provider>/<model>`"
            ))
        })?;
        let provider = self
            .providers()
            .into_iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                Error::NoModel(format!(
                    "unknown provider `{name}`: add `[providers.{name}]` in config.toml or pick another model"
                ))
            })?;
        if let Some(e) = &effort {
            let levels = provider.levels(id);
            let legacy = [Effort::LOW, Effort::MEDIUM, Effort::HIGH, Effort::MAX].contains(e);
            if !levels.efforts.is_empty() && !levels.efforts.contains(e) && !legacy {
                let offered: Vec<&str> = levels.efforts.iter().map(Effort::as_str).collect();
                return Err(Error::NoModel(format!(
                    "{name}/{id} has no effort `{e}`; it offers {}",
                    offered.join(", ")
                )));
            }
        }
        Ok(Resolved {
            full: model.to_owned(),
            id: id.to_owned(),
            provider,
            key: None,
            effort: effort.unwrap_or_else(|| self.inner.cfg.effort.clone()),
        })
    }
}

#[derive(Clone)]
struct Resolved {
    /// `<provider>/<model>`, without the effort.
    full: String,
    id: String,
    provider: plasma_provider::Provider,
    key: Option<Key>,
    effort: Effort,
}

// Old sessions without a stored choice used the shared selection. Pin it
// once at upgrade, without assigning it to model-less sessions created later.
fn pin_legacy_session_models(store: &mut Store, config_model: Option<&str>) -> Result<()> {
    const SKIP: &str = "settings:model:scoped";
    let read = store.reader()?;
    if !read.aggregate(SKIP)?.is_empty() {
        return Ok(());
    }
    let sessions = read.legacy_sessions_without_model()?;
    if sessions.is_empty() {
        return Ok(());
    }
    let selection = read.model_selection()?;
    let config_effort = config_model.and_then(|m| m.split_once('#')).map(|(_, e)| e);
    let model = selection
        .as_ref()
        .and_then(|e| e.data["model"].as_str())
        .or(config_model.map(|m| m.split_once('#').map_or(m, |(base, _)| base)));
    let effort = selection
        .as_ref()
        .and_then(|e| e.data["effort"].as_str())
        .or(config_effort);
    let mut events = vec![ev(SKIP, "model.scope.migrated", json!({}))];
    if let Some(model) = model {
        let model = effort.map_or_else(|| model.to_owned(), |e| format!("{model}#{e}"));
        events.extend(
            sessions
                .into_iter()
                .map(|id| ev(&id, kind::SESSION_UPDATED, json!({"model": model}))),
        );
    }
    store.append(events)?;
    Ok(())
}

fn write_loop(
    mut store: Store,
    rx: &mpsc::Receiver<Cmd>,
    bus: &broadcast::Sender<Signal>,
    head: &AtomicI64,
    ends: &ends::Ends,
) {
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Append(evs, reply) => {
                let res = store.append(evs);
                if let Ok(evs) = &res {
                    if let Some(last) = evs.last() {
                        head.store(last.stream_seq, Ordering::Release);
                    }
                    for e in evs {
                        if e.kind == kind::TURN_FINISHED {
                            ends.finished(&e.aggregate_id, &task::reason(e));
                        }
                        let _ = bus.send(Signal::Durable(e.clone()));
                    }
                }
                let _ = reply.send(res);
            }
            Cmd::Reader(reply) => {
                let _ = reply.send(store.reader());
            }
            Cmd::Stop => return,
        }
    }
}

/// Interrupt running turns, retry the top-level ones that started, and
/// requeue undelivered top-level prompts, including those admitted while idle.
/// An input a restart left `delivered` is in history but never reached the
/// model: its top-level session runs again to send it, whatever its status,
/// and a child nothing resumes rejects it. A session a task resumes is run
/// again by that task, so it is never queued twice.
fn recover(store: &mut Store, resumed: &HashSet<String>) -> Result<Vec<(String, Job)>> {
    let read = store.reader()?;
    let recovery = read.recovery()?;
    let mut queued = Vec::new();
    for s in read.sessions()?.val {
        if store.is_session_active(&s.id) {
            continue;
        }
        let rec = recovery.get(&s.id).copied().unwrap_or_default();
        if s.status != "running"
            && !rec.last_turn_restarted
            && !(s.parent_id.is_none() && rec.has_pending_queue)
        {
            continue;
        }
        let mut carried = carried_inputs(&read, &s, rec);
        let mut started = false;
        let mut skill_failed = false;
        let evs = if s.status == "running" {
            read.aggregate_of(
                &s.id,
                &[
                    kind::SESSION_UPDATED,
                    kind::STEP_STARTED,
                    kind::STEP_FINISHED,
                    kind::STEP_FAILED,
                    kind::PROMPT_QUEUED,
                    kind::TURN_STARTED,
                    "skill.loading",
                    "skill.loaded",
                    "skill.failed",
                    "skill.canceled",
                ],
            )?
        } else {
            Vec::new()
        };
        if s.status == "running" {
            let turn_id = evs
                .iter()
                .rev()
                .find_map(|e| {
                    (e.kind == kind::SESSION_UPDATED)
                        .then(|| e.data.pointer("/claim/turn_id").cloned())
                        .flatten()
                })
                .unwrap_or(Value::Null);
            let mut out = Vec::new();
            let expanding = evs
                .iter()
                .rev()
                .find(|e| e.kind.starts_with("skill.") && e.data["turn_id"] == turn_id)
                .filter(|e| e.kind == "skill.loading");
            if let Some(open) = expanding {
                out.push(ev(
                    &s.id,
                    "skill.failed",
                    json!({
                        "name": open.data.get("name"),
                        "turn_id": turn_id,
                        "reason": "restart",
                    }),
                ));
                skill_failed = true;
                let typed = evs
                    .iter()
                    .find(|e| e.kind == kind::TURN_STARTED && e.data["turn_id"] == turn_id)
                    .and_then(|e| e.data["request_id"].as_str());
                if let Some(at) = typed.and_then(|rid| carried.iter().position(|c| c == rid)) {
                    out.push(input::restarted(&s.id, &carried.remove(at)));
                }
            }
            for m in read.messages(&s.id)?.val {
                for p in m.parts.into_iter().filter(|p| {
                    p.kind == "tool"
                        && matches!(p.data["status"].as_str(), Some("pending" | "running"))
                }) {
                    let mut data = p.data;
                    data["status"] = json!("error");
                    data["output"] = json!("interrupted by restart");
                    out.push(turn::part(&s.id, &m.id, &p.id, "tool", data));
                }
            }
            if let Some(open) = evs
                .iter()
                .rev()
                .take_while(|e| e.kind != kind::STEP_FINISHED && e.kind != kind::STEP_FAILED)
                .find(|e| e.kind == kind::STEP_STARTED)
            {
                out.push(ev(
                    &s.id,
                    kind::STEP_FAILED,
                    json!({
                        "turn_id": open.data.get("turn_id"),
                        "step": open.data.get("step"),
                        "message_id": open.data.get("message_id"),
                        "error": "Step interrupted",
                        "aborted": true,
                        "by": "restart",
                        "retryable": true,
                    }),
                ));
            }
            out.push(ev(
            &s.id,
            kind::TURN_FINISHED,
            json!({ "turn_id": turn_id, "reason": "interrupted", "by": "restart", "retryable": true }),
        ));
            out.push(ev(
                &s.id,
                kind::SESSION_UPDATED,
                json!({ "status": "idle" }),
            ));
            store.append(out)?;
            started = evs.iter().any(|e| {
                e.kind == kind::TURN_STARTED
                    && e.data["turn_id"] == turn_id
                    && e.data.get("kind").is_none()
            });
        } else if rec.last_turn_restarted {
            let evs = read.aggregate_of(
                &s.id,
                &[kind::TURN_STARTED, kind::TURN_FINISHED, "skill.failed"],
            )?;
            if let Some(end) = evs
                .iter()
                .rfind(|e| e.kind == kind::TURN_STARTED || e.kind == kind::TURN_FINISHED)
                .filter(|e| {
                    e.kind == kind::TURN_FINISHED
                        && e.data["by"] == "restart"
                        && e.data["retryable"] == true
                })
            {
                started = evs.iter().any(|e| {
                    e.kind == kind::TURN_STARTED
                        && e.data["turn_id"] == end.data["turn_id"]
                        && e.data.get("kind").is_none()
                }) && !evs
                    .iter()
                    .any(|e| e.kind == "skill.failed" && e.data["turn_id"] == end.data["turn_id"]);
            }
        }
        if s.parent_id.is_none()
            && !resumed.contains(&s.id)
            && ((started && !skill_failed) || !carried.is_empty())
        {
            queued.push((s.id.clone(), Job::default()));
        }
        if s.parent_id.is_some() {
            if !resumed.contains(&s.id) {
                let rejects: Vec<_> = carried
                    .iter()
                    .map(|rid| input::rejected(&s.id, rid))
                    .collect();
                if !rejects.is_empty() {
                    store.append(rejects)?;
                }
            }
            continue;
        }
        if !rec.has_pending_queue {
            continue;
        }
        let queue_evs = read.aggregate_of(
            &s.id,
            &[
                kind::MESSAGE_CREATED,
                kind::PROMPT_QUEUED,
                kind::PROMPT_CANCELLED,
                kind::QUEUE_CLEARED,
            ],
        )?;
        let rid = |e: &Event| {
            e.data
                .get("request_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let done: HashSet<String> = queue_evs
            .iter()
            .filter(|e| e.kind == kind::MESSAGE_CREATED || e.kind == kind::PROMPT_CANCELLED)
            .filter_map(rid)
            .collect();
        let evs: Vec<&Event> = queue_evs
            .iter()
            .filter(|e| {
                matches!(
                    e.kind.as_str(),
                    kind::PROMPT_QUEUED | kind::PROMPT_CANCELLED | kind::QUEUE_CLEARED
                )
            })
            .collect();
        // Older stores cleared the queue on restart; prompts before that stay
        // cleared.
        let since = evs
            .iter()
            .rposition(|e| e.kind == kind::QUEUE_CLEARED)
            .map_or(0, |i| i + 1);
        for e in evs[since..]
            .iter()
            .filter(|e| e.kind == kind::PROMPT_QUEUED)
        {
            let Some(r) = rid(e).filter(|r| !done.contains(r) && !settled(&read, &s.id, r)) else {
                continue;
            };
            let Some(text) = e.data.get("text").and_then(Value::as_str) else {
                continue;
            };
            queued.push((
                s.id.clone(),
                Job {
                    request_id: Some(r),
                    text: Some(text.to_owned()),
                    files: serde_json::from_value(
                        e.data.get("files").cloned().unwrap_or_else(|| json!([])),
                    )
                    .map_err(plasma_store::Error::Json)?,
                    steer: e
                        .data
                        .get("steer")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    agent: e
                        .data
                        .get("agent")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    command: e.data.get("command").and_then(invocation),
                    synthetic: (e.data.get("synthetic") == Some(&json!(true))).then(|| Synthetic {
                        description: e
                            .data
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        metadata: e.data.get("metadata").cloned(),
                    }),
                    ..Job::default()
                },
            ));
        }
    }
    Ok(queued)
}

/// Whether the receipt of a prompt is terminal, such as the rejection of one
/// whose turn failed before it got a message. Replaying it would run a prompt
/// the client already shows as failed. A receipt that cannot be read is not
/// terminal, so one corrupt row cannot stop the server from opening.
fn settled(read: &Reader, sid: &str, rid: &str) -> bool {
    match read.input(sid, rid) {
        Ok(snap) => snap
            .val
            .is_some_and(|r| matches!(r["state"].as_str(), Some("rejected" | "consumed"))),
        Err(e) => {
            log::warn!("could not read the receipt of prompt {rid} of session {sid}: {e}");
            false
        }
    }
}

/// The inputs a restart left `delivered` in `s`: those of a session running
/// now, or of an idle one whose last turn a restart ended. An older `delivered`
/// receipt in an idle session is left alone. An unreadable session has none, so
/// one corrupt row cannot stop the server from opening.
fn carried_inputs(read: &Reader, s: &Session, rec: SessionRecovery) -> Vec<String> {
    if !rec.has_pending_inputs || (s.status != "running" && !rec.last_turn_restarted) {
        return Vec::new();
    }
    let carried = || -> Result<Vec<String>> {
        let ids = read.delivered(&s.id)?;
        if ids.is_empty() || s.status == "running" {
            return Ok(ids);
        }
        let last = read
            .aggregate_of(&s.id, &[kind::TURN_STARTED, kind::TURN_FINISHED])?
            .pop();
        let restarted =
            last.is_some_and(|e| e.kind == kind::TURN_FINISHED && e.data["by"] == "restart");
        Ok(if restarted { ids } else { Vec::new() })
    };
    carried().unwrap_or_else(|e| {
        log::warn!("could not read the inputs of session {}: {e}", s.id);
        Vec::new()
    })
}

/// The `command` of a `prompt.queued` event; a missing `args` is empty.
fn invocation(c: &Value) -> Option<Invocation> {
    Some(Invocation {
        name: c.get("name")?.as_str()?.to_owned(),
        args: c
            .get("args")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

fn hooks(cfg: &Config) -> Result<Vec<Arc<dyn Hook>>> {
    let mut out = cfg.hooks.clone();
    for b in &cfg.aclp {
        out.push(Arc::new(
            hooks::Aclp::new(b.clone()).map_err(Error::Config)?,
        ));
    }
    Ok(out)
}

type Notifier = (Arc<dyn Hook>, queue::Sender<Lifecycle>);

/// Each notification hook drains its own bounded queue on its own task.
fn notifiers(
    hooks: &[Arc<dyn Hook>],
    cfg: &Config,
    drops: &Arc<AtomicU64>,
    bus: &broadcast::Sender<Signal>,
    head: &Arc<AtomicI64>,
) -> Result<Vec<Notifier>> {
    let rt = tokio::runtime::Handle::try_current()
        .map_err(|_| Error::Config("open the kernel inside a tokio runtime".into()))?;
    Ok(hooks
        .iter()
        .filter(|h| {
            EMITTED
                .iter()
                .any(|m| h.delivery(m) == Some(Delivery::Notification))
        })
        .map(|h| {
            let (tx, mut rx) = queue::channel::<Lifecycle>(cfg.hook_queue.max(1));
            let hook = Arc::clone(h);
            let drops = Arc::clone(drops);
            let bus = bus.clone();
            let head = Arc::clone(head);
            let wait = hook.deadline().unwrap_or(cfg.hook_deadline);
            rt.spawn(async move {
                while let Some(ev) = rx.recv().await {
                    let t0 = std::time::Instant::now();
                    let why = match tokio::time::timeout(wait, hook.call(&ev)).await {
                        Ok(Ok(_)) => {
                            hook.observe(Seen::Delivered, t0.elapsed());
                            continue;
                        }
                        Ok(Err(e)) => {
                            hook.observe(Seen::Failed, t0.elapsed());
                            e
                        }
                        Err(_) => {
                            hook.observe(Seen::Timeout, t0.elapsed());
                            format!("missed its {}ms deadline", wait.as_millis())
                        }
                    };
                    drops.fetch_add(1, Ordering::Relaxed);
                    if let Some(sid) = ev.params()["sessionId"].as_str() {
                        let _ = bus.send(Signal::Live {
                            after: head.load(Ordering::Acquire),
                            session_id: sid.to_owned(),
                            kind: kind::HOOK_SKIPPED,
                            data: json!({ "method": ev.method(), "actor": hook.actor(), "reason": why }),
                        });
                    }
                }
            });
            (Arc::clone(h), tx)
        })
        .collect())
}

fn project_scope(dir: &str) -> String {
    format!("project:{dir}")
}

fn model_ref(full: &str) -> ModelRef {
    let (provider, name) = full
        .split_once('/')
        .map_or((None, full), |(p, n)| (Some(p.to_owned()), n));
    ModelRef {
        name: name.to_owned(),
        provider,
    }
}

fn ev(sid: &str, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id("ev"),
        aggregate_id: sid.to_owned(),
        kind: kind.to_owned(),
        version: 1,
        data,
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A random version 4 UUID. Sessions created before this carry `ses_` ids; both stay opaque strings.
pub fn session_id() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Error::Config(format!("no system randomness: {e}")))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02x}")).collect::<String>();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        h(0..4),
        h(4..6),
        h(6..8),
        h(8..10),
        h(10..16)
    ))
}

/// Unique within a process and ordered by creation; a store has one process.
fn id(prefix: &str) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!(
        "{prefix}_{ms:011x}{:06x}",
        N.fetch_add(1, Ordering::Relaxed) & 0xff_ffff
    )
}
