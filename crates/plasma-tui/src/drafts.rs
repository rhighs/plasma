//! Best-effort local draft checkpoints for the active session's composer.
//! One TUI owns the store at a time; losing the process releases its lock
//! without a graceful shutdown. Persistence never blocks or alters sending.

use plasma_tui_core::{AppState, Msg, Notice, composer::Snapshot, update};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

const VERSION: u32 = 1;
const MAX_SESSIONS: usize = 64;
const MAX_BYTES: usize = 1024 * 1024;
const INTERVAL: Duration = Duration::from_secs(1);
const NOT_SAVED: &str = "draft couldn't be saved; sending is unaffected";
type Result<T> = std::result::Result<T, &'static str>;

const fn default_version() -> u32 {
    VERSION
}

#[derive(Deserialize, Serialize)]
struct Stored {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    draft: Option<Snapshot>,
}

#[derive(Serialize)]
struct StoredRef<'a> {
    version: u32,
    draft: &'a Snapshot,
}

#[derive(Debug)]
enum ReadError {
    InvalidSession,
    Unreadable,
    Malformed,
    UnsupportedVersion,
    NewerVersion,
}

impl ReadError {
    fn message(&self) -> &'static str {
        match self {
            Self::InvalidSession => NOT_SAVED,
            Self::Unreadable => "saved draft is unreadable; file kept, saving paused",
            Self::Malformed => "saved draft is malformed; file kept, saving paused",
            Self::UnsupportedVersion => "unsupported draft format; file kept, saving paused",
            Self::NewerVersion => "newer draft format; file kept, update Plasma to recover it",
        }
    }

    fn report(self, state: &mut AppState) {
        let notice = Some(Notice::error(self.message()));
        if state.notice != notice {
            state.notice = notice;
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ReadError {}

pub(crate) struct Drafts {
    dir: PathBuf,
    owner: File,
    observed: Option<(String, u64)>,
    /// The observed session's draft as last read from or written to its file.
    written: Option<Snapshot>,
    checked: Option<Instant>,
    paused: bool,
    warned: bool,
}

impl Drop for Drafts {
    fn drop(&mut self) {
        // A concurrently forked child can still hold the descriptor until exec.
        let _ = self.owner.unlock();
    }
}

impl Drafts {
    /// `None` when another client holds the store; that client persists drafts.
    #[cfg(unix)]
    pub(crate) fn open(dir: PathBuf) -> Result<Option<Self>> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|_| "draft directory unavailable")?;
        let metadata = fs::symlink_metadata(&dir).map_err(|_| "draft directory unavailable")?;
        if !metadata.is_dir() || !private(&metadata) {
            return Err("draft directory isn't private; drafts won't be saved");
        }
        let path = dir.join("owner.lock");
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).mode(0o600);
        let owner = match opts.clone().create_new(true).open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                check_file(&path).map_err(|_| "draft lock isn't private")?;
                opts.open(&path).map_err(|_| "draft lock unavailable")?
            }
            Err(_) => return Err("draft lock unavailable"),
        };
        match owner.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(fs::TryLockError::Error(_)) => return Err("draft lock unavailable"),
        }
        Ok(Some(Self {
            dir,
            owner,
            observed: None,
            written: None,
            checked: None,
            paused: false,
            warned: false,
        }))
    }

    #[cfg(not(unix))]
    pub(crate) fn open(_dir: PathBuf) -> Result<Option<Self>> {
        Err("private draft storage is unavailable on this platform")
    }

    fn path(&self, session: &str) -> Option<PathBuf> {
        valid_id(session).then(|| self.dir.join(format!("{session}.json")))
    }

    fn save(&self, session: &str, draft: Option<&Snapshot>) -> io::Result<()> {
        let path = self.path(session).ok_or(io::ErrorKind::InvalidInput)?;
        let Some(snapshot) = draft.filter(|s| !s.is_empty()) else {
            return remove(&path);
        };
        if !valid_snapshot(snapshot) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let bytes = serde_json::to_vec(&StoredRef {
            version: VERSION,
            draft: snapshot,
        })?;
        if bytes.len() > MAX_BYTES {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if !path.exists() {
            self.evict()?;
        }
        let tmp = self.dir.join("checkpoint.tmp");
        remove(&tmp)?;
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let written = opts
            .open(&tmp)
            .and_then(|mut file| file.write_all(&bytes))
            .and_then(|()| fs::rename(&tmp, path));
        if written.is_err() {
            let _ = remove(&tmp);
        }
        written
    }

    fn evict(&self) -> io::Result<()> {
        let mut files: Vec<_> = fs::read_dir(&self.dir)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| Some((fs::symlink_metadata(&path).ok()?.modified().ok()?, path)))
            .collect();
        files.sort();
        let mut excess = (files.len() + 1).saturating_sub(MAX_SESSIONS);
        for (_, path) in files {
            if excess == 0 {
                break;
            }
            if matches!(read(&path), Ok(Some(_))) && remove(&path).is_ok() {
                excess -= 1;
            }
        }
        if excess > 0 {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }

    fn warn(&mut self, state: &mut AppState) -> bool {
        let first = !std::mem::replace(&mut self.warned, true);
        if first {
            state.notice = Some(Notice::error(NOT_SAVED));
        }
        first
    }

    fn observe(&mut self, state: &AppState) {
        self.observed = state
            .active_session()
            .map(|session| (session.to_owned(), state.composer.revision()));
    }

    pub(crate) fn enter(&mut self, state: &mut AppState) {
        self.written = None;
        self.paused = false;
        self.observe(state);
        let Some(session) = state.active_session().map(str::to_owned) else {
            return;
        };
        let Some(path) = self.path(&session) else {
            self.paused = true;
            ReadError::InvalidSession.report(state);
            return;
        };
        let draft = match read(&path) {
            Ok(draft) => draft,
            Err(err) => {
                self.paused = true;
                err.report(state);
                return;
            }
        };
        self.written = draft.clone();
        if let Some(snapshot) = draft
            && state.composer.snapshot().is_empty()
            && restore(state, &session, snapshot)
        {
            self.observe(state);
        }
    }

    fn changed(&self, state: &AppState) -> bool {
        matches!(&self.observed, Some((_, revision)) if *revision != state.composer.revision())
    }

    /// Returns whether a notice was published.
    pub(crate) fn checkpoint(&mut self, state: &mut AppState, now: Instant) -> bool {
        if !self.changed(state) || self.checked.is_some_and(|at| now < at + INTERVAL) {
            return false;
        }
        self.checked = Some(now);
        self.write(state)
    }

    pub(crate) fn flush(&mut self, state: &mut AppState) {
        self.write(state);
    }

    fn write(&mut self, state: &mut AppState) -> bool {
        if self.paused {
            return false;
        }
        let Some((session, _)) = self.observed.clone() else {
            return false;
        };
        let active = state.active_session() == Some(session.as_str());
        let snapshot = if active {
            state.composer.snapshot()
        } else {
            state.composer.saved_snapshot(&session)
        };
        let draft = (!snapshot.is_empty()).then_some(snapshot);
        if active {
            self.observe(state);
        }
        if same(&self.written, &draft) {
            return false;
        }
        if self.save(&session, draft.as_ref()).is_ok() {
            self.written = draft;
            return false;
        }
        self.warn(state)
    }
}

