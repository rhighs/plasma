//! The session kernel: prompt admission, the turn and step loop, restart
//! recovery and the live event bus. One writer thread owns the store; every
//! durable event is broadcast after it commits.

mod history;
mod turn;

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use plasma_provider::{Cell, Key};
use plasma_store::{Event, NewEvent, Reader, Store};
use serde_json::{Value, json};
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use plasma_store::{Message, Part, Session, Snapshot, Tail};
pub use plasma_tools::{Action, Reply, Rule, Rules};

pub mod kind {
    pub use plasma_store::kind::{
        MESSAGE_CREATED, MESSAGE_PART_UPDATED, SESSION_CREATED, SESSION_DELETED, SESSION_UPDATED,
    };
    pub const PROMPT_QUEUED: &str = "prompt.queued";
    pub const QUEUE_CLEARED: &str = "queue.cleared";
    pub const TURN_STARTED: &str = "turn.started";
    pub const TURN_FINISHED: &str = "turn.finished";
    pub const STEP_STARTED: &str = "step.started";
    pub const STEP_FINISHED: &str = "step.finished";
    pub const STEP_FAILED: &str = "step.failed";
    pub const REQUEST_OPENED: &str = "request.opened";
    pub const REQUEST_RESOLVED: &str = "request.resolved";
    pub const PART_DELTA: &str = "part.delta";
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
    pub cells: Vec<Cell>,
    pub cred_dir: PathBuf,
    /// Default `<cell>/<model>` for sessions without their own.
    pub model: Option<String>,
    pub system: Option<String>,
    pub rules: Rules,
    pub max_steps: u32,
    pub queue: usize,
    pub idle: Duration,
    pub bus: usize,
}

