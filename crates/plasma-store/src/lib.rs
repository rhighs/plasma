//! Durable event log and rebuildable projections for the Plasma kernel.
//!
//! One `Store` per data directory owns the write connection and an exclusive
//! lock file. Readers open their own read-only connections, so snapshot and
//! SSE reads never wait on the writer under WAL.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior,
    params,
};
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

const DB: &str = "kernel.db";
const LOCK: &str = "kernel.lock";
const BUSY: Duration = Duration::from_secs(5);
const LOCK_WAIT: Duration = Duration::from_secs(2);
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_init.sql"),
    include_str!("../migrations/0002_grants.sql"),
    include_str!("../migrations/0003_session_metadata.sql"),
    include_str!("../migrations/0004_event_type.sql"),
    include_str!("../migrations/0005_agent_slug.sql"),
    include_str!("../migrations/0006_files.sql"),
    include_str!("../migrations/0007_denied_inputs.sql"),
    include_str!("../migrations/0008_transcript.sql"),
    include_str!("../migrations/0009_remove_workflows.sql"),
];
const TRANSCRIPT_SCHEMA: u32 = 8;
const REMOVE_WORKFLOWS_SCHEMA: usize = 9;
const EVENT_SELECT: &str =
    "SELECT stream_seq, id, aggregate_id, aggregate_seq, type, version, data, created FROM events";

/// The rows `Reader::final_text` reads, newest first: assistant messages with
/// their first text part, the real prompts that bound a turn (a user message
/// with a request id that is not synthetic), and the continuation prompts the
/// kernel writes after an output cut, which have no request id and a synthetic
/// `text` part. Reminders and notices use other part ids.
const FINAL_ROWS: &str = "SELECT
         CASE WHEN m.role = 'assistant' THEN 'answer'
              WHEN json_type(m.data, '$.request_id') = 'text' THEN 'prompt'
              ELSE 'continue' END,
         CASE WHEN m.role = 'assistant' THEN
             (SELECT json_extract(p.data, '$.text') FROM message_parts p
              WHERE p.message_id = m.id AND p.kind = 'text'
                  AND json_type(p.data, '$.text') = 'text'
              ORDER BY p.ord LIMIT 1)
         END
     FROM messages m
     WHERE m.session_id = ?1
         AND (m.role = 'assistant'
              OR (m.role = 'user'
                  AND json_extract(m.data, '$.synthetic') IS NOT 1
                  AND (json_type(m.data, '$.request_id') = 'text'
                       OR EXISTS (SELECT 1 FROM message_parts p
                                  WHERE p.message_id = m.id AND p.id = 'text'
                                      AND json_extract(p.data, '$.synthetic') = 1))))
     ORDER BY m.ord DESC";

pub type Result<T> = std::result::Result<T, Error>;

/// The statement behind `Reader::aggregate_of`, exported for
/// `tests/read_plan.rs`, which keeps it probing the `(type, aggregate_id)`
/// index instead of the aggregate's own rows.
pub const AGGREGATE_OF_SQL: &str = "SELECT stream_seq, id, aggregate_id, aggregate_seq, type, version, data, created \
     FROM events INDEXED BY events_type \
     WHERE aggregate_id = ?1 \
       AND type IN (SELECT value FROM json_each(?2)) \
     ORDER BY aggregate_seq";

/// The page statement before schema 8, for a store this binary has not
/// migrated: it ranks every ref of the session, so its cost follows the session.
const MESSAGE_PAGE_LEGACY_SQL: &str = "WITH refs AS (
    SELECT id, 'message' AS kind, created, 0 AS synthetic, -ord AS tie,
        CASE WHEN role = 'user' AND json_type(data, '$.request_id') = 'text'
            THEN json_extract(data, '$.request_id') ELSE id END AS public_id
    FROM messages WHERE session_id = ?1
    UNION ALL
    SELECT id, 'hook', created, 1, -aggregate_seq, 'msg_aclp_' || id
    FROM events INDEXED BY events_type WHERE aggregate_id = ?1 AND type = 'hook.decision'
        AND json_extract(data, '$.source') = 'aclp'
        AND json_extract(data, '$.outcome.type') IN ('allow', 'deny', 'rewrite', 'context')
    UNION ALL
    SELECT id, 'failure', created, 2, -aggregate_seq, 'msg_err_' || id
    FROM events INDEXED BY events_type WHERE aggregate_id = ?1 AND type = 'step.failed'
        AND json_extract(data, '$.message_id') IS NULL
        AND json_extract(data, '$.aborted') IS NOT 1
), ordered AS (
    SELECT *, row_number() OVER (ORDER BY created DESC, synthetic, tie) AS pos,
        count(*) OVER (PARTITION BY public_id) AS public_count
    FROM refs
), anchor AS (
    SELECT (SELECT pos FROM ordered
        WHERE kind || ':' || id = ?3
            OR (public_id = ?3 AND (SELECT count(*) FROM ordered WHERE public_id = ?3) = 1)
        ORDER BY CASE WHEN kind || ':' || id = ?3 THEN 0 ELSE 1 END LIMIT 1) AS pos
), page AS (
    SELECT ordered.id, kind, CASE WHEN public_count = 1
        AND public_id NOT IN (SELECT kind || ':' || id FROM ordered)
        THEN public_id ELSE kind || ':' || ordered.id END AS cursor, ordered.pos FROM ordered, anchor AS a
    WHERE ?3 IS NULL OR CASE WHEN ?2 THEN ordered.pos < a.pos ELSE ordered.pos > a.pos END
    ORDER BY CASE WHEN ?2 THEN -ordered.pos ELSE ordered.pos END LIMIT ?4
)
SELECT page.id, page.kind, page.cursor, (?3 IS NULL OR anchor.pos IS NOT NULL)
FROM anchor LEFT JOIN page ON 1
ORDER BY CASE WHEN ?2 THEN -page.pos ELSE page.pos END";

