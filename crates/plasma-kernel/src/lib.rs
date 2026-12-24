mod activity;
pub mod agent;
mod bgshell;
pub mod board;
mod compact;
pub mod config_edit;
mod docker_child;
mod ends;
mod goal;
mod history;
mod host_metrics;
mod image;
mod input;
pub mod local;
pub mod mcpcfg;
mod notify;
pub mod prompt;
mod questions;
pub mod resources;
mod runtime_stats;
mod sandbox;
pub mod skill;
pub mod skills;
mod step;
mod task;
pub mod todo;
mod turn;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use compact::Buffer;
use plasma_provider::{Effort, Key};
use plasma_store::{Event, NewEvent, Reader, SessionRecovery, Store};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use activity::ACTIVITY;
pub use plasma_mcp::Status as McpStatus;
pub use sandbox::InteractiveSandboxMcpPolicy;

pub fn open_url(url: &str) {
    let browser = std::env::var("BROWSER")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    let spawn = |tool: &str, extra_arg: Option<&str>| -> Option<std::process::Child> {
        let mut cmd = std::process::Command::new(tool);
        if let Some(arg) = extra_arg {
            cmd.arg(arg);
        }
        cmd.arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()
    };
    let child = if let Some(b) = browser {
        #[cfg(unix)]
        let candidates: Vec<&str> = if std::path::Path::new(&b).exists() {
            vec![b.as_str()]
        } else {
            b.split(':')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
        };
        #[cfg(not(unix))]
        let candidates: Vec<&str> = vec![b.as_str()];
        candidates.into_iter().find_map(|c| spawn(c, None))
    } else if cfg!(target_os = "macos") {
        spawn("open", None)
    } else if cfg!(target_os = "android") {
        spawn("termux-open-url", None)
    } else if cfg!(windows) {
        spawn("rundll32", Some("url.dll,FileProtocolHandler"))
    } else {
        let is_wsl = std::env::var_os("WSL_DISTRO_NAME").is_some()
            || std::env::var_os("WSL_INTEROP").is_some();
        if is_wsl {
            spawn("wslview", None)
                .or_else(|| spawn("explorer.exe", None))
                .or_else(|| spawn("xdg-open", None))
        } else {
            spawn("xdg-open", None)
        }
    };
    #[cfg(unix)]
    if let Some(mut child) = child {
        let _ = std::thread::Builder::new()
            .name("open-url-reap".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
    #[cfg(not(unix))]
    let _ = child;
}

fn raise_file_limit() {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let lim = getrlimit(Resource::Nofile);
        let cap = if cfg!(target_os = "macos") {
            10_240
        } else {
            65_536
        };
        let want = lim.maximum.map_or(cap, |hard| hard.min(cap));
        if lim.current.is_some_and(|soft| soft < want) {
            let _ = setrlimit(
                Resource::Nofile,
                Rlimit {
                    current: Some(want),
                    maximum: lim.maximum,
                },
            );
        }
    }
}
pub use plasma_store::{Message, Part, Session, Snapshot, Tail};
pub use plasma_tools::{Provider, Reply, Search, Web};
pub use questions::{Asked, Question, Status as QuestionStatus, validate as validate_answer};
pub use resources::{
    CommandBudget, CpuBudget, EnvBudget, Environment, Governor, MachineCapacity, MemBudget,
    Priority, ResourceConfig,
};
pub use task::{AgentResult, AgentSpec, Task, git_stdout};

pub mod kind {
    pub use plasma_store::kind::{
        MESSAGE_CREATED, MESSAGE_PART_UPDATED, SESSION_COMPACTED, SESSION_CREATED, SESSION_DELETED,
        SESSION_UPDATED,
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
    pub const REQUEST_DEFERRED: &str = "request.deferred";
    pub const REQUEST_RESOLVED: &str = "request.resolved";
    pub const PART_DELTA: &str = "part.delta";
    pub const MCP_FAILED: &str = "mcp.failed";
    pub const TASK_UPDATED: &str = "task.updated";
    pub const TASK_NOTIFIED: &str = "task.notified";
    pub const BOARD_POSTED: &str = "board.posted";
    pub const TODO_UPDATED: &str = "todo.updated";
    pub const RESOURCES_UPDATED: &str = "resources.updated";
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Store(plasma_store::Error),
    Provider(plasma_provider::Error),
    NoModel(String),
    UnknownSession(String),
    QueueFull(String),
    Busy(String),
    Config(String),
    Invalid(String),
    Agent(String),
    Unavailable(String),
    UnknownCommand(String),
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

#[derive(Debug, Clone)]
pub struct Config {
    pub providers: Vec<plasma_provider::Provider>,
    pub cred_dir: PathBuf,
    pub model: Option<String>,
    pub system: Option<String>,
    pub effort: Effort,
    pub queue: usize,
    pub idle: Duration,
    pub bus: usize,
    pub mcp: Vec<plasma_mcp::ServerCfg>,
    pub mcp_lazy: bool,
    pub mcp_off: Vec<(String, String)>,
    pub web: Arc<plasma_tools::Web>,
    pub discover: bool,
    pub discovery_dir: Option<PathBuf>,
    pub buffer: Buffer,
    pub skills: skills::Settings,
    pub skill_load: skills::Load,
    pub max_agents: Option<usize>,
    pub fast_model: Option<String>,
    pub strong_model: Option<String>,
    pub image_model: Option<String>,
    pub docker_child_image: Option<String>,
    pub(crate) docker_child: bool,
    pub shell_grace: Duration,
    pub mcp_first_wait: Duration,
    pub mcp_wait: Duration,
    pub notify_window: Duration,
    pub notify_gap: Duration,
    pub activity: bool,
    pub recover: bool,
    pub resources: ResourceConfig,
}

impl Config {
    pub fn new(providers: Vec<plasma_provider::Provider>, cred_dir: PathBuf) -> Self {
        Self {
            providers,
            cred_dir,
            model: None,
            system: None,
            effort: Effort::HIGH,
            queue: 32,
            idle: Duration::from_secs(120),
            bus: 1024,
            mcp: Vec::new(),
            mcp_lazy: true,
            mcp_off: Vec::new(),
            web: Arc::default(),
            discover: false,
            discovery_dir: None,
            buffer: Buffer::default(),
            skills: skills::Settings::default(),
            skill_load: skills::discover,
            max_agents: None,
            fast_model: None,
            strong_model: None,
            image_model: None,
            docker_child_image: None,
            docker_child: false,
            shell_grace: Duration::from_secs(30),
            mcp_first_wait: Duration::from_secs(10),
            mcp_wait: Duration::from_secs(2),
            notify_window: notify::DEFAULT_WINDOW,
            notify_gap: notify::DEFAULT_GAP,
            activity: false,
            recover: true,
            resources: ResourceConfig::default(),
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
    sandbox: Option<sandbox::Sandbox>,
    cfg: Config,
    providers: std::sync::RwLock<Vec<plasma_provider::Provider>>,
    dir: PathBuf,
    http: reqwest::Client,
    tx: mpsc::Sender<Cmd>,
    reader: Reader,
    store_warnings: Vec<String>,
    model_selection: tokio::sync::Mutex<()>,
    bus: broadcast::Sender<Signal>,
    head: Arc<AtomicI64>,
    ends: Arc<ends::Ends>,
    runs: Mutex<HashMap<String, Run>>,
    asks: Mutex<HashMap<String, Pending>>,
    epoch: String,
    writer: Mutex<Option<thread::JoinHandle<()>>>,
    mcp: plasma_mcp::Servers,
    mcp_off: std::sync::RwLock<Vec<(String, String)>>,
    mcp_seen: Mutex<HashMap<String, plasma_mcp::Catalog>>,
    stopping: AtomicBool,
    tasks: Mutex<HashMap<String, task::Live>>,
    task_locks: Mutex<HashMap<String, plasma_store::SessionLock>>,
    slots: Arc<Semaphore>,
    docker_jobs: tokio_util::task::TaskTracker,
    discover_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    snap: tokio::sync::Mutex<()>,
    question_lock: tokio::sync::Mutex<()>,
    todo_lock: tokio::sync::Mutex<()>,
    board_lock: tokio::sync::Mutex<()>,
    notes: Mutex<HashMap<String, notify::Notes>>,
    skill_cfg: std::sync::RwLock<skills::Settings>,
    buffer: std::sync::RwLock<Buffer>,
    skill_index: Mutex<HashMap<PathBuf, Arc<skills::Index>>>,
    governor: Governor,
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
    goal_lock: Arc<tokio::sync::Mutex<()>>,
    goal_generation: u64,
    interrupted_by_user: bool,
    queue: VecDeque<Job>,
    cancel: Option<CancellationToken>,
    task: Option<JoinHandle<()>>,
    deleting: bool,
    model: Option<String>,
    activity_busy: bool,
    activity_at: Option<Instant>,
    activity_gen: u64,
    wake: Option<Arc<tokio::sync::Notify>>,
    compact_requested: bool,
    active_request_id: Option<String>,
}

impl Run {
    fn interrupt(&mut self, by_user: bool) -> bool {
        let Some(token) = self.cancel.take() else {
            return false;
        };
        self.interrupted_by_user = by_user && !token.is_cancelled();
        token.cancel();
        true
    }

    fn idle(&self) -> bool {
        self.queue.is_empty() && self.task.is_none() && !self.deleting && self.wake.is_none()
    }
}

struct Pending {
    result: Option<NewEvent>,
    cancel: CancellationToken,
    sid: String,
    call_id: String,
    tx: oneshot::Sender<(Reply, bool)>,
}

#[derive(Default)]
struct Job {
    user_chat: bool,
    question_resolution: Option<NewEvent>,
    request_id: Option<String>,
    text: Option<String>,
    files: Vec<Attachment>,
    images: Vec<Image>,
    acp_prompt: Option<Value>,
    shell: Option<(String, bool)>,
    steer: bool,
    steer_only: bool,
    compact: Option<String>,
    synthetic: Option<Synthetic>,
    agent: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attachment {
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Image {
    pub media_type: String,
    pub data: String,
}

impl Kernel {
    pub fn compaction_buffer(&self) -> Buffer {
        *self
            .inner
            .buffer
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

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

    pub(crate) fn configured_models(&self) -> Vec<String> {
        self.providers()
            .into_iter()
            .flat_map(|p| {
                p.model_ids()
                    .into_iter()
                    .map(move |id| format!("{}/{id}", p.name))
            })
            .collect()
    }

    pub(crate) fn request_compact(&self, sid: &str) {
        if let Some(run) = self.runs().get_mut(sid) {
            run.compact_requested = true;
        }
    }

    pub(crate) fn take_compact_request(&self, sid: &str) -> bool {
        self.runs()
            .get_mut(sid)
            .is_some_and(|run| std::mem::take(&mut run.compact_requested))
    }

    pub fn discovery_dir(&self) -> PathBuf {
        self.inner
            .cfg
            .discovery_dir
            .clone()
            .unwrap_or_else(|| self.inner.dir.join(DISCOVERY))
    }

    pub fn store_warnings(&self) -> &[String] {
        &self.inner.store_warnings
    }

    pub fn cred_dir(&self) -> &Path {
        &self.inner.cfg.cred_dir
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.inner.http
    }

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

    fn spawn_discover(&self, provider: plasma_provider::Provider) {
        if self.inner.cfg.discover
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let (http, cred, dir) = (
                self.inner.http.clone(),
                self.inner.cfg.cred_dir.clone(),
                self.discovery_dir(),
            );
            let handle = rt.spawn(async move {
                let Ok(key) = plasma_provider::key(&http, &provider, &cred).await else {
                    return;
                };
                let _ = tokio::time::timeout(
                    Duration::from_secs(10),
                    plasma_provider::discover(&http, &provider, key.as_ref(), Some(&dir)),
                )
                .await;
            });
            let mut tasks = self
                .inner
                .discover_tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            tasks.retain(|task| !task.is_finished());
            tasks.push(handle);
        }
    }

    pub fn open(dir: &Path, cfg: Config) -> Result<Self> {
        sandbox::require_host_store(dir).map_err(|e| Error::Invalid(e.to_string()))?;
        Self::open_inner(dir, cfg, None)
    }

    fn open_inner(dir: &Path, cfg: Config, sandbox: Option<sandbox::Sandbox>) -> Result<Self> {
        raise_file_limit();
        let mut store = Store::open(dir)?;
        if let Some(sb) = &sandbox {
            for session in store.reader()?.sessions()?.val {
                if Path::new(&session.directory) != sb.staging || session.agent.is_some() {
                    return Err(Error::Invalid("foreign session in sandbox store".into()));
                }
            }
        } else {
            if cfg.recover
                && let Err(error) = docker_child::recover(dir)
            {
                log::warn!("Docker worker cleanup deferred: {error}");
            }
            pin_legacy_session_models(&mut store, cfg.model.as_deref())?;
        }
        let (resume, queued) = if sandbox.is_some() {
            task::recover_with(&mut store, false)?;
            (Vec::new(), recover(&mut store, &HashSet::new(), false)?)
        } else if cfg.recover {
            let resume = task::recover(&mut store)?;
            let resumed: HashSet<String> = resume.iter().map(|t| t.session_id.clone()).collect();
            let mut queued = recover(&mut store, &resumed, true)?;
            queued.extend(notify::recover(&mut store)?);
            (resume, queued)
        } else {
            (Vec::new(), Vec::new())
        };
        let read = store.reader()?;
        let head = Arc::new(AtomicI64::new(read.head()?));
        let store_warnings = store.take_warnings();
        let (bus, _) = broadcast::channel(cfg.bus.max(1));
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
        let discovery = cfg
            .discovery_dir
            .clone()
            .unwrap_or_else(|| dir.join(DISCOVERY));
        let stale: Vec<plasma_provider::Provider> = cfg
            .providers
            .iter()
            .filter(|c| !plasma_provider::saved(&discovery, c))
            .cloned()
            .collect();
        let cwd = sandbox.as_ref().map_or_else(
            || std::env::current_dir().unwrap_or_else(|_| dir.to_owned()),
            |sb| sb.staging.clone(),
        );
        let creds = Some(cfg.cred_dir.clone());
        let mcp = if cfg.mcp_lazy {
            plasma_mcp::Servers::start_lazy(cfg.mcp.clone(), &http, cwd, creds)
        } else {
            plasma_mcp::Servers::start_with(cfg.mcp.clone(), &http, cwd, creds)
        };
        let env_cap = sandbox
            .as_ref()
            .and_then(|sb| sb.daemon_cap)
            .map(|d| MachineCapacity {
                total_mem_bytes: d.total_mem_bytes,
                total_cpus: d.total_cpus,
            });
        let governor = Governor::new_with_env_cap(
            if sandbox.is_some() {
                Environment::Sandbox
            } else {
                Environment::Host
            },
            cfg.resources,
            env_cap,
            sandbox.as_ref().map(|sb| sb.runner.clone()),
        );
        {
            let bus = bus.clone();
            let head = Arc::clone(&head);
            governor.set_sink(Arc::new(move |status| {
                if let Ok(data) = serde_json::to_value(status) {
                    let _ = bus.send(Signal::Live {
                        after: head.load(Ordering::Acquire),
                        session_id: String::new(),
                        kind: kind::RESOURCES_UPDATED,
                        data,
                    });
                }
            }));
        }
        let k = Self {
            inner: Arc::new(Inner {
                sandbox,
                http,
                mcp,
                mcp_off: std::sync::RwLock::new(cfg.mcp_off.clone()),
                mcp_seen: Mutex::default(),
                providers: std::sync::RwLock::new(cfg.providers.clone()),
                skill_cfg: std::sync::RwLock::new(cfg.skills),
                buffer: std::sync::RwLock::new(cfg.buffer),
                skill_index: Mutex::default(),
                governor,
                docker_jobs: tokio_util::task::TaskTracker::new(),
                discover_tasks: Mutex::default(),
                slots: Arc::new(Semaphore::new(
                    cfg.max_agents.map_or(Semaphore::MAX_PERMITS, |n| {
                        n.clamp(1, Semaphore::MAX_PERMITS)
                    }),
                )),
                cfg,
                dir: dir.to_owned(),
                tx,
                reader: read,
                store_warnings,
                model_selection: tokio::sync::Mutex::new(()),
                bus,
                head,
                ends,
                runs: Mutex::new(HashMap::new()),
                asks: Mutex::new(HashMap::new()),
                epoch: id("epoch"),
                writer: Mutex::new(Some(writer)),
                stopping: AtomicBool::new(false),
                tasks: Mutex::new(HashMap::new()),
                task_locks: Mutex::new(HashMap::new()),
                snap: tokio::sync::Mutex::new(()),
                question_lock: tokio::sync::Mutex::new(()),
                todo_lock: tokio::sync::Mutex::new(()),
                board_lock: tokio::sync::Mutex::new(()),
                notes: Mutex::new(HashMap::new()),
            }),
        };
        if (!queued.is_empty() || !resume.is_empty())
            && tokio::runtime::Handle::try_current().is_err()
        {
            return Err(Error::Invalid(
                "Kernel::open with pending recovery work requires an active Tokio runtime".into(),
            ));
        }
        for (sid, job) in queued {
            k.admit(&sid, job)?;
        }
        for t in resume {
            k.resume_task(t);
        }
        for provider in stale {
            k.spawn_discover(provider);
        }
        Ok(k)
    }

    pub fn mcp_ensure_started(&self) {
        self.inner.mcp.ensure_started();
    }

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

    pub fn mcp_connect(&self, name: &str) -> Result<()> {
        self.require_host("MCP")?;
        if self.inner.mcp.connect(name) {
            return Ok(());
        }
        Err(self.mcp_unavailable(name))
    }

    pub async fn mcp_disconnect(&self, name: &str) -> Result<()> {
        self.require_host("MCP")?;
        if self.inner.mcp.disconnect(name).await {
            return Ok(());
        }
        Err(self.mcp_unavailable(name))
    }

    pub async fn mcp_login(&self, name: &str) -> Result<String> {
        self.require_host("MCP")?;
        if !self.inner.mcp.status().iter().any(|s| s.name == name) {
            return Err(self.mcp_unavailable(name));
        }
        self.inner
            .mcp
            .login(name)
            .await
            .map_err(|e| Error::Invalid(format!("mcp {name}: {e}")))
    }

    pub async fn mcp_logout(&self, name: &str) -> Result<()> {
        self.require_host("MCP")?;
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

    pub async fn mcp_apply(&self, r: mcpcfg::Resolved) {
        if self.inner.sandbox.is_some() {
            return;
        }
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

    #[doc(hidden)]
    pub fn bus_receivers(&self) -> usize {
        self.inner.bus.receiver_count()
    }

    pub async fn reader(&self) -> Result<Reader> {
        let (tx, rx) = oneshot::channel();
        self.inner
            .tx
            .send(Cmd::Reader(tx))
            .map_err(|_| Error::Stopped)?;
        Ok(rx.await.map_err(|_| Error::Stopped)??)
    }

    pub async fn create(&self, s: NewSession) -> Result<String> {
        if let Some(staging) = self.sandbox_directory() {
            if let Some(parent) = &s.parent_id {
                self.session(parent)?;
            }
            if s.agent.is_some() {
                return Err(Error::Unavailable(
                    "custom agent profiles unavailable in Docker sandbox".into(),
                ));
            }
            if Path::new(&s.directory) != staging {
                return Err(Error::Invalid(
                    "sandbox session requires its private staging directory".into(),
                ));
            }
        }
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
        Ok(sid)
    }

    pub async fn delete(&self, sid: &str) -> Result<()> {
        self.session(sid)?;
        #[cfg(test)]
        let _ = bgshell::BEFORE_DELETE_RUN.try_with(|f| f());
        let task = {
            let mut runs = self.runs();
            let run = runs.entry(sid.to_owned()).or_default();
            if run.deleting {
                return Err(Error::Invalid(
                    "session deletion already in progress".into(),
                ));
            }
            run.deleting = true;
            if let Some(c) = run.cancel.take() {
                c.cancel();
            }
            run.task.take()
        };
        self.cancel_children(sid);
        if let Some(t) = task {
            let _ = t.await;
        }
        let deleted = self
            .append(vec![ev(sid, kind::SESSION_DELETED, json!({}))])
            .await;
        let mut runs = self.runs();
        if let Err(e) = deleted {
            if let Some(run) = runs.get_mut(sid) {
                run.deleting = false;
                if !run.queue.is_empty() {
                    run.task = Some(tokio::spawn(turn::drive(self.clone(), sid.to_owned())));
                }
            }
            return Err(e);
        }
        runs.remove(sid);
        drop(runs);
        self.forget(sid, Forget::Deleted);
        Ok(())
    }

    fn release(&self, sid: &str) {
        if self.session(sid).is_ok_and(|s| s.parent_id.is_none()) {
            return;
        }
        {
            let mut runs = self.runs();
            if let Some(run) = runs.get_mut(sid)
                && !run.idle()
            {
                return;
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
        let mut notes = self.notes();
        if why == Forget::Deleted || notes.get(sid).is_some_and(notify::Notes::idle) {
            notes.remove(sid);
        }
    }

    pub async fn prompt(&self, sid: &str, request_id: &str, text: &str) -> Result<Admission> {
        self.prompt_files(sid, request_id, text, Vec::new(), true)
            .await
    }

    pub async fn prompt_files(
        &self,
        sid: &str,
        request_id: &str,
        text: &str,
        files: Vec<Attachment>,
        steer: bool,
    ) -> Result<Admission> {
        self.prompt_files_with_blocks(sid, request_id, text, files, Vec::new(), steer, None)
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "ACP admission passes each prompt component separately"
    )]
    pub async fn prompt_files_with_blocks(
        &self,
        sid: &str,
        request_id: &str,
        text: &str,
        files: Vec<Attachment>,
        images: Vec<Image>,
        steer: bool,
        acp_prompt: Option<Value>,
    ) -> Result<Admission> {
        let job = Job {
            user_chat: true,
            acp_prompt,
            files,
            images,
            steer,
            ..Job::default()
        };
        self.enqueue(sid, request_id, text, job, true).await
    }

    pub async fn command(
        &self,
        sid: &str,
        request_id: &str,
        name: &str,
        args: &str,
    ) -> Result<Admission> {
        self.command_with_blocks(sid, request_id, name, args, Vec::new(), Vec::new(), None)
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "ACP admission passes each prompt component separately"
    )]
    pub async fn command_with_blocks(
        &self,
        sid: &str,
        request_id: &str,
        name: &str,
        args: &str,
        files: Vec<Attachment>,
        images: Vec<Image>,
        acp_prompt: Option<Value>,
    ) -> Result<Admission> {
        let s = self.session(sid)?;
        self.require_host("workspace commands")?;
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
            files,
            images,
            acp_prompt,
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

    pub fn set_skill_settings(&self, s: skills::Settings) {
        if self.inner.sandbox.is_some() {
            return;
        }
        *self
            .inner
            .skill_cfg
            .write()
            .unwrap_or_else(PoisonError::into_inner) = s;
    }

    pub fn resource_config(&self) -> ResourceConfig {
        self.inner.governor.config()
    }

    pub fn set_resource_config(&self, cfg: ResourceConfig) -> plasma_protocol::ResourceStatus {
        self.inner.governor.update_config(cfg)
    }

    pub fn resource_status(&self) -> plasma_protocol::ResourceStatus {
        self.inner.governor.status()
    }

    pub fn resource_settings(&self, persisted: bool) -> plasma_protocol::ResourceSettings {
        self.inner.governor.settings(persisted)
    }

    pub(crate) fn governor(&self) -> &Governor {
        &self.inner.governor
    }

    pub(crate) fn shell_priority(&self, sid: &str, background: bool) -> Priority {
        if background {
            return Priority::Background;
        }
        if self.session(sid).ok().and_then(|s| s.parent_id).is_some() {
            Priority::Background
        } else {
            Priority::Foreground
        }
    }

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

    pub(crate) async fn warm_index(&self, dir: &Path) {
        if self.inner.sandbox.is_some() {
            return;
        }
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

    pub fn agent_defs(&self, dir: &Path) -> Vec<agent::Def> {
        if self.inner.sandbox.is_some() {
            return Vec::new();
        }
        let mut defs = agent::defs(dir);
        for d in &self.index(dir).agents {
            defs.retain(|x| x.name != d.name);
            defs.push(d.clone());
        }
        defs
    }

    pub(crate) fn apply_for_turn(&self, sid: &str, skill: &skill::Skill) {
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
        if let Some(run) = self.runs().get_mut(sid)
            && model.is_some()
        {
            run.model = model;
        }
    }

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

    async fn enqueue(
        &self,
        sid: &str,
        request_id: &str,
        text: &str,
        mut job: Job,
        bounded: bool,
    ) -> Result<Admission> {
        let s = self.session(sid)?;
        if !job.files.is_empty() || !job.images.is_empty() || job.acp_prompt.is_some() {
            self.require_host("file attachments and ACP blocks")?;
        }
        let event_id = format!("prompt:{sid}:{request_id}");
        if self.read(|r| Ok(r.has_in(sid, &event_id)?))? {
            return Ok(Admission::Duplicate);
        }
        if job.user_chat
            && let Some((id, _)) = self.asks().iter().find(|(_, p)| p.sid == sid)
        {
            return Err(Error::Invalid(format!(
                "Question {id} is waiting; answer the form directly. Your chat message was not queued."
            )));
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
        if self.inner.sandbox.is_none()
            && job.synthetic.is_none()
            && job.command.is_none()
            && s.parent_id.is_none()
        {
            self.warm_index(Path::new(&s.directory)).await;
            job.agent = agent::mentioned(&self.agent_defs(Path::new(&s.directory)), text)
                .map(|d| d.name.clone());
            job.steer &= job.agent.is_none();
        }
        let mut data = json!({
            "request_id": request_id, "text": text,
            "files": job.files, "steer": job.steer, "agent": job.agent, "intent": intent,
        });
        if !job.images.is_empty() {
            data["images"] = json!(job.images);
        }
        if let Some(blocks) = &job.acp_prompt {
            data["acp_prompt"] = blocks.clone();
        }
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
        let mut events = vec![queued];
        events.extend(job.question_resolution.take());
        match self.append(events).await {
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

    async fn inject_running(
        &self,
        sid: &str,
        request_id: &str,
        text: &str,
        mut job: Job,
    ) -> Result<bool> {
        let active = |runs: &HashMap<String, Run>| {
            runs.get(sid).is_some_and(|r| {
                r.task.is_some()
                    && !r.deleting
                    && r.cancel.as_ref().is_some_and(|c| !c.is_cancelled())
            })
        };
        if self.inner.stopping.load(Ordering::Acquire) || !active(&self.runs()) {
            return Ok(false);
        }
        let s = self.session(sid)?;
        self.model_for(&s).await?;
        let event_id = format!("prompt:{sid}:{request_id}");
        let mut data = json!({
            "request_id": request_id, "text": text,
            "files": job.files, "steer": job.steer, "agent": job.agent, "intent": "steer",
        });
        if !job.images.is_empty() {
            data["images"] = json!(job.images);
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
        match self.append(vec![queued]).await {
            Err(Error::Store(plasma_store::Error::Duplicate(_))) => return Ok(true),
            r => r?,
        };
        job.request_id = Some(request_id.to_owned());
        job.text = Some(text.to_owned());
        job.steer = true;
        job.steer_only = true;
        let admission = {
            let mut runs = self.runs();
            if self.inner.stopping.load(Ordering::Acquire) || !active(&runs) {
                None
            } else if let Some(run) = runs.get_mut(sid) {
                run.queue.push_back(job);
                Some(Admission::Queued(run.queue.len()))
            } else {
                None
            }
        };
        let Some(admission) = admission else {
            let _ = self
                .append(vec![ev(
                    sid,
                    kind::PROMPT_CANCELLED,
                    json!({ "request_id": request_id }),
                )])
                .await;
            return Ok(false);
        };
        self.input_admitted(sid, request_id, admission, true)
            .await?;
        Ok(true)
    }

    pub async fn shell(&self, sid: &str, command: &str) -> Result<()> {
        self.user_shell(sid, command, false).await
    }

    pub async fn user_shell(&self, sid: &str, command: &str, background: bool) -> Result<()> {
        if background {
            self.require_host("background shell")?;
        }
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

    pub async fn compact_with_id(
        &self,
        sid: &str,
        request_id: &str,
        acp_prompt: Option<Value>,
    ) -> Result<Admission> {
        self.session(sid)?;
        if acp_prompt.is_some() {
            self.require_host("file attachments and ACP blocks")?;
        }
        let event_id = format!("compact:{sid}:{request_id}");
        if self.read(|r| Ok(r.has_in(sid, &event_id)?))? {
            return Ok(Admission::Duplicate);
        }
        let cid = id("msg");
        let mut runs = self.runs();
        let run = runs.entry(sid.to_owned()).or_default();
        if self.inner.stopping.load(Ordering::Acquire) {
            return Err(Error::Stopped);
        }
        if run.deleting {
            return Err(Error::UnknownSession(sid.to_owned()));
        }
        if run.active_request_id.as_deref() == Some(request_id)
            || run
                .queue
                .iter()
                .any(|j| j.request_id.as_deref() == Some(request_id))
        {
            return Ok(Admission::Duplicate);
        }
        if run.queue.len() >= self.inner.cfg.queue {
            return Err(Error::QueueFull(sid.to_owned()));
        }
        run.queue.push_back(Job {
            request_id: Some(request_id.to_owned()),
            acp_prompt,
            compact: Some(cid),
            ..Job::default()
        });
        if run.task.is_some() {
            return Ok(Admission::Queued(run.queue.len()));
        }
        run.task = Some(tokio::spawn(turn::drive(self.clone(), sid.to_owned())));
        Ok(Admission::Started)
    }

    pub async fn cancel_all(&self, sid: &str) -> Result<bool> {
        self.cancel_all_with_state(sid, true)
            .await
            .map(|(cancelled, _)| cancelled)
    }

    pub async fn cancel_all_for_close(&self, sid: &str) -> Result<bool> {
        self.cancel_all_with_state(sid, false)
            .await
            .map(|(_, cancelled_active)| cancelled_active)
    }

    async fn cancel_all_with_state(&self, sid: &str, by_user: bool) -> Result<(bool, bool)> {
        self.session(sid)?;
        let (cancelled_active, had_queued, dropped_ids) = {
            let mut runs = self.runs();
            if let Some(r) = runs.get_mut(sid) {
                let had_queued = !r.queue.is_empty();
                let dropped: Vec<String> = r.queue.drain(..).filter_map(|j| j.request_id).collect();
                let active = r.interrupt(by_user);
                (active, had_queued, dropped)
            } else {
                (false, false, Vec::new())
            }
        };
        let cancelled_task = self.cancel_session_task(sid);
        self.cancel_children(sid);
        if !dropped_ids.is_empty() {
            let evs = dropped_ids
                .iter()
                .map(|rid| ev(sid, kind::PROMPT_CANCELLED, json!({ "request_id": rid })))
                .collect();
            self.append(evs).await?;
        }
        Ok((
            cancelled_active || had_queued || cancelled_task,
            cancelled_active,
        ))
    }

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

    pub async fn move_to(&self, sid: &str, directory: &str) -> Result<String> {
        self.require_host("moving sessions")?;
        let s = self.session(sid)?;
        if self.running(sid) {
            return Err(Error::Busy(sid.to_owned()));
        }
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
        Ok(to)
    }

    pub async fn retry(&self, sid: &str) -> Result<Admission> {
        let s = self.session(sid)?;
        self.model_for(&s).await?;
        if self.runs().get(sid).is_some_and(|r| r.task.is_some()) {
            return Err(Error::Busy(sid.to_owned()));
        }
        self.admit(sid, Job::default())
    }

    pub fn retry_now(&self, sid: &str) -> bool {
        let Some(w) = self.runs().get_mut(sid).and_then(|r| r.wake.take()) else {
            return false;
        };
        w.notify_one();
        true
    }

    pub fn running(&self, sid: &str) -> bool {
        self.runs().get(sid).is_some_and(|r| r.task.is_some())
    }

    fn finish_interrupt(&self, sid: &str) -> bool {
        self.runs().get_mut(sid).is_some_and(|r| {
            r.cancel = None;
            std::mem::take(&mut r.interrupted_by_user)
        })
    }

    pub fn interrupt(&self, sid: &str) -> bool {
        self.runs().get_mut(sid).is_some_and(|r| r.interrupt(true))
    }

    pub fn reply(&self, request_id: &str, reply: Reply) -> bool {
        self.send_question_reply(request_id, reply, false)
    }

    fn send_question_reply(&self, request_id: &str, reply: Reply, recorded: bool) -> bool {
        self.asks()
            .remove(request_id)
            .is_some_and(|p| p.tx.send((reply, recorded)).is_ok())
    }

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

    pub async fn shutdown(&self) {
        self.inner.stopping.store(true, Ordering::Release);
        for task in self
            .inner
            .discover_tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            task.abort();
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
        self.abort_tasks().await;
        self.inner.docker_jobs.close();
        self.inner.docker_jobs.wait().await;
        self.clear_task_locks();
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
        run.queue.push_back(job);
        if run.task.is_some() {
            return Ok(Admission::Queued(run.queue.len()));
        }
        run.task = Some(tokio::spawn(turn::drive(self.clone(), sid.to_owned())));
        Ok(Admission::Started)
    }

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

    fn error(&self, sid: &str, msg: &str) {
        log::warn!("session {sid}: {msg}");
        self.live(
            sid,
            "error.occurred",
            json!({ "session_id": sid, "error": msg }),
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

    pub(crate) fn sync_task_lock(&self, sid: &str) {
        if sid.is_empty() {
            return;
        }
        let mut locks = self
            .inner
            .task_locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let has_live = self
            .live_tasks()
            .values()
            .any(|l| l.task.parent_id == sid || l.task.session_id == sid);
        let has_notes = !has_live && self.notes().get(sid).is_some_and(|e| !e.idle());
        if has_live || has_notes {
            if !locks.contains_key(sid)
                && let Ok(Some(guard)) = plasma_store::Store::claim_tasks_at(&self.inner.dir, sid)
            {
                locks.insert(sid.to_owned(), guard);
            }
        } else {
            locks.remove(sid);
        }
    }

    pub(crate) fn clear_task_locks(&self) {
        self.inner
            .task_locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn asks(&self) -> MutexGuard<'_, HashMap<String, Pending>> {
        self.inner
            .asks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn read<T>(&self, f: impl FnOnce(&Reader) -> Result<T>) -> Result<T> {
        f(&self.inner.reader)
    }

    fn session(&self, sid: &str) -> Result<Session> {
        self.read(|r| Ok(r.session(sid)?.val))?
            .ok_or_else(|| Error::UnknownSession(sid.to_owned()))
    }

    fn model_choice(&self) -> Result<(i64, Option<String>, Option<String>)> {
        Ok(model_choice(
            self.inner.reader.model_selection()?,
            self.inner.cfg.model.as_deref(),
        ))
    }

    pub fn model_selection(&self) -> Result<(i64, Option<String>)> {
        let (rev, model, effort) = self.model_choice()?;
        let effective = model
            .as_deref()
            .map(|m| {
                resolve_choice(
                    &self.providers(),
                    &self.inner.cfg.effort,
                    m,
                    effort.as_deref(),
                )
            })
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
        let effective = resolve_choice(
            &self.providers(),
            &self.inner.cfg.effort,
            active,
            active_effort,
        )?;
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
        describe_model(&self.providers(), &self.inner.cfg.effort, model)
    }
}

pub fn effective_model(
    dir: &Path,
    configured: Option<&str>,
    providers: &[plasma_provider::Provider],
    default_effort: &Effort,
) -> Result<Option<String>> {
    let event = if plasma_store::exists(dir) {
        Reader::open_read_only(dir)?.model_selection()?
    } else {
        None
    };
    let (_, model, effort) = model_choice(event, configured);
    let Some(model) = model else { return Ok(None) };
    if let Some((name, _)) = model.split_once('/')
        && let Some(provider) = providers.iter().find(|p| p.name == name)
    {
        plasma_provider::saved(&dir.join(DISCOVERY), provider);
    }
    resolve_choice(providers, default_effort, &model, effort.as_deref()).map(Some)
}

fn model_choice(
    event: Option<Event>,
    configured: Option<&str>,
) -> (i64, Option<String>, Option<String>) {
    let (model, effort) = configured.map_or((None, None), |m| match m.split_once('#') {
        Some((m, e)) => (Some(m), Some(e)),
        None => (Some(m), None),
    });
    let field = |key: &str, fallback: Option<&str>| {
        event
            .as_ref()
            .and_then(|e| e.data[key].as_str())
            .or(fallback)
            .map(str::to_owned)
    };
    (
        event.as_ref().map_or(0, |e| e.stream_seq),
        field("model", model),
        field("effort", effort),
    )
}

fn resolve_choice(
    providers: &[plasma_provider::Provider],
    default_effort: &Effort,
    model: &str,
    effort: Option<&str>,
) -> Result<String> {
    let chosen = describe_model(providers, default_effort, model)?;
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

fn describe_model(
    providers: &[plasma_provider::Provider],
    default_effort: &Effort,
    model: &str,
) -> Result<Resolved> {
    let (model, effort) = match model.split_once('#') {
        Some((m, e)) => (m, Some(e.parse::<Effort>().map_err(Error::NoModel)?)),
        None => (model, None),
    };
    let (name, id) = model.split_once('/').ok_or_else(|| {
        Error::NoModel(format!(
            "model `{model}` must be written `<provider>/<model>`"
        ))
    })?;
    let provider = providers.iter()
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
        provider: provider.clone(),
        key: None,
        effort: effort.unwrap_or_else(|| default_effort.clone()),
    })
}

#[derive(Clone)]
struct Resolved {
    full: String,
    id: String,
    provider: plasma_provider::Provider,
    key: Option<Key>,
    effort: Effort,
}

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
                            let rid = e.data.get("request_id").and_then(Value::as_str);
                            ends.finished(&e.aggregate_id, rid, &task::reason(e));
                        }
                        let _ = bus.send(Signal::Durable(e.clone()));
                    }
                }
                let _ = reply.send(res);
                for warning in store.take_warnings() {
                    log::warn!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "store.warning", "warning": warning}));
                }
            }
            Cmd::Reader(reply) => {
                let _ = reply.send(store.reader());
            }
            Cmd::Stop => return,
        }
    }
}

fn recover(
    store: &mut Store,
    resumed: &HashSet<String>,
    replay: bool,
) -> Result<Vec<(String, Job)>> {
    let read = store.reader()?;
    let recovery = read.recovery()?;
    let mut queued = Vec::new();
    for s in read.sessions()?.val {
        let rec = recovery.get(&s.id).copied().unwrap_or_default();
        let idle = s.status != "running"
            && !rec.last_turn_restarted
            && (replay || !rec.has_pending_inputs)
            && !(s.parent_id.is_none() && rec.has_pending_queue);
        if idle && replay {
            continue;
        }
        if store.is_session_active(&s.id) {
            if !replay {
                return Err(Error::Unavailable(
                    "sandbox session is already active".into(),
                ));
            }
            continue;
        }
        if idle {
            continue;
        }
        if !read.readable(&s.id)? {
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
                    kind::REQUEST_OPENED,
                    kind::REQUEST_RESOLVED,
                    kind::REQUEST_DEFERRED,
                    kind::TURN_FINISHED,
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
            let waiting = questions::fold(&s.id, &evs)
                .into_iter()
                .any(|q| q.status == QuestionStatus::Open && q.blocking);
            if waiting {
                out.extend(carried.drain(..).map(|rid| input::restarted(&s.id, &rid)));
            }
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
                        "retryable": replay && !waiting,
                    }),
                ));
            }
            out.push(ev(
                &s.id,
                kind::TURN_FINISHED,
                json!({ "turn_id": turn_id, "reason": "interrupted", "by": "restart", "retryable": replay && !waiting }),
            ));
            out.push(ev(
                &s.id,
                kind::SESSION_UPDATED,
                json!({ "status": "idle" }),
            ));
            store.append(out)?;
            started = !waiting
                && evs.iter().any(|e| {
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
        if !replay {
            if rec.has_pending_queue || rec.has_pending_inputs {
                let mut out = Vec::new();
                for e in read.aggregate_of(&s.id, &[kind::PROMPT_QUEUED])? {
                    if let Some(rid) = e.data["request_id"].as_str()
                        && read.input(&s.id, rid)?.val.is_some_and(|r| {
                            matches!(r["state"].as_str(), Some("admitted" | "delivered"))
                        })
                    {
                        out.push(input::restarted(&s.id, rid));
                    }
                }
                if rec.has_pending_queue {
                    out.push(ev(&s.id, kind::QUEUE_CLEARED, json!({"by": "restart"})));
                }
                if !out.is_empty() {
                    store.append(out)?;
                }
            }
            continue;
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
                    acp_prompt: e.data.get("acp_prompt").cloned(),
                    files: serde_json::from_value(
                        e.data.get("files").cloned().unwrap_or_else(|| json!([])),
                    )
                    .map_err(plasma_store::Error::Json)?,
                    images: serde_json::from_value(
                        e.data.get("images").cloned().unwrap_or_else(|| json!([])),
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

fn id(prefix: &str) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    static SALT: OnceLock<u32> = OnceLock::new();
    let salt = SALT.get_or_init(|| getrandom::u32().unwrap_or_else(|_| std::process::id()));
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!(
        "{prefix}_{ms:011x}{salt:08x}{:06x}",
        N.fetch_add(1, Ordering::Relaxed) & 0xff_ffff
    )
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;

    #[test]
    fn legacy_session_uses_saved_model_selection_when_pinning()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        store.append(vec![
            ev(
                "s1",
                kind::SESSION_CREATED,
                json!({ "title": "legacy", "directory": "/tmp" }),
            ),
            ev(
                "settings:model",
                plasma_store::kind::MODEL_SELECTED,
                json!({ "model": "saved/model", "effort": "high" }),
            ),
        ])?;

        pin_legacy_session_models(&mut store, Some("configured/model#low"))?;

        let reader = store.reader()?;
        let pinned = reader
            .aggregate("s1")?
            .into_iter()
            .find(|event| event.kind == kind::SESSION_UPDATED)
            .expect("legacy session should be pinned");
        assert_eq!(pinned.data["model"], "saved/model#high");
        assert!(reader.legacy_sessions_without_model()?.is_empty());
        Ok(())
    }

    #[test]
    fn legacy_session_without_a_model_keeps_no_model_startup_safe()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        store.append(vec![ev(
            "s1",
            kind::SESSION_CREATED,
            json!({ "title": "legacy", "directory": "/tmp" }),
        )])?;

        pin_legacy_session_models(&mut store, None)?;
        pin_legacy_session_models(&mut store, None)?;

        let reader = store.reader()?;
        assert_eq!(reader.aggregate("s1")?.len(), 1);
        assert_eq!(reader.aggregate("settings:model:scoped")?.len(), 1);
        assert_eq!(reader.legacy_sessions_without_model()?, vec!["s1"]);
        Ok(())
    }
}