impl Config {
    pub fn new(cells: Vec<Cell>, cred_dir: PathBuf) -> Self {
        Self {
            cells,
            cred_dir,
            model: None,
            system: None,
            rules: Rules::default(),
            max_steps: 50,
            queue: 32,
            idle: Duration::from_secs(600),
            bus: 1024,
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

struct Inner {
    cfg: Config,
    http: reqwest::Client,
    tx: mpsc::Sender<Cmd>,
    read: Mutex<Reader>,
    bus: broadcast::Sender<Signal>,
    head: Arc<AtomicI64>,
    runs: Mutex<HashMap<String, Run>>,
    asks: Mutex<HashMap<String, Pending>>,
    epoch: String,
    writer: Mutex<Option<thread::JoinHandle<()>>>,
}

enum Cmd {
    Append(
        Vec<NewEvent>,
        oneshot::Sender<plasma_store::Result<Vec<Event>>>,
    ),
    Reader(oneshot::Sender<plasma_store::Result<Reader>>),
    Stop,
}

#[derive(Default)]
struct Run {
    queue: VecDeque<Job>,
    /// Present only while a turn's steps run; taking it is the interrupt.
    cancel: Option<CancellationToken>,
    task: Option<JoinHandle<()>>,
}

/// An open permission or question request, answered through `reply`.
struct Pending {
    sid: String,
    call_id: String,
    tx: oneshot::Sender<Reply>,
}

struct Job {
    request_id: Option<String>,
    text: Option<String>,
}

impl Kernel {
    /// Opens the store and marks every turn a previous process left running
    /// as interrupted; nothing resumes on its own.
    pub fn open(dir: &Path, cfg: Config) -> Result<Self> {
        let mut store = Store::open(dir)?;
        recover(&mut store)?;
        let read = store.reader()?;
        let head = Arc::new(AtomicI64::new(read.head()?));
        let (bus, _) = broadcast::channel(cfg.bus.max(1));
        let (tx, rx) = mpsc::channel();
        let writer = {
            let bus = bus.clone();
            let head = Arc::clone(&head);
            thread::Builder::new()
                .name("plasma-store".into())
                .spawn(move || write_loop(store, &rx, &bus, &head))
                .map_err(|e| Error::Store(e.into()))?
        };
        Ok(Self {
            inner: Arc::new(Inner {
                http: plasma_provider::http_client().map_err(Error::Provider)?,
                cfg,
                tx,
                read: Mutex::new(read),
                bus,
                head,
                runs: Mutex::new(HashMap::new()),
                asks: Mutex::new(HashMap::new()),
                epoch: id("epoch"),
                writer: Mutex::new(Some(writer)),
            }),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Signal> {
        self.inner.bus.subscribe()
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
        if let Some(m) = &s.model {
            self.resolve(m).await?;
        }
        let sid = id("ses");
        self.append(vec![ev(
            &sid,
            kind::SESSION_CREATED,
            json!({
                "parent_id": s.parent_id,
                "title": s.title,
                "directory": s.directory,
                "model": s.model,
                "agent": s.agent,
            }),
        )])
        .await?;
        self.emit(&sid, "session.started", json!({}));
        Ok(sid)
    }

    /// Stops the session's turn, drops its queue, then deletes it.
    pub async fn delete(&self, sid: &str) -> Result<()> {
        self.session(sid)?;
        let task = self.runs().remove(sid).and_then(|run| {
            if let Some(c) = run.cancel {
                c.cancel();
            }
            run.task
        });
        if let Some(t) = task {
            let _ = t.await;
        }
        self.append(vec![ev(sid, kind::SESSION_DELETED, json!({}))])
            .await?;
        self.emit(sid, "session.ended", json!({}));
        Ok(())
    }

    /// Admits a prompt. A request id already admitted for this session is a
    /// no-op; a prompt while a turn runs joins the bounded queue.
    pub async fn prompt(&self, sid: &str, request_id: &str, text: &str) -> Result<Admission> {
        let s = self.session(sid)?;
        self.model_for(&s).await?;
        if self
            .runs()
            .get(sid)
            .is_some_and(|r| r.queue.len() >= self.inner.cfg.queue)
        {
            return Err(Error::QueueFull(sid.to_owned()));
        }
        let queued = NewEvent {
            id: format!("prompt:{sid}:{request_id}"),
            aggregate_id: sid.to_owned(),
            kind: kind::PROMPT_QUEUED.to_owned(),
            version: 1,
            data: json!({ "request_id": request_id, "text": text }),
        };
        match self.append(vec![queued]).await {
            Err(Error::Store(plasma_store::Error::Duplicate(_))) => {
                return Ok(Admission::Duplicate);
            }
            r => r?,
        };
        self.emit(sid, "input.submitted", json!({ "request_id": request_id }));
        Ok(self.admit(
            sid,
            Job {
                request_id: Some(request_id.to_owned()),
                text: Some(text.to_owned()),
            },
        ))
    }

    /// Runs a new turn on the existing history, for a failed or interrupted
    /// turn.
    pub async fn retry(&self, sid: &str) -> Result<Admission> {
        let s = self.session(sid)?;
        self.model_for(&s).await?;
        if self.runs().get(sid).is_some_and(|r| r.task.is_some()) {
            return Err(Error::Busy(sid.to_owned()));
        }
        Ok(self.admit(
            sid,
            Job {
                request_id: None,
                text: None,
            },
        ))
    }

    /// Cancels the running turn; the first queued prompt starts next. Returns
    /// false when nothing was running.
    pub fn interrupt(&self, sid: &str) -> bool {
        let Some(c) = self.runs().get_mut(sid).and_then(|r| r.cancel.take()) else {
            return false;
        };
        c.cancel();
        self.emit(sid, "run.cancellation.requested", json!({}));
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
        self.session(sid)?;
        self.resolve(model).await?;
        self.append(vec![ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "model": model }),
        )])
        .await?;
        self.emit(sid, "model.changed", json!({ "model": model }));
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

    fn admit(&self, sid: &str, job: Job) -> Admission {
        let mut runs = self.runs();
        let run = runs.entry(sid.to_owned()).or_default();
        run.queue.push_back(job);
        if run.task.is_some() {
            return Admission::Queued(run.queue.len());
        }
        run.task = Some(tokio::spawn(turn::drive(self.clone(), sid.to_owned())));
        Admission::Started
    }

    async fn append(&self, evs: Vec<NewEvent>) -> Result<Vec<Event>> {
        let (tx, rx) = oneshot::channel();
        self.inner
            .tx
            .send(Cmd::Append(evs, tx))
            .map_err(|_| Error::Stopped)?;
        Ok(rx.await.map_err(|_| Error::Stopped)??)
    }

    /// Every kernel lifecycle boundary passes through here under its ACLP
    /// event name; the hook chain (END-1765) attaches at this seam.
    fn emit(&self, sid: &str, event: &'static str, data: Value) {
        self.live(sid, event, data);
    }

    fn live(&self, sid: &str, kind: &'static str, data: Value) {
        let _ = self.inner.bus.send(Signal::Live {
            after: self.inner.head.load(Ordering::Acquire),
            session_id: sid.to_owned(),
            kind,
            data,
        });
    }

    fn runs(&self) -> MutexGuard<'_, HashMap<String, Run>> {
        self.inner
            .runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn asks(&self) -> MutexGuard<'_, HashMap<String, Pending>> {
        self.inner
            .asks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> MutexGuard<'_, Reader> {
        self.inner
            .read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn session(&self, sid: &str) -> Result<Session> {
        self.read()
            .session(sid)?
            .val
            .ok_or_else(|| Error::UnknownSession(sid.to_owned()))
    }

    async fn model_for(&self, s: &Session) -> Result<Resolved> {
        let model = s
            .model
            .as_deref()
            .or(self.inner.cfg.model.as_deref())
            .ok_or_else(|| {
                Error::NoModel(
                    "no model selected: connect a provider and pick a model such as anthropic/claude-sonnet-4-5"
                        .into(),
                )
            })?;
        self.resolve(model).await
    }

    async fn resolve(&self, model: &str) -> Result<Resolved> {
        let (name, id) = model.split_once('/').ok_or_else(|| {
            Error::NoModel(format!("model `{model}` must be written `<cell>/<model>`"))
        })?;
        let cell = self
            .inner
            .cfg
            .cells
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                Error::NoModel(format!(
                    "unknown provider `{name}`: install its cell or pick another model"
                ))
            })?;
        let key = plasma_provider::key(&self.inner.http, cell, &self.inner.cfg.cred_dir)
            .await
            .map_err(|e| Error::NoModel(e.to_string()))?;
        Ok(Resolved {
            full: model.to_owned(),
            id: id.to_owned(),
            cell: cell.clone(),
            key,
        })
    }
}

struct Resolved {
    full: String,
    id: String,
    cell: Cell,
    key: Option<Key>,
}

fn write_loop(
    mut store: Store,
    rx: &mpsc::Receiver<Cmd>,
    bus: &broadcast::Sender<Signal>,
    head: &AtomicI64,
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

/// A running session's newest claim names the turn it was running.
fn recover(store: &mut Store) -> Result<()> {
    let read = store.reader()?;
    for s in read
        .sessions()?
        .val
        .into_iter()
        .filter(|s| s.status == "running")
    {
        let turn_id = read
            .aggregate(&s.id)?
            .into_iter()
            .rev()
            .find_map(|e| {
                (e.kind == kind::SESSION_UPDATED)
                    .then(|| e.data.pointer("/claim/turn_id").cloned())
                    .flatten()
            })
            .unwrap_or(Value::Null);
        store.append(vec![
            ev(
                &s.id,
                kind::TURN_FINISHED,
                json!({ "turn_id": turn_id, "reason": "interrupted", "by": "restart", "retryable": true }),
            ),
            ev(&s.id, kind::QUEUE_CLEARED, json!({ "reason": "restart" })),
            ev(&s.id, kind::SESSION_UPDATED, json!({ "status": "idle" })),
        ])?;
    }
    Ok(())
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
