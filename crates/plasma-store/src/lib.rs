//! Durable plain-file JSONL event log and in-memory projections for the Plasma kernel.
//!
//! One `Store` per data directory owns the append handle and an exclusive lock
//! file. In-process `Reader`s share the same in-memory state with no file
//! descriptors; external `Reader::open_read_only` instances tail `events.jsonl`
//! without taking the lock.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod incident;
pub mod input;
mod project;

pub mod kind {
    pub const MODEL_SELECTED: &str = "model.selected";
    pub const SESSION_CREATED: &str = "session.created";
    pub const SESSION_UPDATED: &str = "session.updated";
    pub const SESSION_DELETED: &str = "session.deleted";
    pub const MESSAGE_CREATED: &str = "message.created";
    pub const MESSAGE_PART_UPDATED: &str = "message.part.updated";
    /// An allow rule kept for the aggregate it is written to: a session, or
    /// `project:<directory>`.
    pub const PERMISSION_GRANTED: &str = "permission.granted";
    /// A summary that replaces the history before it as model input. It
    /// projects as a `compaction` message with one `summary` part.
    pub const SESSION_COMPACTED: &str = "session.compacted";
}

pub const LOG_FILE: &str = "events.jsonl";
const LOCK: &str = "kernel.lock";
const LOCK_WAIT: Duration = Duration::from_secs(2);

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Locked(PathBuf),
    Duplicate(String),
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked(p) => write!(f, "store locked by another process: {}", p.display()),
            Self::Duplicate(id) => write!(f, "duplicate event id {id}"),
            Self::Io(e) => e.fmt(f),
            Self::Json(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Locked(_) | Self::Duplicate(_) => None,
            Self::Io(e) => Some(e),
            Self::Json(e) => Some(e),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewEvent {
    pub id: String,
    pub aggregate_id: String,
    pub kind: String,
    pub version: u32,
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub stream_seq: i64,
    pub id: String,
    pub aggregate_id: String,
    pub aggregate_seq: i64,
    pub kind: String,
    pub version: u32,
    pub data: Value,
    pub created: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot<T> {
    pub at: i64,
    pub val: T,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tail {
    Events(Vec<Event>),
    Reset { floor: i64, head: i64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub directory: String,
    pub model: Option<String>,
    pub agent: Option<String>,
    pub slug: Option<String>,
    pub status: String,
    pub created: i64,
    pub updated: i64,
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: String,
    pub session_id: String,
    pub role: String,
    pub data: Value,
    pub created: i64,
    pub parts: Vec<Part>,
}

pub type SuggestionContext = (Vec<(String, String)>, Vec<String>);

#[derive(Debug, Clone, PartialEq)]
pub struct MessagePage {
    pub messages: Vec<Message>,
    pub events: Vec<Event>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub id: String,
    pub kind: String,
    pub data: Value,
}

#[derive(Debug, Clone)]
pub(crate) struct StoredMessage {
    pub(crate) ord: i64,
    pub(crate) message: Message,
}

#[derive(Debug, Clone)]
pub(crate) struct TranscriptRow {
    pub(crate) kind: &'static str,
    pub(crate) id: String,
    pub(crate) rev: i64,
    pub(crate) synthetic: i64,
    pub(crate) tie: i64,
    pub(crate) public_id: String,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) head: i64,
    pub(crate) floor: i64,
    pub(crate) events: Vec<Event>,
    pub(crate) event_ids: HashSet<String>,
    pub(crate) aggregate_seqs: HashMap<String, i64>,
    pub(crate) by_aggregate: HashMap<String, Vec<usize>>,
    pub(crate) by_kind: HashMap<String, Vec<usize>>,
    pub(crate) sessions: HashMap<String, Session>,
    pub(crate) messages: HashMap<String, Vec<StoredMessage>>,
    pub(crate) msg_index: HashMap<String, (String, usize)>,
    pub(crate) orphan_parts: HashMap<String, Vec<Part>>,
    pub(crate) transcript: HashMap<String, Vec<TranscriptRow>>,
    pub(crate) grants: HashMap<String, BTreeSet<(String, String)>>,
    pub(crate) files: HashMap<String, BTreeMap<PathBuf, u64>>,
}

impl State {
    pub(crate) fn push_event(&mut self, ev: Event) -> Result<()> {
        let idx = self.events.len();
        self.head = self.head.max(ev.stream_seq);
        self.event_ids.insert(ev.id.clone());
        let entry = self
            .aggregate_seqs
            .entry(ev.aggregate_id.clone())
            .or_insert(-1);
        *entry = (*entry).max(ev.aggregate_seq);
        self.by_aggregate
            .entry(ev.aggregate_id.clone())
            .or_default()
            .push(idx);
        self.by_kind.entry(ev.kind.clone()).or_default().push(idx);
        project::apply(self, &ev)?;
        self.events.push(ev);
        Ok(())
    }

    fn rebuild(&mut self) -> Result<()> {
        self.sessions.clear();
        self.messages.clear();
        self.msg_index.clear();
        self.orphan_parts.clear();
        self.transcript.clear();
        self.grants.clear();
        self.files.clear();
        let events = std::mem::take(&mut self.events);
        let res = (|| -> Result<()> {
            for ev in &events {
                project::apply(self, ev)?;
            }
            Ok(())
        })();
        self.events = events;
        res
    }

    pub(crate) fn aggregate_events<'a>(
        &'a self,
        id: &str,
    ) -> impl DoubleEndedIterator<Item = &'a Event> + 'a {
        self.by_aggregate
            .get(id)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|&i| &self.events[i])
    }

    pub(crate) fn kind_events<'a>(
        &'a self,
        kind: &str,
    ) -> impl DoubleEndedIterator<Item = &'a Event> + 'a {
        self.by_kind
            .get(kind)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|&i| &self.events[i])
    }
}