fn check_version(version: u32) -> std::result::Result<(), ReadError> {
    if version > VERSION {
        Err(ReadError::NewerVersion)
    } else if version < VERSION {
        Err(ReadError::UnsupportedVersion)
    } else {
        Ok(())
    }
}

fn read(path: &Path) -> std::result::Result<Option<Snapshot>, ReadError> {
    match check_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ReadError::Unreadable),
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| ReadError::Unreadable)?;
    if bytes.len() > MAX_BYTES {
        return Err(ReadError::Malformed);
    }
    let payload = if bytes.first().is_some_and(u8::is_ascii_digit)
        && let Some(pos) = bytes.iter().position(|&b| b == b'\n')
    {
        let header = std::str::from_utf8(&bytes[..pos]).map_err(|_| ReadError::Malformed)?;
        let version = header.parse::<u32>().map_err(|_| ReadError::Malformed)?;
        check_version(version)?;
        &bytes[pos + 1..]
    } else {
        bytes.as_slice()
    };
    let stored: Stored = serde_json::from_slice(payload).map_err(|_| ReadError::Malformed)?;
    check_version(stored.version)?;
    let Some(snapshot) = stored.draft else {
        return Ok(None);
    };
    if !valid_snapshot(&snapshot) {
        return Err(ReadError::Malformed);
    }
    Ok((!snapshot.is_empty()).then_some(snapshot))
}

