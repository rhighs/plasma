use std::collections::Bound::{Excluded, Unbounded};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod input;
mod project;

pub mod kind {
    pub const MODEL_SELECTED: &str = "model.selected";
    pub const SESSION_CREATED: &str = "session.created";
    pub const SESSION_UPDATED: &str = "session.updated";
    pub const SESSION_DELETED: &str = "session.deleted";
    pub const MESSAGE_CREATED: &str = "message.created";
    pub const MESSAGE_PART_UPDATED: &str = "message.part.updated";
    pub const SESSION_COMPACTED: &str = "session.compacted";
}

pub const LEGACY_RESUMED_TASK: &str = "resumed";

const STORE_DIR: &str = "store";
const SESSIONS_DIR: &str = "sessions";
const INDEX_FILE: &str = "index.json";
const JOURNAL_FILE: &str = "index.log";
const JOURNAL_COMPACT_BYTES: u64 = 1 << 20;
const META_FILE: &str = "meta.jsonl";
const WRITE_LOCK: &str = ".write.lock";
const UNCLEAN: u64 = 1;
const LEGACY_SQLITE: &str = "kernel.db";
const INDEX_VERSION: u32 = 2;
const LOCK_WAIT: Duration = Duration::from_secs(5);

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Locked(PathBuf),
    Duplicate(String),
    Io(std::io::Error),
    Json(serde_json::Error),
    Damaged(PathBuf, serde_json::Error),
    LegacySqlite(PathBuf),
}