/// `$HOME`, else `%USERPROFILE%` on Windows, which does not set `HOME`.
pub fn home_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    var("HOME")
        .or_else(|| var("USERPROFILE").filter(|_| cfg!(windows)))
        .map(PathBuf::from)
}

/// `$XDG_DATA_HOME/plasma`, else `%LOCALAPPDATA%\plasma` on Windows, else
/// `~/.local/share/plasma`.
pub fn default_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    var("XDG_DATA_HOME")
        .or_else(|| var("LOCALAPPDATA").filter(|_| cfg!(windows)))
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".local/share")))
        .map(|d| d.join("plasma"))
}

#[cfg(not(target_os = "android"))]
fn try_lock(file: &File) -> std::result::Result<(), TryLockError> {
    file.try_lock()
}

/// std's `File::try_lock` returns "unsupported" on Android; flock works there.
#[cfg(target_os = "android")]
fn try_lock(file: &File) -> std::result::Result<(), TryLockError> {
    use rustix::fs::{FlockOperation, flock};
    match flock(file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(()),
        Err(e) if e == rustix::io::Errno::WOULDBLOCK => Err(TryLockError::WouldBlock),
        Err(e) => Err(TryLockError::Error(e.into())),
    }
}

/// The pid the process that holds the store's lock recorded in it, `None`
/// when nobody holds the lock.
pub fn lock_holder(dir: &Path) -> Option<u32> {
    let mut lock = File::open(dir.join(LOCK)).ok()?;
    match try_lock(&lock) {
        Err(TryLockError::WouldBlock) => {
            let mut text = String::new();
            lock.read_to_string(&mut text).ok()?;
            text.trim().parse().ok()
        }
        _ => None,
    }
}

/// Whether `dir` already has an event log on disk.
pub fn exists(dir: &Path) -> bool {
    dir.join(LOG_FILE).is_file()
}

#[derive(Debug)]
pub struct Store {
    state: Arc<RwLock<State>>,
    path: PathBuf,
    file: File,
    _lock: File,
}

/// The data directory holds transcripts and shell output: private to the user.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)
}

