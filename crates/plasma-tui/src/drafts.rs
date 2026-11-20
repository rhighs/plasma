//! Private client-side checkpoints. One TUI owns the store at a time; losing
//! the process releases its lock without a graceful shutdown. Persistence is
//! best-effort: a store failure never changes what is sent.

use plasma_tui_core::{AppState, Effect, Msg, Notice, composer::Snapshot, update};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

const VERSION: u32 = 1;
const MAX_SESSIONS: usize = 64;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_PENDING: usize = 8;
const INTERVAL: Duration = Duration::from_secs(1);
const NOT_SAVED: &str = "A draft couldn't be saved; sending is unaffected";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default, Deserialize, Serialize)]
struct Record {
    draft: Option<Snapshot>,
    pending: Vec<Pending>,
}

#[derive(Deserialize, Serialize)]
struct Pending {
    id: String,
    snapshot: Snapshot,
    rejected: bool,
}

pub(crate) struct Drafts {
    dir: PathBuf,
    owner: File,
    observed: Option<(String, u64)>,
    /// The observed session's draft as last read from or written to its file.
    written: Option<Snapshot>,
    checked: Option<Instant>,
    conflict: Option<String>,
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
            .map_err(|_| "Draft directory unavailable")?;
        let metadata = fs::symlink_metadata(&dir).map_err(|_| "Draft directory unavailable")?;
        if !metadata.is_dir() || !private(&metadata) {
            return Err("Draft directory isn't private; drafts won't be saved");
        }
        let path = dir.join("owner.lock");
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).mode(0o600);
        let owner = match opts.clone().create_new(true).open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                check_file(&path).map_err(|_| "Draft lock isn't private")?;
                opts.open(&path).map_err(|_| "Draft lock unavailable")?
            }
            Err(_) => return Err("Draft lock unavailable"),
        };
        match owner.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(fs::TryLockError::Error(_)) => return Err("Draft lock unavailable"),
        }
        Ok(Some(Self {
            dir,
            owner,
            observed: None,
            written: None,
            checked: None,
            conflict: None,
            warned: false,
        }))
    }

    #[cfg(not(unix))]
    pub(crate) fn open(_dir: PathBuf) -> Result<Option<Self>> {
        Err("Private draft storage is unavailable on this platform")
    }

    fn path(&self, session: &str) -> Option<PathBuf> {
        valid_id(session).then(|| self.dir.join(format!("{session}.json")))
    }

    /// An unreadable, malformed or other-version file counts as absent; the
    /// next save replaces it.
    fn load(&self, session: &str) -> Record {
        self.read(session).unwrap_or_default()
    }

    fn read(&self, session: &str) -> Option<Record> {
        let path = self.path(session)?;
        check_file(&path).ok()?;
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
            .ok()?;
        let payload = bytes
            .strip_prefix(format!("{VERSION}\n").as_bytes())
            .filter(|_| bytes.len() <= MAX_BYTES)?;
        let record: Record = serde_json::from_slice(payload).ok()?;
        (record.draft.iter().all(valid_snapshot)
            && record.pending.len() <= MAX_PENDING
            && record
                .pending
                .iter()
                .all(|p| valid_id(&p.id) && valid_snapshot(&p.snapshot)))
        .then_some(record)
    }

    /// Writes what fits in `MAX_BYTES`, dropping the oldest submissions first
    /// and then the draft; `record` is left as written.
    fn save(&self, session: &str, record: &mut Record) -> io::Result<()> {
        let path = self.path(session).ok_or(io::ErrorKind::InvalidInput)?;
        let bytes = loop {
            if record.draft.is_none() && record.pending.is_empty() {
                return remove(&path);
            }
            let bytes = serde_json::to_vec(record)?;
            if bytes.len() + 2 <= MAX_BYTES {
                break bytes;
            }
            if record.pending.is_empty() {
                record.draft = None;
            } else {
                record.pending.remove(0);
            }
        };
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
            .and_then(|mut file| {
                writeln!(file, "{VERSION}")?;
                file.write_all(&bytes)
            })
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
        let excess = (files.len() + 1).saturating_sub(MAX_SESSIONS);
        for (_, path) in files.into_iter().take(excess) {
            let _ = remove(&path);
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

    fn observing(&self, session: &str) -> bool {
        matches!(&self.observed, Some((observed, _)) if observed == session)
    }

    fn observe(&mut self, state: &AppState) {
        self.observed = state
            .active_session()
            .map(|session| (session.to_owned(), state.composer.revision()));
    }

    pub(crate) fn enter(&mut self, state: &mut AppState) -> Vec<Effect> {
        self.conflict = None;
        self.written = None;
        self.observe(state);
        let Some(session) = state.active_session().map(str::to_owned) else {
            return Vec::new();
        };
        let notice_before = state.notice.clone();
        let record = self.load(&session);
        let live = Some(state.composer.snapshot());
        if record.draft.is_some() && !same(&record.draft, &live) {
            if record
                .draft
                .clone()
                .is_some_and(|snapshot| restore(state, &session, snapshot))
            {
                self.observe(state);
            } else {
                self.conflict = Some(session.clone());
                state.notice = Some(Notice::error(
                    "Saved draft kept; it would replace or conflict with a live draft",
                ));
            }
        }
        let checks = checks(&session, &record.pending);
        if !record.pending.is_empty() && state.notice == notice_before {
            let message = if checks.is_empty() {
                "Rejected draft saved; use /recover-draft"
            } else {
                "Checking saved submissions; use /recover-draft to recover a rejected draft"
            };
            state.notice = Some(Notice::info(message));
        }
        self.written = record.draft;
        if self.conflict.is_none() {
            self.write(state);
        }
        checks
    }

    fn changed(&self, state: &AppState) -> bool {
        matches!(&self.observed, Some((session, revision))
            if *revision != state.composer.revision() && self.conflict.as_ref() != Some(session))
    }

    /// Called on every loop iteration, so it only compares revisions until a
    /// write is due. Returns whether it posted a notice.
    pub(crate) fn checkpoint(&mut self, state: &mut AppState, now: Instant) -> bool {
        if !self.changed(state) || self.checked.is_some_and(|at| now < at + INTERVAL) {
            return false;
        }
        self.checked = Some(now);
        self.write(state)
    }

    pub(crate) fn flush(&mut self, state: &mut AppState) {
        if self.changed(state) {
            self.write(state);
        }
    }

    fn write(&mut self, state: &mut AppState) -> bool {
        let Some((session, _)) = self.observed.take() else {
            return false;
        };
        let snapshot = if state.active_session() == Some(session.as_str()) {
            self.observe(state);
            state.composer.snapshot()
        } else {
            state.composer.saved_snapshot(&session)
        };
        let draft = checkpointable(snapshot);
        if same(&self.written, &draft) {
            return false;
        }
        let mut record = self.load(&session);
        record.draft = draft.clone();
        let saved = self.save(&session, &mut record);
        if saved.is_ok() {
            self.written = record.draft;
        }
        (saved.is_err() || self.written != draft) && self.warn(state)
    }

    pub(crate) fn stage(
        &mut self,
        state: &mut AppState,
        effect: &Effect,
        before: Option<&Snapshot>,
    ) {
        let Effect::AdmitPrompt {
            session_id,
            client_id,
            prompt_id,
            text,
            files,
            ..
        } = effect
        else {
            return;
        };
        let snapshot = before.cloned().unwrap_or_else(|| Snapshot {
            editor: plasma_tui_core::Draft {
                text: text.clone(),
                cursor: text.chars().count(),
                ..Default::default()
            },
            picked: files
                .iter()
                .map(|file| (file.path.clone(), file.absolute.clone()))
                .collect(),
            ..Default::default()
        });
        let mut record = self.load(session_id);
        // A retry sends a rejected prompt under a new id; recovering the old
        // record afterwards would invite sending it twice.
        record
            .pending
            .retain(|p| !(p.rejected && sent_text(&p.snapshot) == *text));
        // A resend keeps its id and the snapshot staged the first time.
        if valid_snapshot(&snapshot) && !record.pending.iter().any(|p| p.id == *prompt_id) {
            if record.pending.len() >= MAX_PENDING {
                record.pending.remove(0);
            }
            record.pending.push(Pending {
                id: prompt_id.clone(),
                snapshot,
                rejected: false,
            });
        }
        let observing = self.observing(session_id);
        let live = before.is_some()
            && observing
            && self.conflict.as_ref() != Some(session_id)
            && state.active_session() == Some(session_id.as_str());
        if live {
            record.draft = checkpointable(state.composer.snapshot());
        }
        if self.save(session_id, &mut record).is_err() {
            self.warn(state);
            return;
        }
        if record.pending.iter().any(|p| p.id == *prompt_id) {
            state.composer.set_draft_saved(client_id, true);
        }
        if live {
            self.observe(state);
        }
        if observing {
            self.written = record.draft;
        }
    }

    pub(crate) fn acknowledge(&mut self, state: &mut AppState, msg: &Msg) {
        use plasma_protocol::InputState;
        let found = match msg {
            Msg::PromptAdmitted { client_id, item } => state
                .composer
                .pending()
                .find(|entry| {
                    &entry.client_id == client_id
                        && entry.prompt_id == item.id
                        && entry.session_id == item.session_id
                })
                .map(|entry| (entry.session_id.clone(), entry.prompt_id.clone(), false)),
            Msg::PromptRejected { client_id, .. } => state
                .composer
                .pending()
                .find(|entry| &entry.client_id == client_id)
                .map(|entry| (entry.session_id.clone(), entry.prompt_id.clone(), true)),
            Msg::InputReceiptLoaded(receipt)
                if !state
                    .input_receipts
                    .get(&receipt.request_id)
                    .is_some_and(|previous| {
                        previous.session_id != receipt.session_id
                            || previous.revision > receipt.revision
                    }) =>
            {
                Some((
                    receipt.session_id.clone(),
                    receipt.request_id.clone(),
                    receipt.state == InputState::Rejected && receipt.admission.is_none(),
                ))
            }
            // The server never got it and nothing in this process will send
            // it again, so it becomes recoverable.
            Msg::InputReceiptFailed {
                session_id,
                input_id,
                error: plasma_protocol::Error::NotFound(_),
            } if !state
                .composer
                .pending()
                .any(|entry| &entry.prompt_id == input_id) =>
            {
                Some((session_id.clone(), input_id.clone(), true))
            }
            _ => None,
        };
        let Some((session, id, rejected)) = found else {
            return;
        };
        let mut record = self.load(&session);
        let Some(idx) = record.pending.iter().position(|p| p.id == id) else {
            // The caps or eviction dropped it; without a record to recover,
            // the rejection has to roll back in memory.
            if rejected {
                unsave(state, &id);
            }
            return;
        };
        if rejected {
            if record.pending[idx].rejected {
                return;
            }
            record.pending[idx].rejected = true;
        } else {
            record.pending.remove(idx);
        }
        if self.save(&session, &mut record).is_err() {
            if rejected {
                unsave(state, &id);
            }
            self.warn(state);
        } else if rejected && state.active_session() == Some(session.as_str()) {
            state.notice = Some(Notice::info("Rejected draft saved; use /recover-draft"));
        }
    }

    pub(crate) fn recover(&mut self, state: &mut AppState) -> Result<Vec<Effect>> {
        let session = state
            .active_session()
            .ok_or("No session selected")?
            .to_string();
        let mut record = self.load(&session);
        let Some(idx) = record.pending.iter().position(|p| p.rejected) else {
            if record.pending.is_empty() {
                return Err("No rejected draft to recover");
            }
            state.notice = Some(Notice::info(
                "Checking submission status; unknown submissions aren't restored",
            ));
            return Ok(checks(&session, &record.pending));
        };
        if self.conflict.as_deref() == Some(&session) {
            return Err(
                "Saved draft kept; resolve the existing draft before recovering a submission",
            );
        }
        let snapshot = record.pending.remove(idx).snapshot;
        if !restore(state, &session, snapshot.clone()) {
            return Err("Saved draft kept; it would replace or conflict with a live draft");
        }
        record.draft = Some(snapshot);
        if self.save(&session, &mut record).is_err() {
            self.warn(state);
            return Ok(Vec::new());
        }
        self.observe(state);
        self.written = record.draft;
        Ok(Vec::new())
    }
}

/// Whether two drafts hold the same content; the cursor and selection alone
/// aren't worth a write.
fn same(a: &Option<Snapshot>, b: &Option<Snapshot>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.editor.text == b.editor.text
                && a.editor.mode == b.editor.mode
                && a.picked == b.picked
                && a.pastes == b.pastes
        }
        _ => false,
    }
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
            "Draft restored, but a picked attachment is missing; review before sending",
        ));
    }
    true
}