/// The transcript position of a cursor: a `kind:id` ref, else the one ref with
/// that public id. `?1` session, `?2` cursor, `?3` kind and `?4` id of the cursor read as a ref.
pub const TRANSCRIPT_ANCHOR_SQL: &str = "SELECT rev, synthetic, tie FROM (
        SELECT 0 AS pri, rev, synthetic, tie FROM transcript
            WHERE session_id = ?1 AND kind = ?3 AND id = ?4
        UNION ALL
        SELECT 1, rev, synthetic, tie FROM transcript INDEXED BY transcript_public
            WHERE session_id = ?1 AND public_id = ?2
                AND (SELECT count(*) FROM transcript WHERE session_id = ?1 AND public_id = ?2) = 1
    ) ORDER BY pri LIMIT 1";

macro_rules! transcript_page_sql {
    ($filter:literal, $order:literal) => {
        concat!(
            "SELECT t.id, t.kind, CASE WHEN
                (SELECT count(*) FROM transcript p WHERE p.session_id = t.session_id AND p.public_id = t.public_id) = 1
                AND NOT EXISTS (SELECT 1 FROM transcript c WHERE c.session_id = t.session_id
                    AND c.kind = substr(t.public_id, 1, instr(t.public_id, ':') - 1)
                    AND c.id = substr(t.public_id, instr(t.public_id, ':') + 1))
                THEN t.public_id ELSE t.kind || ':' || t.id END
            FROM (SELECT session_id, kind, id, rev, synthetic, tie, public_id FROM transcript
                WHERE session_id = ?1", $filter, " ORDER BY ", $order, " LIMIT ?2) t ORDER BY ", $order
        )
    };
}

/// The statements behind `Reader::message_page` on schema 8, exported for
/// `tests/read_plan.rs`: newest first from the top, oldest first from the top,
/// then older and newer than the position `?3 ?4 ?5` of a cursor. Each walks
/// `transcript_order` from its start and stops at `?2` rows.
pub const TRANSCRIPT_PAGE_SQL: [&str; 4] = [
    transcript_page_sql!("", "rev, synthetic, tie"),
    transcript_page_sql!("", "rev DESC, synthetic DESC, tie DESC"),
    transcript_page_sql!(
        " AND (rev, synthetic, tie) > (?3, ?4, ?5)",
        "rev, synthetic, tie"
    ),
    transcript_page_sql!(
        " AND (rev, synthetic, tie) < (?3, ?4, ?5)",
        "rev DESC, synthetic DESC, tie DESC"
    ),
];

/// The events a page carries on schema 8: the rows it shows by id and the step
/// outcome of each of its messages, through `events_step`. Exported for
/// `tests/read_plan.rs`.
pub const TRANSCRIPT_EVENTS_SQL: &str =
    "SELECT stream_seq, id, aggregate_id, aggregate_seq, type, version, data, created
    FROM events WHERE +aggregate_id = ?1 AND id IN (SELECT value FROM json_each(?2))
    UNION ALL
    SELECT stream_seq, id, aggregate_id, aggregate_seq, type, version, data, created
    FROM events INDEXED BY events_step WHERE aggregate_id = ?1
        AND type IN ('step.finished', 'step.failed')
        AND CASE WHEN json_valid(data) THEN json_extract(data, '$.message_id') END
            IN (SELECT value FROM json_each(?3))
    ORDER BY aggregate_seq";