impl Error {
    fn in_file(self, path: &Path) -> Self {
        match self {
            Self::Json(e) => Self::Damaged(path.to_owned(), e),
            err => err,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked(p) => write!(f, "store locked by another process: {}", p.display()),
            Self::Duplicate(id) => write!(f, "duplicate event id {id}"),
            Self::LegacySqlite(path) => write!(
                f,
                "found legacy SQLite history at {} but no current Plasma store; this version cannot migrate it. Preserve the file and open it with the Plasma version that created it; do not initialize a new store in this data directory.",
                path.display()
            ),
            Self::Io(e) => e.fmt(f),
            Self::Json(e) => e.fmt(f),
            Self::Damaged(path, e) => write!(f, "{} is damaged: {e}", path.display()),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Locked(_) | Self::Duplicate(_) | Self::LegacySqlite(_) => None,
            Self::Io(e) => Some(e),
            Self::Json(e) | Self::Damaged(_, e) => Some(e),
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    pub updated: i64,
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
    pub(crate) public_id: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRecovery {
    #[serde(default)]
    pub has_pending_queue: bool,
    #[serde(default)]
    pub has_open_tasks: bool,
    #[serde(default)]
    pub has_unnotified_tasks: bool,
    #[serde(default)]
    pub has_pending_inputs: bool,
    #[serde(default)]
    pub last_turn_restarted: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct DiskIndex {
    #[serde(default)]
    version: u32,
    head: i64,
    floor: i64,
    sessions: HashMap<String, Session>,
    #[serde(default)]
    recovery: HashMap<String, SessionRecovery>,
    #[serde(default)]
    agg_kinds: HashMap<String, BTreeSet<String>>,
    #[serde(default)]
    agg_max_seq: HashMap<String, i64>,
    #[serde(default)]
    file_sizes: HashMap<String, u64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct JournalEntry {
    head: i64,
    floor: i64,
    #[serde(default)]
    aggs: Vec<String>,
    #[serde(default)]
    deleted: Vec<String>,
    #[serde(default)]
    sessions: HashMap<String, Session>,
    #[serde(default)]
    recovery: HashMap<String, SessionRecovery>,
    #[serde(default)]
    agg_kinds: HashMap<String, BTreeSet<String>>,
    #[serde(default)]
    agg_max_seq: HashMap<String, i64>,
    #[serde(default)]
    file_sizes: HashMap<String, u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    ino: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let m = fs::metadata(path).ok()?;
    Some(FileStamp {
        len: m.len(),
        modified: m.modified().ok(),
        ino: file_ino(&m),
    })
}

#[cfg(unix)]
fn file_ino(m: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(m)
}

#[cfg(not(unix))]
fn file_ino(_: &fs::Metadata) -> u64 {
    0
}

#[derive(Debug)]
pub(crate) struct State {
    pub(crate) store_dir: PathBuf,
    pub(crate) index_version: u32,
    index_stamp: Option<FileStamp>,
    index_replaced: bool,
    index_head: i64,
    journal_offset: u64,
    pub(crate) head: i64,
    pub(crate) floor: i64,
    pub(crate) meta_offset: u64,
    pub(crate) loaded_all: bool,
    pub(crate) loaded_aggs: HashSet<String>,
    pub(crate) file_offsets: HashMap<String, u64>,
    pub(crate) indexed_sizes: HashMap<String, u64>,
    pub(crate) agg_kinds: HashMap<String, BTreeSet<String>>,
    pub(crate) agg_max_seq: HashMap<String, i64>,
    pub(crate) loaded_agg_max_seq: HashMap<String, i64>,
    pub(crate) events: Vec<Option<Event>>,
    pub(crate) events_by_seq: BTreeMap<i64, usize>,
    pub(crate) event_ids: HashMap<String, HashSet<String>>,
    pub(crate) aggregate_seqs: HashMap<String, i64>,
    pub(crate) by_aggregate: HashMap<String, Vec<usize>>,
    pub(crate) by_kind: HashMap<String, Vec<usize>>,
    pub(crate) sessions: HashMap<String, Session>,
    pub(crate) recovery: HashMap<String, SessionRecovery>,
    pub(crate) recovery_trackers: HashMap<String, project::SessionTracker>,
    pub(crate) messages: HashMap<String, Vec<StoredMessage>>,
    pub(crate) msg_index: HashMap<String, HashMap<String, usize>>,
    pub(crate) orphan_parts: HashMap<String, HashMap<String, Vec<Part>>>,
    pub(crate) transcript: HashMap<String, Vec<TranscriptRow>>,
    pub(crate) files: HashMap<String, BTreeMap<PathBuf, u64>>,
    warnings: Vec<String>,
}

impl State {
    fn new(store_dir: PathBuf) -> Self {
        Self {
            store_dir,
            index_version: 0,
            index_stamp: None,
            index_replaced: false,
            index_head: 0,
            journal_offset: 0,
            head: 0,
            floor: 0,
            meta_offset: 0,
            loaded_all: false,
            loaded_aggs: HashSet::new(),
            file_offsets: HashMap::new(),
            indexed_sizes: HashMap::new(),
            agg_kinds: HashMap::new(),
            agg_max_seq: HashMap::new(),
            loaded_agg_max_seq: HashMap::new(),
            events: Vec::new(),
            events_by_seq: BTreeMap::new(),
            event_ids: HashMap::new(),
            aggregate_seqs: HashMap::new(),
            by_aggregate: HashMap::new(),
            by_kind: HashMap::new(),
            sessions: HashMap::new(),
            recovery: HashMap::new(),
            recovery_trackers: HashMap::new(),
            messages: HashMap::new(),
            msg_index: HashMap::new(),
            orphan_parts: HashMap::new(),
            transcript: HashMap::new(),
            files: HashMap::new(),
            warnings: Vec::new(),
        }
    }

    fn reset(&mut self) {
        let warnings = std::mem::take(&mut self.warnings);
        *self = Self::new(self.store_dir.clone());
        self.warnings = warnings;
    }

    fn warn(&mut self, msg: String) {
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }

    fn has_event(&self, agg: &str, id: &str) -> bool {
        self.event_ids.get(agg).is_some_and(|ids| ids.contains(id))
    }

    pub(crate) fn push_event(&mut self, ev: Event) -> Result<()> {
        if self.has_event(&ev.aggregate_id, &ev.id) {
            return Ok(());
        }
        project::apply(self, &ev)?;

        let idx = self.events.len();
        self.head = self.head.max(ev.stream_seq);
        self.event_ids
            .entry(ev.aggregate_id.clone())
            .or_default()
            .insert(ev.id.clone());
        let entry = self
            .aggregate_seqs
            .entry(ev.aggregate_id.clone())
            .or_insert(-1);
        *entry = (*entry).max(ev.aggregate_seq);
        self.agg_kinds
            .entry(ev.aggregate_id.clone())
            .or_default()
            .insert(ev.kind.clone());
        let max_seq = self.agg_max_seq.entry(ev.aggregate_id.clone()).or_insert(0);
        *max_seq = (*max_seq).max(ev.stream_seq);
        let loaded_seq = self
            .loaded_agg_max_seq
            .entry(ev.aggregate_id.clone())
            .or_insert(0);
        *loaded_seq = (*loaded_seq).max(ev.stream_seq);

        self.events_by_seq.insert(ev.stream_seq, idx);
        let agg_list = self
            .by_aggregate
            .entry(ev.aggregate_id.clone())
            .or_default();
        if agg_list.last().is_some_and(|&last| {
            self.events[last]
                .as_ref()
                .is_some_and(|e| e.aggregate_seq > ev.aggregate_seq)
        }) {
            let pos = agg_list.partition_point(|&i| {
                self.events[i]
                    .as_ref()
                    .is_some_and(|e| e.aggregate_seq < ev.aggregate_seq)
            });
            agg_list.insert(pos, idx);
        } else {
            agg_list.push(idx);
        }

        let kind_list = self.by_kind.entry(ev.kind.clone()).or_default();
        if kind_list.last().is_some_and(|&last| {
            self.events[last]
                .as_ref()
                .is_some_and(|e| e.stream_seq > ev.stream_seq)
        }) {
            let pos = kind_list.partition_point(|&i| {
                self.events[i]
                    .as_ref()
                    .is_some_and(|e| e.stream_seq < ev.stream_seq)
            });
            kind_list.insert(pos, idx);
        } else {
            kind_list.push(idx);
        }

        self.events.push(Some(ev));
        Ok(())
    }

    fn rebuild(&mut self) -> Result<()> {
        self.ensure_all_loaded()?;
        self.sessions.clear();
        self.recovery.clear();
        self.recovery_trackers.clear();
        self.messages.clear();
        self.msg_index.clear();
        self.orphan_parts.clear();
        self.transcript.clear();
        self.files.clear();
        let order: Vec<usize> = self.events_by_seq.values().copied().collect();
        let events = std::mem::take(&mut self.events);
        let res = (|| -> Result<()> {
            for idx in order {
                if let Some(ev) = &events[idx] {
                    project::apply(self, ev)?;
                }
            }
            Ok(())
        })();
        self.events = events;
        if res.is_ok() {
            self.index_version = INDEX_VERSION;
        }
        res
    }

    fn disk_index(&self) -> DiskIndex {
        DiskIndex {
            version: INDEX_VERSION,
            head: self.head,
            floor: self.floor,
            sessions: self.sessions.clone(),
            recovery: self.recovery.clone(),
            agg_kinds: self.agg_kinds.clone(),
            agg_max_seq: self.agg_max_seq.clone(),
            file_sizes: self.indexed_sizes.clone(),
        }
    }

    pub(crate) fn evict_session_projections(&mut self, sid: &str) {
        self.messages.remove(sid);
        self.msg_index.remove(sid);
        self.orphan_parts.remove(sid);
        self.transcript.remove(sid);
        self.sessions.remove(sid);
        self.recovery.remove(sid);
        self.recovery_trackers.remove(sid);
        self.files.remove(sid);
    }

    fn prune_kind_indices(&mut self, indices: &[usize]) {
        if indices.is_empty() {
            return;
        }
        let dead: HashSet<usize> = indices.iter().copied().collect();
        for list in self.by_kind.values_mut() {
            list.retain(|idx| !dead.contains(idx));
        }
        self.by_kind.retain(|_, list| !list.is_empty());
    }

    fn evict_session(&mut self, sid: &str) {
        self.evict_session_projections(sid);
        self.agg_kinds.remove(sid);
        self.agg_max_seq.remove(sid);
        self.loaded_aggs.remove(sid);
        self.loaded_agg_max_seq.remove(sid);
        self.file_offsets.remove(sid);
        self.indexed_sizes.remove(sid);
        self.aggregate_seqs.remove(sid);
        self.event_ids.remove(sid);
        if let Some(indices) = self.by_aggregate.remove(sid) {
            for &idx in &indices {
                if let Some(ev) = self.events[idx].take() {
                    self.events_by_seq.remove(&ev.stream_seq);
                }
            }
            self.prune_kind_indices(&indices);
        }
    }

    fn apply_index(&mut self, idx: DiskIndex) {
        self.index_version = idx.version;
        self.head = self.head.max(idx.head);
        self.floor = self.floor.max(idx.floor);
        let removed: Vec<String> = self
            .sessions
            .keys()
            .filter(|sid| !idx.sessions.contains_key(*sid))
            .cloned()
            .collect();
        for sid in &removed {
            self.evict_session(sid);
        }
        self.agg_kinds
            .retain(|agg, _| is_meta_aggregate(agg) || idx.agg_kinds.contains_key(agg));
        self.agg_max_seq
            .retain(|agg, _| is_meta_aggregate(agg) || idx.agg_max_seq.contains_key(agg));
        self.sessions = idx.sessions;
        self.recovery = idx.recovery;
        self.indexed_sizes = idx.file_sizes;
        for (agg, kinds) in idx.agg_kinds {
            self.agg_kinds.entry(agg).or_default().extend(kinds);
        }
        for (agg, seq) in idx.agg_max_seq {
            self.merge_agg_max_seq(agg, seq);
        }
    }

    fn merge_agg_max_seq(&mut self, agg: String, seq: i64) {
        if !is_meta_aggregate(&agg) {
            let loaded_seq = self.loaded_agg_max_seq.get(&agg).copied().unwrap_or(0);
            if seq > loaded_seq {
                self.loaded_aggs.remove(&agg);
            }
            if !self.loaded_aggs.contains(&agg) {
                self.loaded_all = false;
            }
        }
        let entry = self.agg_max_seq.entry(agg).or_insert(0);
        *entry = (*entry).max(seq);
    }

    fn apply_journal(&mut self, mut e: JournalEntry) {
        self.head = self.head.max(e.head);
        self.floor = self.floor.max(e.floor);
        for sid in &e.deleted {
            self.evict_session(sid);
        }
        for agg in e.aggs {
            match e.sessions.remove(&agg) {
                Some(s) => self.sessions.insert(agg.clone(), s),
                None => self.sessions.remove(&agg),
            };
            match e.recovery.remove(&agg) {
                Some(r) => self.recovery.insert(agg.clone(), r),
                None => self.recovery.remove(&agg),
            };
            match e.file_sizes.remove(&agg) {
                Some(len) => self.indexed_sizes.insert(agg.clone(), len),
                None => self.indexed_sizes.remove(&agg),
            };
            if let Some(kinds) = e.agg_kinds.remove(&agg) {
                self.agg_kinds.entry(agg.clone()).or_default().extend(kinds);
            }
            if let Some(seq) = e.agg_max_seq.remove(&agg) {
                self.merge_agg_max_seq(agg, seq);
            }
        }
    }

    fn journal_entry(&self, aggs: &HashSet<String>, deleted: &[String]) -> JournalEntry {
        let mut e = JournalEntry {
            head: self.head,
            floor: self.floor,
            deleted: deleted.to_vec(),
            ..JournalEntry::default()
        };
        for agg in aggs.iter().filter(|a| !deleted.contains(a)) {
            e.aggs.push(agg.clone());
            if let Some(s) = self.sessions.get(agg) {
                e.sessions.insert(agg.clone(), s.clone());
            }
            if let Some(r) = self.recovery.get(agg) {
                e.recovery.insert(agg.clone(), *r);
            }
            if let Some(kinds) = self.agg_kinds.get(agg) {
                e.agg_kinds.insert(agg.clone(), kinds.clone());
            }
            if let Some(seq) = self.agg_max_seq.get(agg) {
                e.agg_max_seq.insert(agg.clone(), *seq);
            }
            if let Some(len) = self.indexed_sizes.get(agg) {
                e.file_sizes.insert(agg.clone(), *len);
            }
        }
        e
    }

    fn sync_index(&mut self, truncate_partial: bool) -> Result<()> {
        match self.sync_catalog(truncate_partial) {
            Err(err @ Error::Damaged(..)) => {
                self.warn(format!("rebuilt the session index: {err}"));
                self.load_without_catalog()?;
            }
            res => res?,
        }
        self.sync_meta(false)
    }

    fn sync_catalog(&mut self, truncate_partial: bool) -> Result<()> {
        let path = self.store_dir.join(INDEX_FILE);
        let stamp = file_stamp(&path);
        if stamp != self.index_stamp || self.file_len(JOURNAL_FILE) < self.journal_offset {
            self.index_stamp = stamp;
            self.index_replaced = true;
            self.index_head = 0;
            self.journal_offset = 0;
            if path.is_file() {
                let raw = fs::read(&path)?;
                if !raw.iter().all(u8::is_ascii_whitespace) {
                    let idx: DiskIndex = serde_json::from_slice(&raw)
                        .map_err(|e| Error::Damaged(path.clone(), e))?;
                    self.index_head = idx.head;
                    self.apply_index(idx);
                }
            }
        }
        self.sync_journal(truncate_partial)
    }

    fn load_without_catalog(&mut self) -> Result<()> {
        self.reset();
        let stamp = file_stamp(&self.store_dir.join(INDEX_FILE));
        let journal_len = self.file_len(JOURNAL_FILE);
        self.ensure_all_loaded()?;
        self.index_stamp = stamp;
        self.journal_offset = journal_len;
        Ok(())
    }

    fn file_len(&self, name: &str) -> u64 {
        fs::metadata(self.store_dir.join(name)).map_or(0, |m| m.len())
    }

    fn disk_changed(&self) -> bool {
        file_stamp(&self.store_dir.join(INDEX_FILE)) != self.index_stamp
            || self.file_len(JOURNAL_FILE) != self.journal_offset
            || self.file_len(META_FILE) > self.meta_offset
    }

    fn sync_journal(&mut self, truncate_partial: bool) -> Result<()> {
        let path = self.store_dir.join(JOURNAL_FILE);
        if !path.is_file() {
            return Ok(());
        }
        let file = File::open(&path)?;
        if file.metadata()?.len() <= self.journal_offset {
            return Ok(());
        }
        let mut reader = BufReader::new(&file);
        reader.seek(SeekFrom::Start(self.journal_offset))?;
        let mut pos = self.journal_offset;
        let mut raw = Vec::new();
        loop {
            raw.clear();
            let n = reader.read_until(b'\n', &mut raw)?;
            if n == 0 {
                break;
            }
            if !raw.ends_with(b"\n") {
                if truncate_partial {
                    OpenOptions::new().write(true).open(&path)?.set_len(pos)?;
                }
                break;
            }
            let entry: JournalEntry =
                serde_json::from_slice(&raw).map_err(|e| Error::Damaged(path.clone(), e))?;
            if entry.head > self.index_head {
                self.apply_journal(entry);
            }
            pos += n as u64;
        }
        self.journal_offset = pos;
        Ok(())
    }

    fn append_journal(&mut self, entry: &JournalEntry) -> Result<()> {
        let path = self.store_dir.join(JOURNAL_FILE);
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        append_bytes(&path, &line)?;
        self.journal_offset = fs::metadata(&path)?.len();
        if self.journal_offset > JOURNAL_COMPACT_BYTES
            && let Err(err) = self.compact()
        {
            self.warn_unsaved_index(&err);
        }
        Ok(())
    }

    fn warn_unsaved_index(&mut self, err: &Error) {
        self.warn(format!(
            "could not save the session index in {}: {err}",
            self.store_dir.display()
        ));
    }

    fn finish_write(&mut self, lock: &File, saved: Result<()>) {
        let marker = match saved {
            Ok(()) => 0,
            Err(err) => {
                self.warn_unsaved_index(&err);
                UNCLEAN
            }
        };
        let _ = lock.set_len(marker);
    }

    fn compact(&mut self) -> Result<()> {
        write_index_atomic(&self.store_dir, &self.disk_index())?;
        let path = self.store_dir.join(JOURNAL_FILE);
        if path.is_file() {
            OpenOptions::new().write(true).open(&path)?.set_len(0)?;
        }
        self.index_stamp = file_stamp(&self.store_dir.join(INDEX_FILE));
        self.index_head = self.head;
        self.journal_offset = 0;
        Ok(())
    }

    fn sync_meta(&mut self, truncate_partial: bool) -> Result<()> {
        let path = self.store_dir.join(META_FILE);
        if !path.is_file() {
            return Ok(());
        }
        let mut file = if truncate_partial {
            OpenOptions::new().read(true).write(true).open(&path)?
        } else {
            File::open(&path)?
        };
        let new_offset =
            load_file_lines(&mut file, &path, self.meta_offset, self, truncate_partial)?;
        self.meta_offset = new_offset;
        Ok(())
    }

    fn sync_aggregate(&mut self, agg: &str, truncate_partial: bool) -> Result<()> {
        if is_meta_aggregate(agg) {
            return self.sync_meta(truncate_partial);
        }
        let path = session_file_path(&self.store_dir, agg);
        if !path.is_file() {
            self.loaded_aggs.insert(agg.to_owned());
            return Ok(());
        }
        let offset = self.file_offsets.get(agg).copied().unwrap_or(0);
        let mut file = if truncate_partial {
            OpenOptions::new().read(true).write(true).open(&path)?
        } else {
            File::open(&path)?
        };
        let len = file.metadata()?.len();
        if len < offset {
            self.reset_from_disk()?;
            return self.sync_aggregate(agg, truncate_partial);
        }
        if len > offset {
            let loaded = load_file_lines(&mut file, &path, offset, self, truncate_partial);
            if matches!(loaded, Err(Error::Damaged(..))) {
                self.evict_session(agg);
            }
            let new_offset = loaded?;
            self.file_offsets.insert(agg.to_owned(), new_offset);
            self.indexed_sizes.insert(agg.to_owned(), new_offset);
        } else {
            self.indexed_sizes.insert(agg.to_owned(), len);
        }
        self.loaded_aggs.insert(agg.to_owned());
        Ok(())
    }

    fn load_or_skip(&mut self, agg: &str, truncate_partial: bool) -> Result<bool> {
        match self.sync_aggregate(agg, truncate_partial) {
            Err(err @ Error::Damaged(..)) => {
                self.warn(format!("skipped session {agg}: {err}"));
                Ok(false)
            }
            res => res.map(|()| true),
        }
    }

    fn reconcile_unindexed_sessions(&mut self, truncate_partial: bool) -> Result<bool> {
        let mut reconciled = false;
        let meta_before = self.meta_offset;
        self.sync_meta(truncate_partial)?;
        if self.meta_offset != meta_before {
            reconciled = true;
        }
        let sessions_dir = self.store_dir.join(SESSIONS_DIR);
        let mut on_disk: HashMap<String, u64> = HashMap::new();
        if sessions_dir.is_dir() {
            for entry in fs::read_dir(&sessions_dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("jsonl")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && let Some(agg) = decode_aggregate(stem)
                {
                    let len = entry.metadata()?.len();
                    on_disk.insert(agg, len);
                }
            }
        }
        let mut stale: Vec<String> = on_disk
            .iter()
            .filter(|(agg, len)| self.indexed_sizes.get(*agg) != Some(*len))
            .map(|(agg, _)| agg.clone())
            .collect();
        stale.sort();
        for agg in stale {
            let listed = self.indexed_sizes.contains_key(&agg);
            reconciled |= self.load_or_skip(&agg, truncate_partial)? || listed;
        }
        let missing: Vec<String> = self
            .indexed_sizes
            .keys()
            .filter(|agg| !on_disk.contains_key(*agg))
            .cloned()
            .collect();
        for agg in missing {
            self.evict_session(&agg);
            reconciled = true;
        }
        self.index_replaced = false;
        Ok(reconciled)
    }

    fn ensure_aggregate(&mut self, agg: &str) -> Result<()> {
        if is_meta_aggregate(agg) || self.loaded_aggs.contains(agg) {
            return Ok(());
        }
        self.sync_aggregate(agg, false)
    }

    fn scan_unloaded(&self, agg: &str, kinds: &[&str]) -> Result<Vec<Event>> {
        if is_meta_aggregate(agg) || self.loaded_aggs.contains(agg) {
            return Ok(Vec::new());
        }
        let path = session_file_path(&self.store_dir, agg);
        let mut file = match File::open(&path) {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
        };
        let offset = self.file_offsets.get(agg).copied().unwrap_or(0);
        let from = if file.metadata()?.len() < offset {
            0
        } else {
            offset
        };
        file.seek(SeekFrom::Start(from))?;
        let needles: Vec<String> = kinds.iter().map(|k| format!("\"{k}\"")).collect();
        let mut reader = BufReader::new(file);
        let mut raw = Vec::new();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        loop {
            raw.clear();
            if reader.read_until(b'\n', &mut raw)? == 0 || !raw.ends_with(b"\n") {
                break;
            }
            let line = String::from_utf8_lossy(&raw);
            if !needles.iter().any(|n| line.contains(n.as_str())) {
                continue;
            }
            let ev: Event =
                serde_json::from_slice(&raw).map_err(|e| Error::Damaged(path.clone(), e))?;
            if kinds.contains(&ev.kind.as_str())
                && !self.has_event(agg, &ev.id)
                && seen.insert(ev.id.clone())
            {
                out.push(ev);
            }
        }
        Ok(out)
    }

    fn ensure_kind(&mut self, kind: &str) -> Result<()> {
        if self.loaded_all {
            return Ok(());
        }
        let aggs: Vec<String> = self
            .agg_kinds
            .iter()
            .filter(|(agg, kinds)| !self.loaded_aggs.contains(*agg) && kinds.contains(kind))
            .map(|(agg, _)| agg.clone())
            .collect();
        for agg in aggs {
            self.load_or_skip(&agg, false)?;
        }
        Ok(())
    }

    fn ensure_after(&mut self, cursor: i64) -> Result<()> {
        if self.loaded_all {
            return Ok(());
        }
        let aggs: Vec<String> = self
            .agg_max_seq
            .iter()
            .filter(|(agg, seq)| !self.loaded_aggs.contains(*agg) && **seq > cursor)
            .map(|(agg, _)| agg.clone())
            .collect();
        for agg in aggs {
            self.load_or_skip(&agg, false)?;
        }
        Ok(())
    }

    fn ensure_all_loaded(&mut self) -> Result<()> {
        self.ensure_all_loaded_with_truncate(false)
    }

    fn ensure_all_loaded_with_truncate(&mut self, truncate_partial: bool) -> Result<()> {
        if self.loaded_all {
            return Ok(());
        }
        self.sync_meta(truncate_partial)?;
        let sessions_dir = self.store_dir.join(SESSIONS_DIR);
        if sessions_dir.is_dir() {
            let mut files = Vec::new();
            for entry in fs::read_dir(&sessions_dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("jsonl")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && let Some(agg) = decode_aggregate(stem)
                {
                    files.push(agg);
                }
            }
            files.sort();
            for agg in files {
                if !self.loaded_aggs.contains(&agg) {
                    self.load_or_skip(&agg, truncate_partial)?;
                }
            }
        }
        self.loaded_all = true;
        Ok(())
    }

    fn sync_all_from_disk(&mut self) -> Result<()> {
        self.sync_index(false)?;
        if self.index_version < INDEX_VERSION && !self.loaded_all {
            self.ensure_all_loaded()?;
            self.index_version = INDEX_VERSION;
            return Ok(());
        }
        let loaded: Vec<String> = self.loaded_aggs.iter().cloned().collect();
        for agg in loaded {
            self.load_or_skip(&agg, false)?;
        }
        if self.loaded_all {
            self.loaded_all = false;
            self.ensure_all_loaded()?;
        }
        Ok(())
    }

    fn loaded_sessions_count(&self) -> usize {
        self.loaded_aggs
            .iter()
            .filter(|id| self.sessions.contains_key(*id))
            .count()
    }

    fn reset_from_disk(&mut self) -> Result<()> {
        self.reset();
        self.sync_index(false)?;
        self.reconcile_unindexed_sessions(false)?;
        Ok(())
    }

    pub(crate) fn aggregate_events<'a>(
        &'a self,
        id: &str,
    ) -> impl DoubleEndedIterator<Item = &'a Event> + 'a {
        self.by_aggregate
            .get(id)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|&i| self.events[i].as_ref())
    }

    pub(crate) fn kind_events<'a>(
        &'a self,
        kind: &str,
    ) -> impl DoubleEndedIterator<Item = &'a Event> + 'a {
        self.by_kind
            .get(kind)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|&i| self.events[i].as_ref())
    }
}

pub fn home_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    var("HOME")
        .or_else(|| var("USERPROFILE").filter(|_| cfg!(windows)))
        .map(PathBuf::from)
}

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