fn unsave(state: &mut AppState, prompt_id: &str) {
    let client_id = state
        .composer
        .pending()
        .find(|entry| entry.prompt_id == prompt_id)
        .map(|entry| entry.client_id.clone());
    if let Some(client_id) = client_id {
        state.composer.set_draft_saved(&client_id, false);
    }
}

fn sent_text(snapshot: &Snapshot) -> String {
    let mut composer = plasma_tui_core::Composer::default();
    composer.restore_snapshot(snapshot.clone());
    composer.expand(composer.draft())
}

fn checks(session: &str, pending: &[Pending]) -> Vec<Effect> {
    pending
        .iter()
        .filter(|p| !p.rejected)
        .map(|p| Effect::FetchInput {
            session_id: session.to_string(),
            input_id: p.id.clone(),
        })
        .collect()
}

fn checkpointable(snapshot: Snapshot) -> Option<Snapshot> {
    (!snapshot.is_empty() && valid_snapshot(&snapshot)).then_some(snapshot)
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
    use plasma_protocol::{InputIntent, InputReceipt, InputState};
    use plasma_tui_core::Mode;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::time::SystemTime;

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    struct Store(PathBuf);

    impl Store {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("plasma-drafts-{}-{name}", std::process::id())))
        }
        fn open(&self) -> Result<Drafts> {
            Drafts::open(self.0.clone())?.ok_or("store is owned")
        }
        fn put(&self, name: &str, bytes: &[u8]) -> io::Result<File> {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(self.0.join(name))?;
            file.write_all(bytes)?;
            Ok(file)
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

    fn submit(
        store: &mut Drafts,
        app: &mut AppState,
        text: &str,
    ) -> std::result::Result<(String, String), &'static str> {
        app.composer.set_draft(text);
        let before = app.composer.snapshot();
        let effects = update(app, Msg::SubmitPrompt);
        let effect = effects
            .iter()
            .find(|effect| matches!(effect, Effect::AdmitPrompt { .. }))
            .ok_or("prompt wasn't sent")?;
        store.stage(app, effect, Some(&before));
        let Effect::AdmitPrompt {
            client_id,
            prompt_id,
            ..
        } = effect
        else {
            return Err("prompt wasn't sent");
        };
        Ok((client_id.clone(), prompt_id.clone()))
    }

    fn reject(store: &mut Drafts, app: &mut AppState, client_id: String) {
        let msg = Msg::PromptRejected {
            client_id,
            reason: "refused".into(),
        };
        store.acknowledge(app, &msg);
        update(app, msg);
    }

    #[test]
    fn checkpoint_round_trip_preserves_paste_attachment_and_selection() -> Test {
        let dir = Store::new("roundtrip");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_mode(Mode::Shell);
        app.composer.set_draft("echo @missing.txt ");
        let paste = "fold me\n".repeat(22);
        app.composer.paste(&paste);
        let attachment = dir.0.join("missing.txt");
        app.composer.attach_file(
            "missing.txt".into(),
            attachment.to_str().ok_or("temp path")?.into(),
        );
        app.composer.editor_mut().select_left();
        let snapshot = app.composer.snapshot();
        for msg in [
            Msg::ActionCompleted,
            Msg::ActionFailed {
                message: "test failure".into(),
            },
            Msg::PushOverlay {
                overlay: plasma_tui_core::Overlay::Help,
            },
            Msg::PopOverlay,
        ] {
            update(&mut app, msg);
            assert_eq!(app.composer.snapshot(), snapshot);
        }
        update(
            &mut app,
            Msg::SelectSession {
                session_id: "ses_two".into(),
            },
        );
        store.flush(&mut app);
        assert!(store.enter(&mut app).is_empty());
        assert!(app.composer.snapshot().is_empty());
        assert_eq!(fs::metadata(&dir.0)?.permissions().mode() & 0o777, 0o700);
        let file = dir.0.join("ses_one.json");
        assert_eq!(fs::metadata(file)?.permissions().mode() & 0o777, 0o600);
        drop(store);
        let mut store = dir.open()?;
        let mut reopened = selected("ses_one");
        assert!(store.enter(&mut reopened).is_empty());
        assert_eq!(reopened.composer.snapshot(), snapshot);
        assert_eq!(
            reopened.composer.expand(reopened.composer.draft()),
            format!("echo @missing.txt {paste}")
        );
        assert!(reopened.notice.ok_or("notice")?.text.contains("missing"));
        Ok(())
    }

    #[test]
    fn only_a_rejected_matching_request_can_be_recovered() -> Test {
        let dir = Store::new("receipts");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("original");
        let before = app.composer.snapshot();
        let effects = update(&mut app, Msg::SubmitPrompt);
        let effect = effects
            .iter()
            .find(|effect| matches!(effect, Effect::AdmitPrompt { .. }))
            .ok_or("prompt wasn't sent")?;
        store.stage(&mut app, effect, Some(&before));
        let Effect::AdmitPrompt { prompt_id, .. } = effect else {
            return Err("prompt wasn't sent".into());
        };
        app.composer.set_draft("newer unsent");
        store.flush(&mut app);
        drop(store);
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        assert!(
            matches!(&store.enter(&mut app)[..], [Effect::FetchInput { input_id, .. }] if input_id == prompt_id)
        );
        let receipt = |request_id: String, state| {
            Msg::InputReceiptLoaded(InputReceipt {
                session_id: "ses_one".into(),
                request_id,
                revision: 1,
                intent: InputIntent::Steer,
                state,
                admission: None,
                actual_delivery: None,
                message_id: None,
                turn_id: None,
                first_step_id: None,
                reason: None,
            })
        };
        store.acknowledge(&mut app, &receipt("unrelated".into(), InputState::Rejected));
        assert!(matches!(
            &store.recover(&mut app)?[..],
            [Effect::FetchInput { .. }]
        ));
        store.acknowledge(&mut app, &receipt(prompt_id.clone(), InputState::Rejected));
        assert!(store.recover(&mut app).is_err());
        assert_eq!(app.composer.draft(), "newer unsent");
        // If admission is confirmed before recovery, don't offer the draft.
        store.acknowledge(&mut app, &receipt(prompt_id.clone(), InputState::Admitted));
        assert!(store.load("ses_one").pending.is_empty());
        assert_eq!(
            store.load("ses_one").draft.ok_or("draft")?.editor.text,
            "newer unsent"
        );
        assert!(store.recover(&mut app).is_err());

        store.stage(&mut app, effect, None);
        store.acknowledge(&mut app, &receipt(prompt_id.clone(), InputState::Rejected));
        app.composer.clear_draft();
        store.flush(&mut app);
        assert!(store.recover(&mut app)?.is_empty());
        assert_eq!(app.composer.snapshot(), before);
        Ok(())
    }

    #[test]
    fn a_failing_store_never_holds_back_a_prompt_and_warns_once() -> Test {
        let dir = Store::new("failing");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        fs::remove_dir_all(&dir.0)?;
        let (client_id, _) = submit(&mut store, &mut app, "send me anyway")?;
        assert_eq!(app.notice.take(), Some(Notice::error(NOT_SAVED)));
        // Nothing was saved, so the in-memory rollback still applies.
        reject(&mut store, &mut app, client_id);
        assert_eq!(app.composer.draft(), "send me anyway");
        app.notice = None;
        submit(&mut store, &mut app, "and me")?;
        app.composer.set_draft("typing on");
        assert!(!store.checkpoint(&mut app, Instant::now()));
        store.flush(&mut app);
        assert_eq!(app.notice, None);
        Ok(())
    }

    #[test]
    fn a_full_store_evicts_the_oldest_session_files() -> Test {
        let dir = Store::new("evict");
        let mut store = dir.open()?;
        for i in 0..MAX_SESSIONS as u64 {
            dir.put(&format!("old_{i}.json"), b"1\n{}")?
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(i + 1))?;
        }
        for (session, evicted) in [("ses_one", "old_0.json"), ("ses_two", "old_1.json")] {
            let mut app = selected(session);
            store.enter(&mut app);
            app.composer.set_draft("kept");
            store.flush(&mut app);
            assert_eq!(app.notice, None);
            assert!(dir.0.join(format!("{session}.json")).exists());
            assert!(!dir.0.join(evicted).exists());
        }
        assert!(dir.0.join("old_2.json").exists());
        assert!(dir.0.join("owner.lock").exists());
        assert_eq!(fs::read_dir(&dir.0)?.count(), MAX_SESSIONS + 1);
        Ok(())
    }

    #[test]
    fn rejected_submissions_drop_the_oldest_instead_of_refusing_to_send() -> Test {
        let dir = Store::new("pending");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        let mut ids = Vec::new();
        for i in 0..MAX_PENDING + 2 {
            let (client_id, prompt_id) = submit(&mut store, &mut app, &format!("prompt {i}"))?;
            reject(&mut store, &mut app, client_id);
            assert_eq!(app.composer.draft(), "", "saved for /recover-draft");
            ids.push(prompt_id);
        }
        let saved: Vec<_> = store
            .load("ses_one")
            .pending
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(saved, ids[2..]);
        Ok(())
    }

    #[test]
    fn unreadable_records_count_as_absent_and_are_replaced() -> Test {
        let dir = Store::new("version");
        let mut store = dir.open()?;
        let path = dir.0.join("ses_one.json");
        for bytes in [b"1\n{".as_slice(), b"2\n{}", b"\xff"] {
            dir.put("ses_one.json", bytes)?;
            let mut app = selected("ses_one");
            assert!(store.enter(&mut app).is_empty());
            assert_eq!(app.notice, None);
            let (client_id, prompt_id) = submit(&mut store, &mut app, "sent")?;
            assert_eq!(app.notice, None);
            assert_eq!(store.load("ses_one").pending[0].id, prompt_id);
            reject(&mut store, &mut app, client_id);
            assert_eq!(app.composer.draft(), "", "saved for /recover-draft");
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("replaces a file others could read");
        store.flush(&mut app);
        assert_eq!(app.notice, None);
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        assert!(store.load("ses_one").draft.is_some());
        Ok(())
    }

    #[test]
    fn oversized_snapshots_degrade_persistence_only() -> Test {
        let dir = Store::new("size");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        submit(&mut store, &mut app, &"a".repeat(700_000))?;
        let (_, second) = submit(&mut store, &mut app, &"b".repeat(700_000))?;
        let saved: Vec<_> = store
            .load("ses_one")
            .pending
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(saved, std::slice::from_ref(&second));
        let huge = "c".repeat(MAX_BYTES + 1);
        let (client_id, _) = submit(&mut store, &mut app, &huge)?;
        assert_eq!(store.load("ses_one").pending[0].id, second);
        assert!(fs::metadata(dir.0.join("ses_one.json"))?.len() <= MAX_BYTES as u64);
        reject(&mut store, &mut app, client_id);
        assert_eq!(app.composer.draft(), huge);
        store.flush(&mut app);
        assert!(store.load("ses_one").draft.is_none());
        assert_ne!(app.notice, Some(Notice::error(NOT_SAVED)));
        Ok(())
    }

    #[test]
    fn writes_are_debounced_and_skip_cursor_movement() -> Test {
        let dir = Store::new("debounce");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        let path = dir.0.join("ses_one.json");
        let text = |store: &Drafts| store.load("ses_one").draft.map(|draft| draft.editor.text);
        let start = Instant::now();
        app.composer.set_draft("a");
        store.checkpoint(&mut app, start);
        assert_eq!(text(&store).as_deref(), Some("a"));
        app.composer.set_draft("ab");
        store.checkpoint(&mut app, start + INTERVAL / 2);
        assert_eq!(text(&store).as_deref(), Some("a"));
        store.checkpoint(&mut app, start + INTERVAL);
        assert_eq!(text(&store).as_deref(), Some("ab"));

        fs::remove_file(&path)?;
        app.composer.editor_mut().move_left();
        app.composer.editor_mut().select_left();
        store.checkpoint(&mut app, start + INTERVAL * 2);
        store.flush(&mut app);
        assert!(!path.exists(), "moving the cursor wrote the draft again");

        app.composer.set_draft("abc");
        store.checkpoint(&mut app, start + INTERVAL * 2 + INTERVAL / 2);
        assert!(!path.exists());
        store.flush(&mut app);
        assert_eq!(text(&store).as_deref(), Some("abc"));
        Ok(())
    }

    #[test]
    fn an_empty_editor_is_an_empty_draft_in_shell_mode() -> Test {
        let dir = Store::new("shell");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        let (client_id, _) = submit(&mut store, &mut app, "run it again")?;
        reject(&mut store, &mut app, client_id);
        app.composer.set_mode(Mode::Shell);
        store.flush(&mut app);
        assert!(store.load("ses_one").draft.is_none());
        assert!(store.recover(&mut app)?.is_empty());
        assert_eq!(app.composer.draft(), "run it again");

        update(
            &mut app,
            Msg::SelectSession {
                session_id: "ses_two".into(),
            },
        );
        store.flush(&mut app);
        store.enter(&mut app);
        app.composer.set_mode(Mode::Shell);
        store.flush(&mut app);
        assert!(!dir.0.join("ses_two.json").exists());
        Ok(())
    }

    #[test]
    fn a_prompt_the_server_never_got_is_resent_or_becomes_recoverable() -> Test {
        let dir = Store::new("unknown");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        let (client_id, prompt_id) = submit(&mut store, &mut app, "lost in transit")?;
        update(&mut app, Msg::PromptChecking { client_id });
        let missing = || Msg::InputReceiptFailed {
            session_id: "ses_one".into(),
            input_id: prompt_id.clone(),
            error: plasma_protocol::Error::NotFound("unknown".into()),
        };
        store.acknowledge(&mut app, &missing());
        let effects = update(&mut app, missing());
        let [resent @ Effect::AdmitPrompt { prompt_id: id, .. }] = effects.as_slice() else {
            return Err("the prompt wasn't resent".into());
        };
        assert_eq!(id, &prompt_id);
        store.stage(&mut app, resent, None);
        let record = store.load("ses_one");
        assert_eq!(record.pending.len(), 1);
        assert!(!record.pending[0].rejected);

        drop(store);
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        assert!(matches!(
            &store.enter(&mut app)[..],
            [Effect::FetchInput { .. }]
        ));
        store.acknowledge(&mut app, &missing());
        update(&mut app, missing());
        assert!(store.recover(&mut app)?.is_empty());
        assert_eq!(app.composer.draft(), "lost in transit");
        Ok(())
    }

    #[test]
    fn retrying_a_rejected_prompt_drops_its_saved_record() -> Test {
        let dir = Store::new("retry");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("retry ");
        app.composer.paste(&"folded\n".repeat(22));
        let before = app.composer.snapshot();
        let effects = update(&mut app, Msg::SubmitPrompt);
        let [effect @ Effect::AdmitPrompt { client_id, .. }] = effects.as_slice() else {
            return Err("prompt wasn't sent".into());
        };
        store.stage(&mut app, effect, Some(&before));
        reject(&mut store, &mut app, client_id.clone());
        assert!(store.load("ses_one").pending[0].rejected);
        let rejection_id = app
            .transcript
            .messages("ses_one")
            .first()
            .ok_or("missing rejection")?
            .id
            .clone();
        let effects = update(&mut app, Msg::RetryPrompt { rejection_id });
        let [retry @ Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
            return Err("retry wasn't sent".into());
        };
        store.stage(&mut app, retry, None);
        let record = store.load("ses_one");
        assert_eq!(record.pending.len(), 1);
        assert_eq!(&record.pending[0].id, prompt_id);
        assert!(!record.pending[0].rejected);
        assert!(matches!(
            &store.recover(&mut app)?[..],
            [Effect::FetchInput { .. }]
        ));
        assert_eq!(app.composer.draft(), "");
        Ok(())
    }

    #[test]
    fn a_submission_dropped_from_the_store_rolls_back_in_memory() -> Test {
        let dir = Store::new("dropped");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        let mut clients = Vec::new();
        for i in 0..=MAX_PENDING {
            clients.push(submit(&mut store, &mut app, &format!("prompt {i}"))?.0);
        }
        assert_eq!(store.load("ses_one").pending.len(), MAX_PENDING);
        reject(&mut store, &mut app, clients.swap_remove(1));
        assert_eq!(app.composer.draft(), "", "saved for /recover-draft");
        reject(&mut store, &mut app, clients.swap_remove(0));
        assert_eq!(app.composer.draft(), "prompt 0");
        Ok(())
    }

    #[test]
    fn a_second_client_skips_persistence_silently() -> Test {
        let dir = Store::new("owner");
        let _first = dir.open()?;
        assert!(Drafts::open(dir.0.clone())?.is_none());
        Ok(())
    }
}