/// The statement behind `Reader::recent_tools`, exported for
/// `tests/read_plan.rs`: it must stop at the newest `?2` tool parts, not read
/// the whole session. A compaction message is stored at the stream position of
/// its event, so the boundary is an index probe on the event log.
pub const RECENT_TOOLS_SQL: &str = "SELECT m.ord, p.data FROM messages m \
     JOIN message_parts p ON p.message_id = m.id \
     WHERE m.session_id = ?1 AND p.kind = 'tool' \
       AND m.ord > coalesce((SELECT stream_seq FROM events INDEXED BY events_type \
                             WHERE type = 'session.compacted' AND aggregate_id = ?1 \
                             ORDER BY stream_seq DESC LIMIT 1), -1) \
     ORDER BY m.ord DESC, p.ord DESC LIMIT ?2";

#[derive(Debug)]
pub enum Error {
    Locked(PathBuf),
    Duplicate(String),
    NewerSchema { found: u32, supported: u32 },
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked(p) => write!(f, "store locked by another process: {}", p.display()),
            Self::Duplicate(id) => write!(f, "duplicate event id {id}"),
            Self::NewerSchema { found, supported } => write!(
                f,
                "store schema {found} is newer than supported version {supported}; use a newer Plasma binary"
            ),
            Self::Sqlite(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::Json(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Locked(_) | Self::Duplicate(_) | Self::NewerSchema { .. } => None,
            Self::Sqlite(e) => Some(e),
            Self::Io(e) => Some(e),
            Self::Json(e) => Some(e),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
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

#[derive(Debug, Clone, PartialEq)]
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
/// when nobody holds the lock. The registration file can be gone while that
/// process runs on.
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

#[derive(Debug)]
pub struct Store {
    conn: Connection,
    path: PathBuf,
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

/// SQLite gives the database, and through it the WAL files, the mode of the
/// file it finds, so create it private first.
fn private_file(path: &Path) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path).map(drop)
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
        // A process forked elsewhere shares the lock until it execs, and a
        // stopping server releases it as it exits; wait out both briefly.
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
        let path = dir.join(DB);
        private_file(&path)?;
        let mut conn = Connection::open(&path)?;
        conn.busy_timeout(BUSY)?;
        // Before any pragma: a newer schema is left exactly as it was found,
        // including the journal mode.
        let found: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let supported = MIGRATIONS.len() as u32;
        if found > supported {
            return Err(Error::NewerSchema { found, supported });
        }
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
        // WAL + NORMAL survives a process crash; a power loss may drop the last commits.
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut conn)?;
        Ok(Self {
            conn,
            path,
            _lock: lock,
        })
    }

    pub fn reader(&self) -> Result<Reader> {
        Reader::at(&self.path)
    }