/// Whether two drafts hold the same content; the cursor and selection alone
/// aren't worth a write.
fn same(a: &Option<Snapshot>, b: &Option<Snapshot>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same_content(a, b),
        _ => false,
    }
}

fn same_content(a: &Snapshot, b: &Snapshot) -> bool {
    a.editor.text == b.editor.text
        && a.editor.mode == b.editor.mode
        && a.picked == b.picked
        && a.pastes == b.pastes
}

fn restore(state: &mut AppState, session: &str, snapshot: Snapshot) -> bool {
    let missing = snapshot
        .picked
        .iter()
        .any(|(_, absolute)| !Path::new(absolute).is_file());
    let revision = state.composer.revision();
    update(
        state,
        Msg::RestoreDraft {
            session_id: session.to_string(),
            revision,
            snapshot,
        },
    );
    if state.composer.revision() == revision {
        return false;
    }
    if missing {
        state.notice = Some(Notice::error(
            "draft restored, but a picked attachment is missing; review before sending",
        ));
    }
    true
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn valid_snapshot(snapshot: &Snapshot) -> bool {
    snapshot.editor.text.len() <= MAX_BYTES
        && snapshot.picked.len() <= 128
        && snapshot.valid_editor()
        && !snapshot.contains_connection_credentials()
        && snapshot.picked.iter().all(|(name, absolute)| {
            let relative = Path::new(name);
            let path = Path::new(absolute);
            !name.is_empty()
                && !name.chars().any(char::is_control)
                && !absolute.chars().any(char::is_control)
                && relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
                && path.is_absolute()
                && !path.components().any(|c| c == Component::ParentDir)
                && path.ends_with(relative)
        })
}

#[cfg(unix)]
fn private(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.mode() & 0o077 == 0 && metadata.uid() == rustix::process::geteuid().as_raw()
}

fn check_file(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(unix)]
    if metadata.is_file() && private(&metadata) {
        return Ok(());
    }
    #[cfg(not(unix))]
    let _ = metadata;
    Err(io::Error::from(io::ErrorKind::PermissionDenied))
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use plasma_tui_core::Mode;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    struct Store(PathBuf);

    impl Store {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("plasma-drafts-{}-{name}", std::process::id())))
        }
        fn open(&self) -> Result<Drafts> {
            Drafts::open(self.0.clone())?.ok_or("store is owned")
        }
        fn put(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(self.0.join(name))?;
            file.write_all(bytes)
        }
    }

    impl Drop for Store {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn selected(id: &str) -> AppState {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: id.into(),
            },
        );
        state
    }

    #[test]
    fn lock_contention_returns_none_and_drop_releases_lock() -> Test {
        let dir = Store::new("lock");
        let first = dir.open()?;
        assert!(Drafts::open(dir.0.clone())?.is_none());
        drop(first);
        assert!(Drafts::open(dir.0.clone())?.is_some());
        assert_eq!(fs::metadata(&dir.0)?.permissions().mode() & 0o777, 0o700);
        assert_eq!(
            fs::metadata(dir.0.join("owner.lock"))?.permissions().mode() & 0o777,
            0o600
        );
        Ok(())
    }

    #[test]
    fn save_restore_and_clear_round_trip() -> Test {
        let dir = Store::new("roundtrip");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);

        app.composer.set_mode(Mode::Shell);
        app.composer.set_draft("echo ");
        app.composer.paste(&"fold me\n".repeat(22));
        let attachment = dir.0.join("note.txt");
        fs::write(&attachment, b"hi")?;
        app.composer.attach_file(
            "note.txt".into(),
            attachment.to_str().ok_or("temp path")?.into(),
        );
        app.composer.editor_mut().select_left();
        let snapshot = app.composer.snapshot();

        let t0 = Instant::now();
        assert!(!store.checkpoint(&mut app, t0));
        let path = dir.0.join("ses_one.json");
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);

        // Debounced within INTERVAL, saves again after INTERVAL.
        app.composer.set_draft("changed");
        assert!(!store.checkpoint(&mut app, t0 + Duration::from_millis(500)));
        assert_eq!(read(&path)?, Some(snapshot.clone()));

        store.flush(&mut app);
        let updated = app.composer.snapshot();
        assert_eq!(read(&path)?, Some(updated.clone()));
        drop(store);

        let mut store = dir.open()?;
        let mut reopened = selected("ses_one");
        store.enter(&mut reopened);
        assert_eq!(reopened.composer.snapshot(), updated);

        reopened.composer.set_mode(Mode::Prompt);
        reopened.composer.set_draft("echo @note.txt ");
        assert!(reopened.composer.submit("ses_one").is_some());
        assert!(reopened.composer.snapshot().is_empty());
        store.checkpoint(&mut reopened, t0 + Duration::from_secs(2));
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn enter_does_not_overwrite_non_empty_composer() -> Test {
        let dir = Store::new("nonempty");
        let mut store = dir.open()?;
        let mut saved = selected("ses_one");
        store.enter(&mut saved);
        saved.composer.set_draft("saved on disk");
        store.flush(&mut saved);
        drop(store);

        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        app.composer.set_draft("already typed");
        store.enter(&mut app);
        assert_eq!(app.composer.draft(), "already typed");

        // Flush writes the live non-empty composer back to disk.
        store.flush(&mut app);
        assert_eq!(
            read(&dir.0.join("ses_one.json"))?.map(|s| s.editor.text),
            Some("already typed".into())
        );
        Ok(())
    }

    #[test]
    fn enter_reads_legacy_format() -> Test {
        let dir = Store::new("legacy");
        let mut store = dir.open()?;
        let mut app = selected("ses_legacy");
        app.composer.set_draft("from legacy");
        let legacy = serde_json::json!({
            "draft": app.composer.snapshot(),
            "pending": [{ "id": "p1", "snapshot": app.composer.snapshot(), "rejected": false }]
        });
        dir.put("ses_legacy.json", format!("1\n{legacy}").as_bytes())?;

        let mut restored = selected("ses_legacy");
        store.enter(&mut restored);
        assert_eq!(restored.composer.draft(), "from legacy");
        Ok(())
    }

    #[test]
    fn invalid_session_ids_and_malformed_files_do_not_panic() -> Test {
        let dir = Store::new("invalid");
        let mut store = dir.open()?;

        let mut bad_id = selected("../escape");
        store.enter(&mut bad_id);
        bad_id.composer.set_draft("unsaved");
        store.flush(&mut bad_id);
        assert!(!dir.0.parent().ok_or("parent")?.join("escape.json").exists());
        assert!(bad_id.notice.is_some());

        dir.put("ses_bad.json", b"{not valid json")?;
        let mut malformed = selected("ses_bad");
        store.enter(&mut malformed);
        assert!(malformed.composer.draft().is_empty());
        assert!(malformed.notice.is_some());
        malformed.composer.set_draft("keep file untouched");
        store.flush(&mut malformed);
        assert_eq!(fs::read(dir.0.join("ses_bad.json"))?, b"{not valid json");

        dir.put("ses_newer.json", br#"{"version":99,"draft":null}"#)?;
        let mut newer = selected("ses_newer");
        store.enter(&mut newer);
        assert!(newer.notice.is_some());
        Ok(())
    }

    #[test]
    fn session_switch_flushes_previous_and_restores_next() -> Test {
        let dir = Store::new("switch");
        let mut store = dir.open()?;
        let mut first = selected("ses_two");
        store.enter(&mut first);
        first.composer.set_draft("draft two");
        store.flush(&mut first);
        drop(store);

        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("draft one");
        update(
            &mut app,
            Msg::SelectSession {
                session_id: "ses_two".into(),
            },
        );
        store.flush(&mut app);
        store.enter(&mut app);

        assert_eq!(app.composer.draft(), "draft two");
        assert_eq!(
            read(&dir.0.join("ses_one.json"))?.map(|s| s.editor.text),
            Some("draft one".into())
        );
        Ok(())
    }

    #[test]
    fn evicts_oldest_session_past_max_sessions() -> Test {
        let dir = Store::new("evict");
        let mut store = dir.open()?;
        for i in 0..=MAX_SESSIONS {
            let mut app = selected(&format!("ses_{i:03}"));
            store.enter(&mut app);
            app.composer.set_draft(format!("draft {i}"));
            store.flush(&mut app);
        }
        let count = fs::read_dir(&dir.0)?
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "json"))
            .count();
        assert_eq!(count, MAX_SESSIONS);
        Ok(())
    }
}