#[cfg(target_os = "android")]
fn try_lock(file: &File) -> std::result::Result<(), TryLockError> {
    use rustix::fs::{FlockOperation, flock};
    match flock(file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(()),
        Err(e) if e == rustix::io::Errno::WOULDBLOCK => Err(TryLockError::WouldBlock),
        Err(e) => Err(TryLockError::Error(e.into())),
    }
}

fn acquire_write_lock(store_dir: &Path) -> Result<File> {
    let lock_path = store_dir.join(WRITE_LOCK);
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    let deadline = std::time::Instant::now() + LOCK_WAIT;
    loop {
        match try_lock(&lock) {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(TryLockError::WouldBlock) => return Err(Error::Locked(lock_path)),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

pub fn exists(dir: &Path) -> bool {
    let s = dir.join(STORE_DIR);
    s.join(INDEX_FILE).is_file() || s.join(META_FILE).is_file() || s.join(SESSIONS_DIR).is_dir()
}

pub fn aggregate_path(dir: &Path, aggregate_id: &str) -> PathBuf {
    let store_dir = dir.join(STORE_DIR);
    if is_meta_aggregate(aggregate_id) {
        store_dir.join(META_FILE)
    } else {
        session_file_path(&store_dir, aggregate_id)
    }
}

fn is_meta_aggregate(agg: &str) -> bool {
    agg == "settings:model" || agg.starts_with("project:")
}

fn encode_aggregate(agg: &str) -> String {
    let mut out = String::with_capacity(agg.len());
    for b in agg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    if out.is_empty() {
        format!("%{:02X}", b'_')
    } else if out == "." {
        "%2E".to_owned()
    } else if out == ".." {
        "%2E%2E".to_owned()
    } else {
        out
    }
}

fn decode_aggregate(stem: &str) -> Option<String> {
    let bytes = stem.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let val = u8::from_str_radix(hex, 16).ok()?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn session_file_path(store_dir: &Path, agg: &str) -> PathBuf {
    store_dir
        .join(SESSIONS_DIR)
        .join(format!("{}.jsonl", encode_aggregate(agg)))
}

fn session_lock_path(store_dir: &Path, sid: &str) -> PathBuf {
    store_dir
        .join(SESSIONS_DIR)
        .join(format!("{}.lock", encode_aggregate(sid)))
}

fn task_lock_path(store_dir: &Path, sid: &str) -> PathBuf {
    store_dir
        .join(SESSIONS_DIR)
        .join(format!("{}.tasks.lock", encode_aggregate(sid)))
}

fn claim_lock_file(dir: &Path, path: &Path) -> Result<Option<SessionLock>> {
    let store_dir = dir.join(STORE_DIR);
    let sessions_dir = store_dir.join(SESSIONS_DIR);
    if !sessions_dir.is_dir() {
        private_dir(&sessions_dir)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match try_lock(&file) {
        Ok(()) => Ok(Some(SessionLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

fn is_lock_held(path: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).write(true).open(path) else {
        return false;
    };
    matches!(try_lock(&file), Err(TryLockError::WouldBlock))
}

#[derive(Debug)]
pub struct SessionLock {
    _file: File,
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir)
}

fn append_bytes(path: &Path, buf: &[u8]) -> std::io::Result<()> {
    let mut file = open_private_append(path)?;
    file.write_all(buf)?;
    file.flush()
}

fn roll_back(written: &[(&Path, Option<u64>)]) {
    for (path, prev) in written {
        let _ = match prev {
            Some(len) => OpenOptions::new()
                .write(true)
                .open(path)
                .and_then(|f| f.set_len(*len)),
            None => fs::remove_file(path),
        };
    }
}

fn open_private_append(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

fn write_index_atomic(store_dir: &Path, index: &DiskIndex) -> Result<()> {
    let tmp = store_dir.join(format!(".index.{}.tmp", std::process::id()));
    let data = serde_json::to_vec(index)?;
    let res =
        write_private(&tmp, &data).and_then(|()| fs::rename(&tmp, store_dir.join(INDEX_FILE)));
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(res?)
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(path)?;
    f.write_all(data)?;
    f.flush()
}

fn load_file_lines(
    file: &mut File,
    path: &Path,
    from: u64,
    state: &mut State,
    truncate_partial: bool,
) -> Result<u64> {
    let len = file.metadata()?.len();
    if len <= from {
        return Ok(from.min(len));
    }
    file.seek(SeekFrom::Start(from))?;
    let mut reader = BufReader::new(&*file);
    let mut pos = from;
    let mut raw = Vec::new();
    loop {
        raw.clear();
        let n = reader.read_until(b'\n', &mut raw)?;
        if n == 0 {
            break;
        }
        let complete = raw.ends_with(b"\n");
        if raw.iter().all(u8::is_ascii_whitespace) {
            pos += n as u64;
            continue;
        }
        if !complete {
            if truncate_partial {
                file.set_len(pos)?;
            }
            break;
        }
        serde_json::from_slice(&raw)
            .map_err(Error::from)
            .and_then(|ev| state.push_event(ev))
            .map_err(|err| err.in_file(path))?;
        pos += n as u64;
    }
    Ok(pos)
}

fn reject_sqlite_only_history(dir: &Path) -> Result<()> {
    let sqlite_path = dir.join(LEGACY_SQLITE);
    if sqlite_path.is_file() && !exists(dir) {
        return Err(Error::LegacySqlite(sqlite_path));
    }
    Ok(())
}

#[derive(Debug)]
pub struct Store {
    state: Arc<RwLock<State>>,
    store_dir: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        reject_sqlite_only_history(dir)?;
        private_dir(dir)?;
        let store_dir = dir.join(STORE_DIR);
        private_dir(&store_dir)?;
        private_dir(&store_dir.join(SESSIONS_DIR))?;

        let lock = acquire_write_lock(&store_dir)?;

        let mut state = State::new(store_dir.clone());
        let mut stale = lock.metadata()?.len() > 0;
        if store_dir.join(INDEX_FILE).is_file() {
            state.sync_index(true)?;
            if state.index_version < INDEX_VERSION {
                state.rebuild()?;
                stale = true;
            } else {
                stale |= state.reconcile_unindexed_sessions(true)? || state.journal_offset > 0;
            }
        } else {
            state.ensure_all_loaded()?;
            state.index_version = INDEX_VERSION;
            stale = true;
        }
        if stale {
            let saved = state.compact();
            state.finish_write(&lock, saved);
        }
        Ok(Self {
            state: Arc::new(RwLock::new(state)),
            store_dir,
        })
    }

    pub fn take_warnings(&self) -> Vec<String> {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut state.warnings)
    }

    #[doc(hidden)]
    pub fn loaded_sessions_count(&self) -> usize {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .loaded_sessions_count()
    }

    pub fn reader(&self) -> Result<Reader> {
        Ok(Reader {
            inner: ReaderInner::Shared {
                state: Arc::downgrade(&self.state),
                disk: Arc::new(Mutex::new(State::new(self.store_dir.clone()))),
            },
        })
    }

    pub fn claim_session_at(dir: &Path, sid: &str) -> Result<Option<SessionLock>> {
        let store_dir = dir.join(STORE_DIR);
        claim_lock_file(dir, &session_lock_path(&store_dir, sid))
    }

    pub fn claim_tasks_at(dir: &Path, sid: &str) -> Result<Option<SessionLock>> {
        let store_dir = dir.join(STORE_DIR);
        claim_lock_file(dir, &task_lock_path(&store_dir, sid))
    }

    pub fn is_session_active(&self, sid: &str) -> bool {
        is_lock_held(&session_lock_path(&self.store_dir, sid))
            || is_lock_held(&task_lock_path(&self.store_dir, sid))
    }

    pub fn append(&mut self, evs: Vec<NewEvent>) -> Result<Vec<Event>> {
        if evs.is_empty() {
            return Ok(Vec::new());
        }
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let lock = acquire_write_lock(&self.store_dir)?;

        let mut full = lock.metadata()?.len() > 0;
        state.sync_index(true)?;
        if state.index_version < INDEX_VERSION {
            state.rebuild()?;
            full = true;
        }
        if full || state.index_replaced {
            full |= state.reconcile_unindexed_sessions(true)?;
        }
        if full {
            lock.set_len(UNCLEAN)?;
        }
        let touched_aggs: HashSet<String> = evs.iter().map(|e| e.aggregate_id.clone()).collect();
        for agg in &touched_aggs {
            state.sync_aggregate(agg, true)?;
        }

        let created = now();
        let mut next_stream = state.head;
        let mut batch_ids = HashSet::with_capacity(evs.len());
        let mut agg_seqs: HashMap<String, i64> = HashMap::new();
        let mut prepared = Vec::with_capacity(evs.len());
        let mut per_file: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
        let mut deleted_sessions = Vec::new();

        for ev in evs {
            if state.has_event(&ev.aggregate_id, &ev.id) || !batch_ids.insert(ev.id.clone()) {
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
            if built.kind == kind::SESSION_DELETED {
                deleted_sessions.push(built.aggregate_id.clone());
            }
            let target = if is_meta_aggregate(&built.aggregate_id) {
                self.store_dir.join(META_FILE)
            } else {
                session_file_path(&self.store_dir, &built.aggregate_id)
            };
            let buf = per_file.entry(target).or_default();
            serde_json::to_writer(&mut *buf, &built)?;
            buf.push(b'\n');
            prepared.push(built);
        }

        lock.set_len(UNCLEAN)?;
        let mut written: Vec<(&Path, Option<u64>)> = Vec::with_capacity(per_file.len());
        for (path, buf) in &per_file {
            written.push((path, fs::metadata(path).ok().map(|m| m.len())));
            if let Err(err) = append_bytes(path, buf) {
                roll_back(&written);
                return Err(err.into());
            }
        }

        for agg in &touched_aggs {
            if is_meta_aggregate(agg) {
                if let Ok(m) = fs::metadata(self.store_dir.join(META_FILE)) {
                    state.meta_offset = m.len();
                }
            } else if let Ok(m) = fs::metadata(session_file_path(&self.store_dir, agg)) {
                state.file_offsets.insert(agg.clone(), m.len());
                state.indexed_sizes.insert(agg.clone(), m.len());
            }
        }

        for ev in &prepared {
            state.push_event(ev.clone())?;
        }

        for sid in &deleted_sessions {
            let path = session_file_path(&self.store_dir, sid);
            let _ = fs::remove_file(&path);
            #[cfg(not(unix))]
            {
                let _ = fs::remove_file(session_lock_path(&self.store_dir, sid));
                let _ = fs::remove_file(task_lock_path(&self.store_dir, sid));
            }
            state.file_offsets.remove(sid);
            state.indexed_sizes.remove(sid);
            state.agg_kinds.remove(sid);
            state.agg_max_seq.remove(sid);
            state.loaded_agg_max_seq.remove(sid);
            state.recovery.remove(sid);
            state.recovery_trackers.remove(sid);
        }

        let saved = if full {
            state.compact()
        } else {
            let entry = state.journal_entry(&touched_aggs, &deleted_sessions);
            state.append_journal(&entry)
        };
        state.finish_write(&lock, saved);
        Ok(prepared)
    }

    pub fn rebuild(&mut self) -> Result<()> {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let lock = acquire_write_lock(&self.store_dir)?;
        state.sync_index(true)?;
        state.reconcile_unindexed_sessions(true)?;
        state.rebuild()?;
        state.compact()?;
        lock.set_len(0)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
enum ReaderInner {
    Shared {
        state: Weak<RwLock<State>>,
        disk: Arc<Mutex<State>>,
    },
    Disk(Arc<Mutex<State>>),
}

#[derive(Debug, Clone)]
pub struct Reader {
    inner: ReaderInner,
}

impl Reader {
    pub fn open(dir: &Path) -> Result<Self> {
        Self::open_read_only(dir)
    }

    pub fn open_read_only(dir: &Path) -> Result<Self> {
        reject_sqlite_only_history(dir)?;
        if !exists(dir) {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no store at {}", dir.display()),
            )));
        }
        let store_dir = dir.join(STORE_DIR);
        let mut state = State::new(store_dir.clone());
        if store_dir.join(INDEX_FILE).is_file() {
            state.sync_index(false)?;
            if state.index_version < INDEX_VERSION {
                state.ensure_all_loaded()?;
                state.index_version = INDEX_VERSION;
            }
        } else if store_dir.join(META_FILE).is_file() || store_dir.join(SESSIONS_DIR).is_dir() {
            state.ensure_all_loaded()?;
        }
        Ok(Self {
            inner: ReaderInner::Disk(Arc::new(Mutex::new(state))),
        })
    }

    pub(crate) fn read_with<T>(
        &self,
        needs_load: impl Fn(&State) -> bool,
        prepare: impl FnOnce(&mut State) -> Result<()>,
        f: impl FnOnce(&State) -> Result<T>,
    ) -> Result<T> {
        match &self.inner {
            ReaderInner::Shared { state, disk } => {
                if let Some(state) = state.upgrade() {
                    {
                        let guard = state.read().unwrap_or_else(PoisonError::into_inner);
                        if !guard.disk_changed() && !needs_load(&guard) {
                            return f(&guard);
                        }
                    }
                    let mut guard = state.write().unwrap_or_else(PoisonError::into_inner);
                    if guard.disk_changed() {
                        guard.sync_index(false)?;
                    }
                    if needs_load(&guard) {
                        prepare(&mut guard)?;
                    }
                    f(&guard)
                } else {
                    let mut guard = disk.lock().unwrap_or_else(PoisonError::into_inner);
                    guard.sync_all_from_disk()?;
                    prepare(&mut guard)?;
                    f(&guard)
                }
            }
            ReaderInner::Disk(disk) => {
                let mut guard = disk.lock().unwrap_or_else(PoisonError::into_inner);
                guard.sync_all_from_disk()?;
                prepare(&mut guard)?;
                f(&guard)
            }
        }
    }

    pub(crate) fn with_state<T>(&self, f: impl FnOnce(&State) -> Result<T>) -> Result<T> {
        self.read_with(|_| false, |_| Ok(()), f)
    }

    pub(crate) fn with_aggregate<T>(
        &self,
        agg: &str,
        f: impl FnOnce(&State) -> Result<T>,
    ) -> Result<T> {
        self.read_with(
            |s| !is_meta_aggregate(agg) && !s.loaded_aggs.contains(agg),
            |s| s.ensure_aggregate(agg),
            f,
        )
    }

    pub(crate) fn snapshot_aggregate<T>(
        &self,
        agg: &str,
        f: impl FnOnce(&State) -> Result<T>,
    ) -> Result<Snapshot<T>> {
        self.with_aggregate(agg, |s| {
            let at = s.head;
            let val = f(s)?;
            Ok(Snapshot { at, val })
        })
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

    pub fn readable(&self, sid: &str) -> Result<bool> {
        self.read_with(
            |s| !s.loaded_aggs.contains(sid),
            |s| s.load_or_skip(sid, false).map(|_| ()),
            |s| Ok(s.loaded_aggs.contains(sid)),
        )
    }

    pub fn recovery(&self) -> Result<HashMap<String, SessionRecovery>> {
        self.with_state(|s| Ok(s.recovery.clone()))
    }

    #[doc(hidden)]
    pub fn loaded_sessions_count(&self) -> usize {
        match &self.inner {
            ReaderInner::Shared { state, disk } => {
                if let Some(state) = state.upgrade() {
                    state
                        .read()
                        .unwrap_or_else(PoisonError::into_inner)
                        .loaded_sessions_count()
                } else {
                    disk.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .loaded_sessions_count()
                }
            }
            ReaderInner::Disk(disk) => disk
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .loaded_sessions_count(),
        }
    }

    pub fn messages(&self, session_id: &str) -> Result<Snapshot<Vec<Message>>> {
        self.messages_after(session_id, -1)
    }

    pub fn messages_after(&self, session_id: &str, after: i64) -> Result<Snapshot<Vec<Message>>> {
        self.snapshot_aggregate(session_id, |s| Ok(load_messages(s, session_id, after)))
    }

    pub fn messages_since_compaction(&self, session_id: &str) -> Result<Snapshot<Vec<Message>>> {
        self.snapshot_aggregate(session_id, |s| {
            let from = s.messages.get(session_id).and_then(|msgs| {
                msgs.iter()
                    .rev()
                    .find(|m| m.message.role == "compaction")
                    .map(|m| m.ord)
            });
            Ok(load_messages(s, session_id, from.map_or(-1, |ord| ord - 1)))
        })
    }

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

    pub fn reasoning_ordinals(
        &self,
        sid: &str,
        mid: &str,
        at: i64,
    ) -> Result<HashMap<String, u64>> {
        self.with_aggregate(sid, |s| {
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

    pub fn message_page(
        &self,
        session: &str,
        asc: bool,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Snapshot<Option<MessagePage>>> {
        self.snapshot_aggregate(session, |s| {
            let rows = s.transcript.get(session).map(Vec::as_slice).unwrap_or(&[]);
            let n = rows.len();
            let at = |i: usize| if asc { &rows[i] } else { &rows[n - 1 - i] };
            let is_key = |r: &TranscriptRow, key: &str| {
                key.split_once(':')
                    .is_some_and(|(k, id)| r.kind == k && r.id == id)
            };
            let unique_public =
                |id: &str| rows.iter().filter(|r| r.public_id == id).take(2).count() == 1;

            let start = match cursor {
                None => 0,
                Some(c) => {
                    let found = (0..n).position(|i| is_key(at(i), c)).or_else(|| {
                        unique_public(c)
                            .then(|| (0..n).position(|i| at(i).public_id == c))
                            .flatten()
                    });
                    match found {
                        Some(pos) => pos + 1,
                        None => return Ok(None),
                    }
                }
            };

            let end = n.min(start.saturating_add(limit));
            let chosen = (start..end).map(at);
            let next = (end < n && end > start).then(|| {
                let r = at(end - 1);
                if unique_public(&r.public_id) && !rows.iter().any(|x| is_key(x, &r.public_id)) {
                    r.public_id.clone()
                } else {
                    format!("{}:{}", r.kind, r.id)
                }
            });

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

    pub fn stamps(&self, session: &str) -> Result<BTreeMap<PathBuf, u64>> {
        self.with_aggregate(session, |s| {
            Ok(s.files.get(session).cloned().unwrap_or_default())
        })
    }

    pub fn recent_tools(&self, session: &str, limit: usize) -> Result<Vec<(i64, Value)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_aggregate(session, |s| {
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

    pub fn steps_through(&self, session: &str, ord: i64) -> Result<usize> {
        self.with_aggregate(session, |s| {
            Ok(s.messages.get(session).map_or(0, |msgs| {
                msgs.iter()
                    .filter(|m| m.ord <= ord && m.message.role == "assistant")
                    .count()
            }))
        })
    }

    pub fn final_text(&self, session: &str) -> Result<Option<String>> {
        self.with_aggregate(session, |s| {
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

    pub fn legacy_sessions_without_model(&self) -> Result<Vec<String>> {
        self.read_with(
            |s| {
                s.sessions
                    .values()
                    .any(|sess| sess.model.is_none() && !s.loaded_aggs.contains(&sess.id))
            },
            |s| {
                let ids: Vec<String> = s
                    .sessions
                    .values()
                    .filter(|sess| sess.model.is_none() && !s.loaded_aggs.contains(&sess.id))
                    .map(|sess| sess.id.clone())
                    .collect();
                for id in ids {
                    s.load_or_skip(&id, false)?;
                }
                Ok(())
            },
            |s| {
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
            },
        )
    }

    pub fn model_selection(&self) -> Result<Option<Event>> {
        self.with_state(|s| Ok(s.aggregate_events("settings:model").last().cloned()))
    }

    pub fn aggregate(&self, id: &str) -> Result<Vec<Event>> {
        self.with_aggregate(id, |s| Ok(s.aggregate_events(id).cloned().collect()))
    }

    pub fn aggregate_of(&self, id: &str, kinds: &[&str]) -> Result<Vec<Event>> {
        self.with_aggregate(id, |s| {
            Ok(s.aggregate_events(id)
                .filter(|ev| kinds.contains(&ev.kind.as_str()))
                .cloned()
                .collect())
        })
    }

    pub fn scan_of(&self, id: &str, kinds: &[&str]) -> Result<Vec<Event>> {
        self.with_state(|s| {
            let mut out: Vec<Event> = s
                .aggregate_events(id)
                .filter(|ev| kinds.contains(&ev.kind.as_str()))
                .cloned()
                .collect();
            out.extend(s.scan_unloaded(id, kinds)?);
            Ok(out)
        })
    }

    pub fn events_where(&self, kind: &str, path: &str, val: &str) -> Result<Vec<Event>> {
        let hit = |ev: &Event| json_path(&ev.data, path).and_then(Value::as_str) == Some(val);
        self.with_state(|s| {
            let mut out: Vec<Event> = s.kind_events(kind).filter(|ev| hit(ev)).cloned().collect();
            for (agg, kinds) in &s.agg_kinds {
                if kinds.contains(kind) {
                    match s.scan_unloaded(agg, &[kind]) {
                        Err(Error::Damaged(..)) => {}
                        evs => out.extend(evs?.into_iter().filter(hit)),
                    }
                }
            }
            out.sort_by_key(|ev| ev.stream_seq);
            Ok(out)
        })
    }

    pub fn has_in(&self, aggregate_id: &str, event_id: &str) -> Result<bool> {
        self.with_aggregate(aggregate_id, |s| Ok(s.has_event(aggregate_id, event_id)))
    }

    pub fn owner_of_kind(&self, kind: &str, prefix: &str, suffix: &str) -> Result<Option<String>> {
        self.read_with(
            |s| {
                !s.loaded_all
                    && s.agg_kinds
                        .iter()
                        .any(|(agg, kinds)| !s.loaded_aggs.contains(agg) && kinds.contains(kind))
            },
            |s| s.ensure_kind(kind),
            |s| {
                Ok(s.kind_events(kind).find_map(|ev| {
                    let mid = ev.id.strip_prefix(prefix)?.strip_suffix(suffix)?;
                    (mid == ev.aggregate_id).then(|| ev.aggregate_id.clone())
                }))
            },
        )
    }

    pub fn events_after(&self, cursor: i64, limit: usize) -> Result<Tail> {
        self.read_with(
            |s| {
                !s.loaded_all
                    && cursor >= s.floor
                    && cursor < s.head
                    && s.agg_max_seq
                        .iter()
                        .any(|(agg, seq)| !s.loaded_aggs.contains(agg) && *seq > cursor)
            },
            |s| s.ensure_after(cursor),
            |s| {
                if cursor < s.floor || cursor > s.head {
                    return Ok(Tail::Reset {
                        floor: s.floor,
                        head: s.head,
                    });
                }
                let evs = s
                    .events_by_seq
                    .range((Excluded(cursor), Unbounded))
                    .take(limit)
                    .filter_map(|(_, &i)| s.events[i].clone())
                    .collect();
                Ok(Tail::Events(evs))
            },
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn push_event_leaves_indexes_clean_when_projection_fails() -> Result<()> {
        let mut state = State::new(PathBuf::from("."));
        let ok = Event {
            stream_seq: 1,
            id: "e1".into(),
            aggregate_id: "s1".into(),
            aggregate_seq: 0,
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "s1", "directory": "/tmp" }),
            created: 100,
        };
        state.push_event(ok)?;

        let bad = Event {
            stream_seq: 2,
            id: "e_bad".into(),
            aggregate_id: "s1".into(),
            aggregate_seq: 1,
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({}),
            created: 101,
        };
        let err = state.push_event(bad);
        assert!(matches!(err, Err(Error::Json(_))));

        assert_eq!(state.events.len(), 1);
        assert_eq!(state.head, 1);
        assert!(!state.has_event("s1", "e_bad"));
        assert_eq!(state.aggregate_seqs.get("s1"), Some(&0));
        assert_eq!(state.agg_max_seq.get("s1"), Some(&1));
        assert_eq!(state.loaded_agg_max_seq.get("s1"), Some(&1));
        assert_eq!(state.events_by_seq.len(), 1);
        assert_eq!(
            state
                .aggregate_events("s1")
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["e1"]
        );
        assert_eq!(
            state
                .kind_events(kind::SESSION_CREATED)
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["e1"]
        );

        let next = Event {
            stream_seq: 2,
            id: "e2".into(),
            aggregate_id: "s1".into(),
            aggregate_seq: 1,
            kind: kind::SESSION_UPDATED.into(),
            version: 1,
            data: json!({ "title": "renamed" }),
            created: 102,
        };
        state.push_event(next)?;
        assert_eq!(
            state
                .aggregate_events("s1")
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["e1", "e2"]
        );
        Ok(())
    }

    #[test]
    fn evict_session_prunes_all_in_memory_event_indexes() -> Result<()> {
        let mut state = State::new(PathBuf::from("."));
        state.push_event(Event {
            stream_seq: 1,
            id: "ev_create".into(),
            aggregate_id: "s1".into(),
            aggregate_seq: 0,
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "s1", "directory": "/tmp" }),
            created: 100,
        })?;
        state.push_event(Event {
            stream_seq: 2,
            id: "ev_task".into(),
            aggregate_id: "s1".into(),
            aggregate_seq: 1,
            kind: "task.updated".into(),
            version: 1,
            data: json!({ "task": { "id": "t1", "kind": "agent" } }),
            created: 101,
        })?;
        state.push_event(Event {
            stream_seq: 3,
            id: "ev_other".into(),
            aggregate_id: "s2".into(),
            aggregate_seq: 0,
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "s2", "directory": "/tmp" }),
            created: 102,
        })?;

        state.evict_session("s1");
        assert!(!state.has_event("s1", "ev_create"));
        assert!(!state.has_event("s1", "ev_task"));
        assert!(state.has_event("s2", "ev_other"));
        assert!(!state.events_by_seq.contains_key(&1));
        assert!(!state.events_by_seq.contains_key(&2));
        assert!(state.events_by_seq.contains_key(&3));
        assert!(state.kind_events("task.updated").next().is_none());
        assert_eq!(
            state
                .kind_events(kind::SESSION_CREATED)
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["ev_other"]
        );
        assert!(state.events[0].is_none());
        assert!(state.events[1].is_none());
        assert!(state.events[2].is_some());
        Ok(())
    }

    #[test]
    fn truncated_multibyte_utf8_at_eof_recovers_cleanly() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        store.append(vec![NewEvent {
            id: "e1".into(),
            aggregate_id: "s1".into(),
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "hello 🚀", "directory": "/tmp" }),
        }])?;
        drop(store);

        let path = session_file_path(&dir.path().join(STORE_DIR), "s1");
        let valid_len = fs::metadata(&path)?.len();
        {
            let mut f = OpenOptions::new().append(true).open(&path)?;
            f.write_all(b"{\"stream_seq\":2,\"id\":\"e2\",\"data\":{\"text\":\"")?;
            f.write_all(&[0xF0, 0x9F])?;
            f.flush()?;
        }

        let mut reopened = Store::open(dir.path())?;
        assert_eq!(fs::metadata(&path)?.len(), valid_len);
        let reader = reopened.reader()?;
        assert_eq!(reader.aggregate("s1")?.len(), 1);
        reopened.append(vec![NewEvent {
            id: "e2".into(),
            aggregate_id: "s1".into(),
            kind: kind::SESSION_UPDATED.into(),
            version: 1,
            data: json!({ "title": "recovered" }),
        }])?;
        assert_eq!(reopened.reader()?.aggregate("s1")?.len(), 2);
        Ok(())
    }

    #[test]
    fn reopen_reconciles_jsonl_written_before_crash_without_seq_collision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        store.append(vec![NewEvent {
            id: "e1".into(),
            aggregate_id: "s1".into(),
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "one", "directory": "/tmp" }),
        }])?;
        let stale_index = fs::read(dir.path().join(STORE_DIR).join(INDEX_FILE))?;
        store.append(vec![NewEvent {
            id: "e2".into(),
            aggregate_id: "s2".into(),
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "two", "directory": "/tmp" }),
        }])?;
        drop(store);

        fs::write(dir.path().join(STORE_DIR).join(INDEX_FILE), stale_index)?;

        let mut reopened = Store::open(dir.path())?;
        assert!(reopened.reader()?.session("s2")?.val.is_some());
        let appended = reopened.append(vec![NewEvent {
            id: "e3".into(),
            aggregate_id: "s1".into(),
            kind: kind::SESSION_UPDATED.into(),
            version: 1,
            data: json!({ "title": "one-updated" }),
        }])?;
        assert_eq!(appended[0].stream_seq, 3);
        Ok(())
    }
}