fn open_private_append(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

fn load_lines(
    file: &mut File,
    from: u64,
    state: &mut State,
    truncate_partial: bool,
) -> Result<u64> {
    let len = file.metadata()?.len();
    if len < from {
        *state = State::default();
        return load_lines(file, 0, state, truncate_partial);
    }
    if len == from {
        return Ok(from);
    }
    file.seek(SeekFrom::Start(from))?;
    let mut reader = BufReader::new(&*file);
    let mut pos = from;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let complete = line.ends_with('\n');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            pos += n as u64;
            continue;
        }
        if !complete {
            // An unterminated trailing line comes from a writer killed mid-write
            // (or an in-progress append seen by a read-only reader). Leave `pos`
            // before it so the next read retries once the write finishes.
            if truncate_partial {
                file.set_len(pos)?;
            }
            break;
        }
        let ev: Event = serde_json::from_str(trimmed)?;
        state.push_event(ev)?;
        pos += n as u64;
    }
    Ok(pos)
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        private_dir(dir)?;
        let lock_path = dir.join(LOCK);
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)?;
        let deadline = std::time::Instant::now() + LOCK_WAIT;
        loop {
            match try_lock(&lock) {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(TryLockError::WouldBlock) => return Err(Error::Locked(lock_path)),
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        lock.set_len(0)?;
        (&lock).write_all(std::process::id().to_string().as_bytes())?;
        let path = dir.join(LOG_FILE);
        let mut file = open_private_append(&path)?;
        let mut state = State::default();
        load_lines(&mut file, 0, &mut state, true)?;
        Ok(Self {
            state: Arc::new(RwLock::new(state)),
            path,
            file,
            _lock: lock,
        })
    }

    pub fn reader(&self) -> Result<Reader> {
        Ok(Reader {
            inner: ReaderInner::Shared {
                state: Arc::downgrade(&self.state),
                disk: Arc::new(Mutex::new(DiskState {
                    path: self.path.clone(),
                    offset: 0,
                    state: State::default(),
                })),
            },
        })
    }

    pub fn append(&mut self, evs: Vec<NewEvent>) -> Result<Vec<Event>> {
        if evs.is_empty() {
            return Ok(Vec::new());
        }
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let created = now();
        let mut next_stream = state.head;
        let mut batch_ids = HashSet::with_capacity(evs.len());
        let mut agg_seqs: HashMap<String, i64> = HashMap::new();
        let mut prepared = Vec::with_capacity(evs.len());
        let mut buf = Vec::new();

        for ev in evs {
            if state.event_ids.contains(&ev.id) || !batch_ids.insert(ev.id.clone()) {
                return Err(Error::Duplicate(ev.id));
            }
            let agg_seq = match agg_seqs.get_mut(&ev.aggregate_id) {
                Some(seq) => {
                    *seq += 1;
                    *seq
                }
                None => {
                    let seq = state
                        .aggregate_seqs
                        .get(&ev.aggregate_id)
                        .map_or(0, |s| s + 1);
                    agg_seqs.insert(ev.aggregate_id.clone(), seq);
                    seq
                }
            };
            next_stream += 1;
            let built = Event {
                stream_seq: next_stream,
                id: ev.id,
                aggregate_id: ev.aggregate_id,
                aggregate_seq: agg_seq,
                kind: ev.kind,
                version: ev.version,
                data: ev.data,
                created,
            };
            project::validate(&built)?;
            serde_json::to_writer(&mut buf, &built)?;
            buf.push(b'\n');
            prepared.push(built);
        }

        self.file.write_all(&buf)?;
        self.file.flush()?;

        for ev in &prepared {
            state.push_event(ev.clone())?;
        }
        Ok(prepared)
    }

    pub fn rebuild(&mut self) -> Result<()> {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        state.rebuild()
    }
}

#[derive(Debug)]
struct DiskState {
    path: PathBuf,
    offset: u64,
    state: State,
}