    pub fn append(&mut self, evs: Vec<NewEvent>) -> Result<Vec<Event>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let created = now();
        let mut out = Vec::with_capacity(evs.len());
        for ev in evs {
            let data = serde_json::to_string(&ev.data)?;
            let aggregate_seq: i64 = tx
                .prepare_cached(
                    "INSERT INTO aggregates (id, seq) VALUES (?1, 0)
                     ON CONFLICT (id) DO UPDATE SET seq = seq + 1 RETURNING seq",
                )?
                .query_row([&ev.aggregate_id], |r| r.get(0))?;
            let stream_seq: i64 = tx
                .prepare_cached(
                    "INSERT INTO events (id, aggregate_id, aggregate_seq, type, version, data, created)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING stream_seq",
                )?
                .query_row(
                    params![ev.id, ev.aggregate_id, aggregate_seq, ev.kind, ev.version, data, created],
                    |r| r.get(0),
                )
                .map_err(|e| duplicate(e, &ev.id))?;
            let ev = Event {
                stream_seq,
                id: ev.id,
                aggregate_id: ev.aggregate_id,
                aggregate_seq,
                kind: ev.kind,
                version: ev.version,
                data: ev.data,
                created,
            };
            project::apply(&tx, &ev)?;
            out.push(ev);
        }
        tx.commit()?;
        Ok(out)
    }

    pub fn rebuild(&mut self) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        rebuild(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

#[derive(Debug)]
pub struct Reader {
    conn: Connection,
}

impl Reader {
    /// A read-only connection to the store a `Store` opened in `dir`.
    pub fn open(dir: &Path) -> Result<Self> {
        Self::at(&dir.join(DB))
    }

    /// Like [`Reader::open`], but fails instead of creating an empty store, so
    /// another process's `Store` can be read without taking its lock.
    pub fn open_read_only(dir: &Path) -> Result<Self> {
        let path = dir.join(DB);
        if !path.is_file() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no store at {}", path.display()),
            )));
        }
        Self::at(&path)
    }

    fn at(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY)?;
        Ok(Self { conn })
    }

    pub fn head(&self) -> Result<i64> {
        head(&self.conn)
    }

    pub fn sessions(&self) -> Result<Snapshot<Vec<Session>>> {
        self.snapshot(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT id, parent_id, title, directory, model, agent, status, created, updated, metadata, slug
                 FROM sessions ORDER BY created, id",
            )?;
            let rows = stmt.query_map([], session)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn session(&self, id: &str) -> Result<Snapshot<Option<Session>>> {
        self.snapshot(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT id, parent_id, title, directory, model, agent, status, created, updated, metadata, slug
                 FROM sessions WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map([id], session)?;
            Ok(rows.next().transpose()?)
        })
    }

    pub fn messages(&self, session_id: &str) -> Result<Snapshot<Vec<Message>>> {
        self.messages_after(session_id, -1)
    }

    /// The messages created past stream position `after` (a snapshot's `at`),
    /// with their parts.
    pub fn messages_after(&self, session_id: &str, after: i64) -> Result<Snapshot<Vec<Message>>> {
        self.snapshot(|tx| load_messages(tx, session_id, after))
    }

    /// The newest compaction message and everything after it, or the whole
    /// session when it was never compacted: all that model history reads.
    /// The boundary is found in the same snapshot as the messages, walking
    /// the `(session, ord)` index from the newest message.
    pub fn messages_since_compaction(&self, session_id: &str) -> Result<Snapshot<Vec<Message>>> {
        self.snapshot(|tx| {
            let from: Option<i64> = tx
                .prepare_cached(
                    "SELECT ord FROM messages WHERE session_id = ?1 AND role = 'compaction'
                     ORDER BY ord DESC LIMIT 1",
                )?
                .query_row([session_id], |r| r.get(0))
                .optional()?;
            load_messages(tx, session_id, from.map_or(-1, |ord| ord - 1))
        })
    }

    // A previously visible part reserves its ordinal even after a hidden
    // update. Bound the immutable session prefix by the caller's snapshot.
    const REASONING_FIRST_VISIBLE: &str = "WITH parts AS MATERIALIZED (
                SELECT json_extract(data, '$.id') AS id, min(stream_seq) AS first_visible
                FROM events INDEXED BY events_type
                WHERE type = 'message.part.updated' AND aggregate_id = ?1
                  AND stream_seq <= ?3
                  AND CASE WHEN json_valid(data) THEN
                      json_type(data, '$.message_id') = 'text'
                      AND json_extract(data, '$.message_id') = ?2
                      AND json_type(data, '$.id') = 'text'
                      AND json_extract(data, '$.kind') = 'reasoning'
                      AND json_type(data, '$.data.redacted') IS NULL
                      AND json_type(data, '$.data.text') = 'text'
                      AND (data -> '$.data.text') != '\"\"'
                  END
                GROUP BY json_extract(data, '$.id')
            )";

    /// Stable rank, or no rank if the part has never been visible at this cursor.
    pub fn reasoning_ordinal(
        &self,
        sid: &str,
        mid: &str,
        id: &str,
        at: i64,
    ) -> Result<Option<u64>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{} SELECT (SELECT count(*) FROM parts WHERE first_visible < target.first_visible)
                FROM parts AS target WHERE target.id = ?4",
            Self::REASONING_FIRST_VISIBLE
        ))?;
        let count: Option<i64> = stmt
            .query_row(params![sid, mid, at, id], |row| row.get(0))
            .optional()?;
        count
            .map(|count| {
                u64::try_from(count).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, count))
            })
            .transpose()
            .map_err(Into::into)
    }

    /// Legacy history needs all ranks for a message, including reserved slots.
    pub fn reasoning_ordinals(
        &self,
        sid: &str,
        mid: &str,
        at: i64,
    ) -> Result<HashMap<String, u64>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{} SELECT id FROM parts ORDER BY first_visible",
            Self::REASONING_FIRST_VISIBLE
        ))?;
        let mut rows = stmt.query(params![sid, mid, at])?;
        let mut ranks = HashMap::new();
        let mut rank = 0;
        while let Some(row) = rows.next()? {
            ranks.insert(row.get(0)?, rank);
            rank += 1;
        }
        Ok(ranks)
    }

    /// A bounded text-only sample. The second list contains only prompts actually
    /// promoted in other sessions, not queued inputs or injected text.
    pub fn suggestion_context(&self, sid: &str) -> Result<SuggestionContext> {
        const USER: &str = "(m.role = 'user' AND json_type(m.data, '$.request_id') = 'text'
            AND json_extract(m.data, '$.synthetic') IS NOT 1
            AND json_extract(m.data, '$.denied') IS NOT 1)";
        const TEXT: &str = "FROM messages m JOIN message_parts p ON p.message_id = m.id
            AND p.id = 'text' AND p.kind = 'text' WHERE";
        self.snapshot(|tx| {
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT m.role, substr(json_extract(p.data, '$.text'), 1, 1200) {TEXT}
                 m.session_id = ?1 AND ({USER} OR m.role = 'assistant')
                 ORDER BY m.ord DESC LIMIT 10"
            ))?;
            let mut recent = stmt
                .query_map([sid], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            recent.reverse();
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT substr(json_extract(p.data, '$.text'), 1, 400) {TEXT}
                 m.session_id != ?1 AND {USER} ORDER BY m.ord DESC LIMIT 12"
            ))?;
            let examples = stmt
                .query_map([sid], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok((recent, examples))
        })
        .map(|s| s.val)
    }

    /// Select transcript ids before loading parts and step payloads; None means an unknown cursor.
    pub fn message_page(
        &self,
        session: &str,
        asc: bool,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Snapshot<Option<MessagePage>>> {
        self.snapshot(|tx| {
            let ver: u32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            let mut refs = Vec::new();
            if ver < TRANSCRIPT_SCHEMA {
                let mut stmt = tx.prepare_cached(MESSAGE_PAGE_LEGACY_SQL)?;
                let mut rows = stmt.query(params![
                    session, asc, cursor,
                    i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX)
                ])?;
                while let Some(row) = rows.next()? {
                    if !row.get::<_, bool>(3)? {
                        return Ok(None);
                    }
                    if let Some(id) = row.get::<_, Option<String>>(0)? {
                        refs.push((id, row.get::<_, String>(1)?, row.get::<_, String>(2)?));
                    }
                }
            } else {
                let lim = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
                let anchor = match cursor {
                    None => None,
                    Some(c) => {
                        let (kind, id) = c.split_once(':').unwrap_or(("", ""));
                        let mut stmt = tx.prepare_cached(TRANSCRIPT_ANCHOR_SQL)?;
                        let found = stmt
                            .query_row(params![session, c, kind, id], |r| {
                                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
                            })
                            .optional()?;
                        match found {
                            Some(pos) => Some(pos),
                            None => return Ok(None),
                        }
                    }
                };
                let sql = match (asc, anchor) {
                    (false, None) => TRANSCRIPT_PAGE_SQL[0],
                    (true, None) => TRANSCRIPT_PAGE_SQL[1],
                    (false, Some(_)) => TRANSCRIPT_PAGE_SQL[2],
                    (true, Some(_)) => TRANSCRIPT_PAGE_SQL[3],
                };
                let mut stmt = tx.prepare_cached(sql)?;
                let mut rows = match anchor {
                    None => stmt.query(params![session, lim])?,
                    Some((c, s, t)) => stmt.query(params![session, lim, c, s, t])?,
                };
                while let Some(row) = rows.next()? {
                    refs.push((row.get(0)?, row.get(1)?, row.get(2)?));
                }
            }
            let next = if refs.len() > limit {
                refs.truncate(limit);
                refs.last().map(|(_, _, id)| id.clone())
            } else {
                None
            };
            let ids: Vec<&str> = refs.iter().filter(|(_, kind, _)| kind == "message")
                .map(|(id, _, _)| id.as_str()).collect();
            let ids = serde_json::to_string(&ids)?;
            let mut messages = Vec::new();
            let mut stmt = tx.prepare_cached(
                "SELECT id, role, data, created FROM messages
                 WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY ord",
            )?;
            let mut rows = stmt.query([&ids])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let mut parts = tx.prepare_cached(
                    "SELECT id, kind, data FROM message_parts WHERE message_id = ?1 ORDER BY ord",
                )?;
                let mut part_rows = parts.query([&id])?;
                let mut selected_parts = Vec::new();
                while let Some(part) = part_rows.next()? {
                    selected_parts.push(Part {
                        id: part.get(0)?, kind: part.get(1)?,
                        data: serde_json::from_str(&part.get::<_, String>(2)?)?,
                    });
                }
                messages.push(Message {
                    id, session_id: session.to_owned(), role: row.get(1)?,
                    data: serde_json::from_str(&row.get::<_, String>(2)?)?,
                    created: row.get(3)?, parts: selected_parts,
                });
            }
            // A turn that failed before its first message has no message to pin
            // its step to, so it is a row of its own; without it a reloaded
            // transcript hides why no answer arrived. The interrupt a restart
            // recorded is quiet: the resumed turn reports its own outcome.
            let extras: Vec<&str> = refs.iter().filter(|(_, kind, _)| kind != "message")
                .map(|(id, _, _)| id.as_str()).collect();
            let mut stmt = if ver < TRANSCRIPT_SCHEMA {
                tx.prepare_cached(&format!(
                    "{EVENT_SELECT} WHERE aggregate_id = ?1 AND (
                        id IN (SELECT value FROM json_each(?2)) OR
                        (type IN ('step.finished', 'step.failed') AND json_extract(data, '$.message_id') IN
                            (SELECT value FROM json_each(?3)))) ORDER BY aggregate_seq"
                ))?
            } else {
                tx.prepare_cached(TRANSCRIPT_EVENTS_SQL)?
            };
            let events = collect(stmt.query(params![session, serde_json::to_string(&extras)?, ids])?)?;
            Ok(Some(MessagePage { messages, events, next }))
        })
    }

    /// The `mtime` each file had when this session's newest read, write, edit
    /// or change reminder of it saw it, from the `files` projection.
    pub fn stamps(&self, session: &str) -> Result<BTreeMap<PathBuf, u64>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path, mtime FROM files WHERE session_id = ?1")?;
        let rows = stmt.query_map([session], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (path, mtime) = row?;
            if let Ok(mtime) = u64::try_from(mtime) {
                out.insert(PathBuf::from(path), mtime);
            }
        }
        Ok(out)
    }

    /// The newest `limit` tool parts since the session's latest compaction,
    /// oldest first, each with the stream position of its message. The newest
    /// messages are walked through the `(session, ord)` index, so the cost
    /// follows `limit`, not the session.
    pub fn recent_tools(&self, session: &str, limit: usize) -> Result<Vec<(i64, Value)>> {
        let mut stmt = self.conn.prepare_cached(RECENT_TOOLS_SQL)?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut rows = stmt.query(params![session, limit])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push((
                row.get(0)?,
                serde_json::from_str(&row.get::<_, String>(1)?)?,
            ));
        }
        out.reverse();
        Ok(out)
    }

    /// The assistant messages of the session up to and including the one at
    /// stream position `ord`: the model calls it had made by then.
    pub fn steps_through(&self, session: &str, ord: i64) -> Result<usize> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT count(*) FROM messages
             WHERE session_id = ?1 AND ord <= ?2 AND role = 'assistant'",
        )?;
        let n: i64 = stmt.query_row(params![session, ord], |r| r.get(0))?;
        Ok(usize::try_from(n).unwrap_or(usize::MAX))
    }

    /// The answer of the turn that ends the session: the first text part of
    /// the newest assistant message with text, joined to the messages it
    /// continues after an output cut, in order. A message continues another
    /// only when the other had text and a continuation prompt sits between
    /// them. Only messages after the last prompt count, so an earlier turn's
    /// text is never returned; a final step with no text leaves the turn's
    /// last text, and `None` means the turn wrote none. Tool-call narration
    /// before the answer is not part of it. The scan runs newest first and
    /// stops at the end of the answer, so it reads the turn's tail, not the
    /// transcript.
    pub fn final_text(&self, session: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare_cached(FINAL_ROWS)?;
        let mut rows = stmt.query([session])?;
        let mut chunks: Vec<String> = Vec::new();
        let mut linked = false;
        while let Some(row) = rows.next()? {
            let text = row.get::<_, Option<String>>(1)?;
            match (row.get::<_, String>(0)?.as_str(), text) {
                ("prompt", _) => break,
                ("continue", _) if chunks.is_empty() => {}
                ("continue", _) if !linked => linked = true,
                ("answer", Some(text)) if chunks.is_empty() || linked => {
                    chunks.push(text);
                    linked = false;
                }
                ("answer", None) if chunks.is_empty() => {}
                _ => break,
            }
        }
        chunks.reverse();
        Ok((!chunks.is_empty()).then(|| chunks.concat()))
    }

    /// The read plan of `final_text`, so a test can hold the line against a
    /// full scan.
    #[cfg(test)]
    pub(crate) fn final_text_plan(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {FINAL_ROWS}"))?;
        let rows = stmt.query_map(["s"], |r| r.get::<_, String>(3))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// `(tool, pattern)` allow grants kept for any of `scopes`.
    pub fn grants(&self, scopes: &[&str]) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT tool, pattern FROM grants WHERE scope = ?1 ORDER BY tool, pattern",
        )?;
        let mut out = Vec::new();
        for s in scopes {
            let rows = stmt.query_map([s], |r| Ok((r.get(0)?, r.get(1)?)))?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn legacy_sessions_without_model(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id FROM sessions s JOIN events e
             ON e.aggregate_id = s.id AND e.aggregate_seq = 0
             WHERE s.model IS NULL AND e.type = 'session.created'
             AND json_extract(e.data, '$.model_scoped') IS NULL",
        )?;
        Ok(stmt
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn model_selection(&self) -> Result<Option<Event>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{EVENT_SELECT} WHERE aggregate_id = 'settings:model' ORDER BY aggregate_seq DESC LIMIT 1"
        ))?;
        Ok(collect(stmt.query([])?)?.pop())
    }

    pub fn aggregate(&self, id: &str) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{EVENT_SELECT} WHERE aggregate_id = ?1 ORDER BY aggregate_seq"
        ))?;
        collect(stmt.query([id])?)
    }

    pub fn aggregate_of(&self, id: &str, kinds: &[&str]) -> Result<Vec<Event>> {
        // See AGGREGATE_OF_SQL: without the forced index the planner prefers the
        // (aggregate_id, aggregate_seq) unique index and fetches every row of
        // the aggregate to apply the kind filter in C — a full history walk per
        // call on a large session.
        let mut stmt = self.conn.prepare_cached(AGGREGATE_OF_SQL)?;
        collect(stmt.query(params![id, serde_json::to_string(kinds)?])?)
    }

    /// `(session, request id)` for every message created for a request, read
    /// from the compact message projection rather than the event log.
    pub fn message_requests(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT session_id, json_extract(data, '$.request_id') FROM messages
             WHERE json_type(data, '$.request_id') = 'text'",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn events_with(&self, kind: &str) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{EVENT_SELECT} WHERE type = ?1 ORDER BY stream_seq"
        ))?;
        collect(stmt.query([kind])?)
    }

    /// Events of `kind` whose JSON `path` holds the string `val`, oldest
    /// first. The match runs in SQLite: other rows are never decoded, and a
    /// row that is not valid JSON never matches.
    pub fn events_where(&self, kind: &str, path: &str, val: &str) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{EVENT_SELECT} INDEXED BY events_type WHERE type = ?1
             AND CASE WHEN json_valid(data) THEN json_extract(data, ?2) END = ?3
             ORDER BY stream_seq"
        ))?;
        collect(stmt.query(params![kind, path, val])?)
    }

    /// The newest `limit` events of `kind` on live sessions, newest first.
    pub fn latest_with(&self, kind: &str, limit: usize) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{EVENT_SELECT} WHERE type = ?1
             AND aggregate_id IN (SELECT id FROM sessions)
             ORDER BY stream_seq DESC LIMIT ?2"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        collect(stmt.query(params![kind, limit])?)
    }

    /// Whether an event with this id exists.
    pub fn has(&self, id: &str) -> Result<bool> {
        match self
            .conn
            .query_row("SELECT 1 FROM events WHERE id = ?1", [id], |_| Ok(()))
        {
            Ok(()) => Ok(true),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
            Err(e) => Err(Error::Sqlite(e)),
        }
    }

    /// The aggregates that have at least one event of `kind`.
    pub fn aggregates_with(&self, kind: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT DISTINCT aggregate_id FROM events WHERE type = ?1")?;
        let rows = stmt.query_map([kind], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The aggregate of an event whose id is `{prefix}{aggregate}{suffix}`.
    /// Only ids starting with `prefix` are read, through the id index.
    pub fn owner(&self, prefix: &str, suffix: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT aggregate_id FROM events
             WHERE id >= ?1 AND id < ?1 || char(1114111) AND id = ?1 || aggregate_id || ?2
             LIMIT 1",
        )?;
        let mut rows = stmt.query_map([prefix, suffix], |r| r.get(0))?;
        Ok(rows.next().transpose()?)
    }

    /// Durable events after `cursor`, or a reset when the cursor is below the
    /// retention floor or ahead of this store's head.
    pub fn events_after(&self, cursor: i64, limit: usize) -> Result<Tail> {
        let tx = self.conn.unchecked_transaction()?;
        let head = head(&tx)?;
        let floor = retention_floor(&tx)?;
        if cursor < floor || cursor > head {
            return Ok(Tail::Reset { floor, head });
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let evs = {
            let mut stmt = tx.prepare_cached(&format!(
                "{EVENT_SELECT} WHERE stream_seq > ?1 ORDER BY stream_seq LIMIT ?2"
            ))?;
            collect(stmt.query([cursor, limit])?)?
        };
        tx.commit()?;
        Ok(Tail::Events(evs))
    }

    fn snapshot<T>(&self, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<Snapshot<T>> {
        let tx = self.conn.unchecked_transaction()?;
        let at = head(&tx)?;
        let val = f(&tx)?;
        tx.commit()?;
        Ok(Snapshot { at, val })
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let cur: u32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(cur as usize) {
        if i + 1 == REMOVE_WORKFLOWS_SCHEMA {
            let before = head(&tx)?;
            tx.execute_batch(sql)?;
            if head(&tx)? != before {
                rebuild(&tx)?;
            }
        } else {
            tx.execute_batch(sql)?;
        }
    }
    tx.pragma_update(None, "user_version", MIGRATIONS.len() as u32)?;
    tx.commit()?;
    Ok(())
}

fn rebuild(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "DELETE FROM sessions; DELETE FROM messages; DELETE FROM message_parts; DELETE FROM transcript;
         DELETE FROM grants; DELETE FROM files; UPDATE aggregates SET deleted = 0;",
    )?;
    let mut stmt = tx.prepare(&format!("{EVENT_SELECT} ORDER BY stream_seq"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        project::apply(tx, &event(row)?)?;
    }
    Ok(())
}

fn load_messages(tx: &Transaction<'_>, session_id: &str, after: i64) -> Result<Vec<Message>> {
    let mut msgs = Vec::new();
    let mut idx = HashMap::new();
    let mut stmt = tx.prepare_cached(
        "SELECT id, role, data, created FROM messages
         WHERE session_id = ?1 AND ord > ?2 ORDER BY ord",
    )?;
    let mut rows = stmt.query(params![session_id, after])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        idx.insert(id.clone(), msgs.len());
        msgs.push(Message {
            id,
            session_id: session_id.to_owned(),
            role: row.get(1)?,
            data: serde_json::from_str(&row.get::<_, String>(2)?)?,
            created: row.get(3)?,
            parts: Vec::new(),
        });
    }
    let mut stmt = tx.prepare_cached(
        "SELECT p.message_id, p.id, p.kind, p.data FROM message_parts p
         JOIN messages m ON m.id = p.message_id
         WHERE m.session_id = ?1 AND m.ord > ?2 ORDER BY p.ord",
    )?;
    let mut rows = stmt.query(params![session_id, after])?;
    while let Some(row) = rows.next()? {
        let mid: String = row.get(0)?;
        if let Some(m) = idx.get(&mid).and_then(|&i| msgs.get_mut(i)) {
            m.parts.push(Part {
                id: row.get(1)?,
                kind: row.get(2)?,
                data: serde_json::from_str(&row.get::<_, String>(3)?)?,
            });
        }
    }
    Ok(msgs)
}

// sqlite_sequence keeps the highest stream_seq ever issued, even after pruning.
fn head(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'events'), 0)",
        [],
        |r| r.get(0),
    )?)
}

fn retention_floor(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT coalesce((SELECT value FROM meta WHERE key = 'floor'), 0)",
        [],
        |r| r.get(0),
    )?)
}

fn event(row: &Row<'_>) -> Result<Event> {
    Ok(Event {
        stream_seq: row.get(0)?,
        id: row.get(1)?,
        aggregate_id: row.get(2)?,
        aggregate_seq: row.get(3)?,
        kind: row.get(4)?,
        version: row.get(5)?,
        data: serde_json::from_str(&row.get::<_, String>(6)?)?,
        created: row.get(7)?,
    })
}

fn collect(mut rows: rusqlite::Rows<'_>) -> Result<Vec<Event>> {
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(event(row)?);
    }
    Ok(out)
}

fn session(r: &Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: r.get(0)?,
        parent_id: r.get(1)?,
        title: r.get(2)?,
        directory: r.get(3)?,
        model: r.get(4)?,
        agent: r.get::<_, Option<String>>(5)?.filter(|a| a != "build"),
        status: r.get(6)?,
        created: r.get(7)?,
        updated: r.get(8)?,
        metadata: r
            .get::<_, Option<String>>(9)?
            .and_then(|m| serde_json::from_str(&m).ok()),
        slug: r.get(10)?,
    })
}

// The only unique key an append can violate is the event id: the aggregate
// slot is assigned inside the same write transaction.
fn duplicate(err: rusqlite::Error, id: &str) -> Error {
    match err {
        rusqlite::Error::SqliteFailure(e, _) if e.code == ErrorCode::ConstraintViolation => {
            Error::Duplicate(id.to_owned())
        }
        e => Error::Sqlite(e),
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    // `final_text` runs per step on sessions with thousands of parts; a
    // regression to a full scan would bring the busy-server slowdowns back.
    #[test]
    fn the_final_text_read_plan_walks_an_index_instead_of_scanning() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let plan = store.reader()?.final_text_plan()?;
        assert!(
            plan.first()
                .is_some_and(|d| d.starts_with("SEARCH m USING INDEX messages_session")),
            "{plan:?}"
        );
        for detail in plan {
            assert!(!detail.starts_with("SCAN"), "{detail}");
        }
        Ok(())
    }
}