impl DiskState {
    fn sync(&mut self) -> Result<()> {
        let mut file = File::open(&self.path)?;
        self.offset = load_lines(&mut file, self.offset, &mut self.state, false)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
enum ReaderInner {
    Shared {
        state: Weak<RwLock<State>>,
        disk: Arc<Mutex<DiskState>>,
    },
    Disk(Arc<Mutex<DiskState>>),
}

#[derive(Debug, Clone)]
pub struct Reader {
    inner: ReaderInner,
}

impl Reader {
    /// A read-only handle to the store a `Store` opened in `dir`.
    pub fn open(dir: &Path) -> Result<Self> {
        Self::open_read_only(dir)
    }

    /// Like [`Reader::open`], failing when no event log exists yet so another
    /// process's store can be read without taking its lock.
    pub fn open_read_only(dir: &Path) -> Result<Self> {
        let path = dir.join(LOG_FILE);
        if !path.is_file() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no store at {}", path.display()),
            )));
        }
        let mut disk = DiskState {
            path,
            offset: 0,
            state: State::default(),
        };
        disk.sync()?;
        Ok(Self {
            inner: ReaderInner::Disk(Arc::new(Mutex::new(disk))),
        })
    }

    pub(crate) fn with_state<T>(&self, f: impl FnOnce(&State) -> Result<T>) -> Result<T> {
        match &self.inner {
            ReaderInner::Shared { state, disk } => {
                if let Some(state) = state.upgrade() {
                    let guard = state.read().unwrap_or_else(PoisonError::into_inner);
                    f(&guard)
                } else {
                    let mut guard = disk.lock().unwrap_or_else(PoisonError::into_inner);
                    guard.sync()?;
                    f(&guard.state)
                }
            }
            ReaderInner::Disk(disk) => {
                let mut guard = disk.lock().unwrap_or_else(PoisonError::into_inner);
                guard.sync()?;
                f(&guard.state)
            }
        }
    }

    pub(crate) fn snapshot<T>(&self, f: impl FnOnce(&State) -> Result<T>) -> Result<Snapshot<T>> {
        self.with_state(|s| {
            let at = s.head;
            let val = f(s)?;
            Ok(Snapshot { at, val })
        })
    }

    pub fn head(&self) -> Result<i64> {
        self.with_state(|s| Ok(s.head))
    }

    pub fn sessions(&self) -> Result<Snapshot<Vec<Session>>> {
        self.snapshot(|s| {
            let mut out: Vec<Session> = s.sessions.values().cloned().collect();
            out.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
            Ok(out)
        })
    }

    pub fn session(&self, id: &str) -> Result<Snapshot<Option<Session>>> {
        self.snapshot(|s| Ok(s.sessions.get(id).cloned()))
    }

    pub fn messages(&self, session_id: &str) -> Result<Snapshot<Vec<Message>>> {
        self.messages_after(session_id, -1)
    }

    /// The messages created past stream position `after` (a snapshot's `at`),
    /// with their parts.
    pub fn messages_after(&self, session_id: &str, after: i64) -> Result<Snapshot<Vec<Message>>> {
        self.snapshot(|s| Ok(load_messages(s, session_id, after)))
    }

    /// The newest compaction message and everything after it, or the whole
    /// session when it was never compacted: all that model history reads.
    pub fn messages_since_compaction(&self, session_id: &str) -> Result<Snapshot<Vec<Message>>> {
        self.snapshot(|s| {
            let from = s.messages.get(session_id).and_then(|msgs| {
                msgs.iter()
                    .rev()
                    .find(|m| m.message.role == "compaction")
                    .map(|m| m.ord)
            });
            Ok(load_messages(s, session_id, from.map_or(-1, |ord| ord - 1)))
        })
    }

    /// Stable rank, or no rank if the part has never been visible at this cursor.
    pub fn reasoning_ordinal(
        &self,
        sid: &str,
        mid: &str,
        id: &str,
        at: i64,
    ) -> Result<Option<u64>> {
        let ranks = self.reasoning_ordinals(sid, mid, at)?;
        Ok(ranks.get(id).copied())
    }

    /// Legacy history needs all ranks for a message, including reserved slots.
    pub fn reasoning_ordinals(
        &self,
        sid: &str,
        mid: &str,
        at: i64,
    ) -> Result<HashMap<String, u64>> {
        self.with_state(|s| {
            let mut first: HashMap<&str, i64> = HashMap::new();
            for ev in s.aggregate_events(sid) {
                if ev.stream_seq > at || ev.kind != kind::MESSAGE_PART_UPDATED {
                    continue;
                }
                if ev.data["message_id"].as_str() != Some(mid)
                    || ev.data["kind"].as_str() != Some("reasoning")
                {
                    continue;
                }
                let Some(part_id) = ev.data["id"].as_str() else {
                    continue;
                };
                let body = &ev.data["data"];
                if !body["redacted"].is_null() {
                    continue;
                }
                if body["text"].as_str().is_none_or(str::is_empty) {
                    continue;
                }
                first.entry(part_id).or_insert(ev.stream_seq);
            }
            let mut ordered: Vec<(&str, i64)> = first.into_iter().collect();
            ordered.sort_by_key(|&(_, seq)| seq);
            let mut ranks = HashMap::with_capacity(ordered.len());
            for (rank, (part_id, _)) in ordered.into_iter().enumerate() {
                ranks.insert(part_id.to_owned(), rank as u64);
            }
            Ok(ranks)
        })
    }

    /// A bounded text-only sample. The second list contains only prompts actually
    /// promoted in other sessions, not queued inputs or injected text.
    pub fn suggestion_context(&self, sid: &str) -> Result<SuggestionContext> {
        self.with_state(|s| {
            let mut recent: Vec<(String, String)> = s
                .messages
                .get(sid)
                .into_iter()
                .flat_map(|msgs| msgs.iter().rev())
                .filter(|m| is_promoted_user(&m.message) || m.message.role == "assistant")
                .filter_map(|m| {
                    let text = primary_text(&m.message)?;
                    Some((m.message.role.clone(), take_chars(text, 1200)))
                })
                .take(10)
                .collect();
            recent.reverse();

            let mut other: Vec<(i64, String)> = Vec::new();
            for (other_sid, msgs) in &s.messages {
                if other_sid == sid {
                    continue;
                }
                for m in msgs {
                    if is_promoted_user(&m.message)
                        && let Some(text) = primary_text(&m.message)
                    {
                        other.push((m.ord, take_chars(text, 400)));
                    }
                }
            }
            other.sort_by(|a, b| b.0.cmp(&a.0));
            other.truncate(12);
            let examples = other.into_iter().map(|(_, text)| text).collect();
            Ok((recent, examples))
        })
    }

    /// Select transcript ids before loading parts and step payloads; None means an unknown cursor.
    pub fn message_page(
        &self,
        session: &str,
        asc: bool,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Snapshot<Option<MessagePage>>> {
        self.snapshot(|s| {
            let rows = s.transcript.get(session).map(Vec::as_slice).unwrap_or(&[]);
            let mut ordered: Vec<&TranscriptRow> = rows.iter().collect();
            ordered.sort_by_key(|r| (r.rev, r.synthetic, r.tie));
            if asc {
                ordered.reverse();
            }

            let mut public_counts: HashMap<&str, usize> = HashMap::with_capacity(ordered.len());
            let mut exact_keys: HashSet<String> = HashSet::with_capacity(ordered.len());
            for r in &ordered {
                *public_counts.entry(r.public_id.as_str()).or_insert(0) += 1;
                exact_keys.insert(format!("{}:{}", r.kind, r.id));
            }

            let start = match cursor {
                None => 0,
                Some(c) => {
                    let exact = ordered.iter().position(|r| {
                        c.split_once(':')
                            .is_some_and(|(k, id)| r.kind == k && r.id == id)
                    });
                    let found = exact.or_else(|| {
                        (public_counts.get(c).copied() == Some(1))
                            .then(|| ordered.iter().position(|r| r.public_id == c))
                            .flatten()
                    });
                    match found {
                        Some(pos) => pos + 1,
                        None => return Ok(None),
                    }
                }
            };

            let slice = &ordered[start..];
            let has_more = slice.len() > limit;
            let chosen = &slice[..slice.len().min(limit)];
            let next = if has_more {
                chosen.last().map(|r| {
                    if public_counts.get(r.public_id.as_str()).copied() == Some(1)
                        && !exact_keys.contains(&r.public_id)
                    {
                        r.public_id.clone()
                    } else {
                        format!("{}:{}", r.kind, r.id)
                    }
                })
            } else {
                None
            };

            let mut msg_ids: HashSet<&str> = HashSet::new();
            let mut extra_ids: HashSet<&str> = HashSet::new();
            for r in chosen {
                if r.kind == "message" {
                    msg_ids.insert(r.id.as_str());
                } else {
                    extra_ids.insert(r.id.as_str());
                }
            }

            let messages: Vec<Message> = s
                .messages
                .get(session)
                .into_iter()
                .flat_map(|msgs| msgs.iter())
                .filter(|m| msg_ids.contains(m.message.id.as_str()))
                .map(|m| m.message.clone())
                .collect();

            let events: Vec<Event> = s
                .aggregate_events(session)
                .filter(|ev| {
                    extra_ids.contains(ev.id.as_str())
                        || (matches!(ev.kind.as_str(), "step.finished" | "step.failed")
                            && ev.data["message_id"]
                                .as_str()
                                .is_some_and(|mid| msg_ids.contains(mid)))
                })
                .cloned()
                .collect();

            Ok(Some(MessagePage {
                messages,
                events,
                next,
            }))
        })
    }

    /// The `mtime` each file had when this session's newest read, write, edit
    /// or change reminder of it saw it.
    pub fn stamps(&self, session: &str) -> Result<BTreeMap<PathBuf, u64>> {
        self.with_state(|s| Ok(s.files.get(session).cloned().unwrap_or_default()))
    }

    /// The newest `limit` tool parts since the session's latest compaction,
    /// oldest first, each with the stream position of its message.
    pub fn recent_tools(&self, session: &str, limit: usize) -> Result<Vec<(i64, Value)>> {
        self.with_state(|s| {
            if limit == 0 {
                return Ok(Vec::new());
            }
            let boundary = s
                .aggregate_events(session)
                .rev()
                .find(|ev| ev.kind == kind::SESSION_COMPACTED)
                .map_or(-1, |ev| ev.stream_seq);
            let mut out = Vec::new();
            if let Some(msgs) = s.messages.get(session) {
                'outer: for m in msgs.iter().rev() {
                    if m.ord <= boundary {
                        break;
                    }
                    for p in m.message.parts.iter().rev() {
                        if p.kind == "tool" {
                            out.push((m.ord, p.data.clone()));
                            if out.len() == limit {
                                break 'outer;
                            }
                        }
                    }
                }
            }
            out.reverse();
            Ok(out)
        })
    }

    /// The assistant messages of the session up to and including the one at
    /// stream position `ord`: the model calls it had made by then.
    pub fn steps_through(&self, session: &str, ord: i64) -> Result<usize> {
        self.with_state(|s| {
            Ok(s.messages.get(session).map_or(0, |msgs| {
                msgs.iter()
                    .filter(|m| m.ord <= ord && m.message.role == "assistant")
                    .count()
            }))
        })
    }

    /// The answer of the turn that ends the session: the first text part of
    /// the newest assistant message with text, joined to the messages it
    /// continues after an output cut, in order.
    pub fn final_text(&self, session: &str) -> Result<Option<String>> {
        self.with_state(|s| {
            let mut chunks: Vec<String> = Vec::new();
            let mut linked = false;
            if let Some(msgs) = s.messages.get(session) {
                for m in msgs.iter().rev() {
                    let msg = &m.message;
                    if msg.role == "assistant" {
                        let text = msg.parts.iter().find_map(|p| {
                            (p.kind == "text")
                                .then(|| p.data["text"].as_str().map(str::to_owned))
                                .flatten()
                        });
                        match text {
                            Some(text) if chunks.is_empty() || linked => {
                                chunks.push(text);
                                linked = false;
                            }
                            None if chunks.is_empty() => {}
                            _ => break,
                        }
                    } else if msg.role == "user" && !is_truthy(&msg.data["synthetic"]) {
                        if msg.data["request_id"].is_string() {
                            break;
                        }
                        let is_continue = msg
                            .parts
                            .iter()
                            .any(|p| p.id == "text" && is_truthy(&p.data["synthetic"]));
                        if is_continue && !chunks.is_empty() && !linked {
                            linked = true;
                        }
                    }
                }
            }
            chunks.reverse();
            Ok((!chunks.is_empty()).then(|| chunks.concat()))
        })
    }

    /// `(tool, pattern)` allow grants kept for any of `scopes`.
    pub fn grants(&self, scopes: &[&str]) -> Result<Vec<(String, String)>> {
        self.with_state(|s| {
            let mut out = Vec::new();
            for scope in scopes {
                if let Some(set) = s.grants.get(*scope) {
                    out.extend(set.iter().cloned());
                }
            }
            Ok(out)
        })
    }

    pub fn legacy_sessions_without_model(&self) -> Result<Vec<String>> {
        self.with_state(|s| {
            let mut out = Vec::new();
            for session in s.sessions.values() {
                if session.model.is_some() {
                    continue;
                }
                let legacy = s
                    .aggregate_events(&session.id)
                    .find(|ev| ev.aggregate_seq == 0)
                    .is_some_and(|ev| {
                        ev.kind == kind::SESSION_CREATED && ev.data["model_scoped"].is_null()
                    });
                if legacy {
                    out.push(session.id.clone());
                }
            }
            Ok(out)
        })
    }

    pub fn model_selection(&self) -> Result<Option<Event>> {
        self.with_state(|s| Ok(s.aggregate_events("settings:model").last().cloned()))
    }

    pub fn aggregate(&self, id: &str) -> Result<Vec<Event>> {
        self.with_state(|s| Ok(s.aggregate_events(id).cloned().collect()))
    }

    pub fn aggregate_of(&self, id: &str, kinds: &[&str]) -> Result<Vec<Event>> {
        self.with_state(|s| {
            Ok(s.aggregate_events(id)
                .filter(|ev| kinds.contains(&ev.kind.as_str()))
                .cloned()
                .collect())
        })
    }

    /// `(session, request id)` for every message created for a request.
    pub fn message_requests(&self) -> Result<Vec<(String, String)>> {
        self.with_state(|s| {
            let mut out = Vec::new();
            for (sid, msgs) in &s.messages {
                for m in msgs {
                    if let Some(rid) = m.message.data["request_id"].as_str() {
                        out.push((sid.clone(), rid.to_owned()));
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn events_with(&self, kind: &str) -> Result<Vec<Event>> {
        self.with_state(|s| Ok(s.kind_events(kind).cloned().collect()))
    }

    /// Events of `kind` whose JSON `path` holds the string `val`, oldest first.
    pub fn events_where(&self, kind: &str, path: &str, val: &str) -> Result<Vec<Event>> {
        self.with_state(|s| {
            Ok(s.kind_events(kind)
                .filter(|ev| json_path(&ev.data, path).and_then(Value::as_str) == Some(val))
                .cloned()
                .collect())
        })
    }

    /// The newest `limit` events of `kind` on live sessions, newest first.
    pub fn latest_with(&self, kind: &str, limit: usize) -> Result<Vec<Event>> {
        self.with_state(|s| {
            Ok(s.kind_events(kind)
                .rev()
                .filter(|ev| s.sessions.contains_key(&ev.aggregate_id))
                .take(limit)
                .cloned()
                .collect())
        })
    }

    /// Whether an event with this id exists.
    pub fn has(&self, id: &str) -> Result<bool> {
        self.with_state(|s| Ok(s.event_ids.contains(id)))
    }

    /// The aggregates that have at least one event of `kind`.
    pub fn aggregates_with(&self, kind: &str) -> Result<Vec<String>> {
        self.with_state(|s| {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for ev in s.kind_events(kind) {
                if seen.insert(ev.aggregate_id.as_str()) {
                    out.push(ev.aggregate_id.clone());
                }
            }
            Ok(out)
        })
    }

    /// The aggregate of an event whose id is `{prefix}{aggregate}{suffix}`.
    pub fn owner(&self, prefix: &str, suffix: &str) -> Result<Option<String>> {
        self.with_state(|s| {
            Ok(s.events.iter().find_map(|ev| {
                let mid = ev.id.strip_prefix(prefix)?.strip_suffix(suffix)?;
                (mid == ev.aggregate_id).then(|| ev.aggregate_id.clone())
            }))
        })
    }

    /// Durable events after `cursor`, or a reset when the cursor is below the
    /// retention floor or ahead of this store's head.
    pub fn events_after(&self, cursor: i64, limit: usize) -> Result<Tail> {
        self.with_state(|s| {
            if cursor < s.floor || cursor > s.head {
                return Ok(Tail::Reset {
                    floor: s.floor,
                    head: s.head,
                });
            }
            let pos = s.events.partition_point(|ev| ev.stream_seq <= cursor);
            let evs = s.events[pos..].iter().take(limit).cloned().collect();
            Ok(Tail::Events(evs))
        })
    }
}

fn load_messages(s: &State, session_id: &str, after: i64) -> Vec<Message> {
    s.messages
        .get(session_id)
        .into_iter()
        .flat_map(|msgs| msgs.iter())
        .filter(|m| m.ord > after)
        .map(|m| m.message.clone())
        .collect()
}

pub(crate) fn is_truthy(v: &Value) -> bool {
    v == &Value::Bool(true) || v.as_i64() == Some(1)
}

fn is_promoted_user(m: &Message) -> bool {
    m.role == "user"
        && m.data["request_id"].is_string()
        && !is_truthy(&m.data["synthetic"])
        && !is_truthy(&m.data["denied"])
}

fn primary_text(m: &Message) -> Option<&str> {
    m.parts
        .iter()
        .find(|p| p.id == "text" && p.kind == "text")
        .and_then(|p| p.data["text"].as_str())
}

fn take_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn json_path<'a>(mut val: &'a Value, path: &str) -> Option<&'a Value> {
    let rest = path.strip_prefix('$').unwrap_or(path);
    if rest.is_empty() {
        return Some(val);
    }
    let rest = rest.strip_prefix('.').unwrap_or(rest);
    for seg in rest.split('.') {
        val = val.get(seg)?;
    }
    Some(val)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
