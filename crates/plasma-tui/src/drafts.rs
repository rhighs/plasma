//! Private client-side checkpoints. One TUI owns the store at a time; losing
//! the process releases its lock without a graceful shutdown. Persistence is
//! best-effort: a store failure never changes what is sent.

use plasma_tui_core::{AppState, Effect, Msg, Notice, composer::Snapshot, update};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
const DRAFT_CONFLICT: &str = "Saved draft kept; it would replace or conflict with a live draft";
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

#[derive(Debug)]
enum RecordError {
    InvalidSession,
    Unreadable,
    Malformed,
    UnsupportedVersion,
    NewerVersion,
}

impl RecordError {
    fn message(&self) -> &'static str {
        match self {
            Self::InvalidSession => NOT_SAVED,
            Self::Unreadable => "Saved draft is unreadable; file kept, saving paused",
            Self::Malformed => "Saved draft is malformed; file kept, saving paused",
            Self::UnsupportedVersion => "Unsupported draft format; file kept, saving paused",
            Self::NewerVersion => "Newer draft format; file kept, update Plasma to recover it",
        }
    }

    fn report(self, state: &mut AppState) -> bool {
        let notice = Some(Notice::error(self.message()));
        if state.notice == notice {
            return false;
        }
        state.notice = notice;
        true
    }
}

impl std::fmt::Display for RecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for RecordError {}

pub(crate) struct Drafts {
    dir: PathBuf,
    owner: File,
    observed: Option<(String, u64)>,
    /// The observed session's draft as last read from or written to its file.
    written: Option<Snapshot>,
    checked: Option<Instant>,
    conflict: Option<String>,
    needs_read: bool,
    unstaged_drafts: HashMap<(String, String), Snapshot>,
    deferred_admissions: HashMap<String, HashMap<String, Option<Snapshot>>>,
    rollbacks: HashMap<String, Rollback>,
    warned: bool,
}

struct Rollback {
    id: String,
    client_id: String,
    checkpoint: Option<Snapshot>,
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
            needs_read: false,
            unstaged_drafts: HashMap::new(),
            deferred_admissions: HashMap::new(),
            rollbacks: HashMap::new(),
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

    fn load(&self, session: &str) -> std::result::Result<Record, RecordError> {
        let path = self.path(session).ok_or(RecordError::InvalidSession)?;
        read(&path).map(Option::unwrap_or_default)
    }

    fn read_record(
        &mut self,
        state: &mut AppState,
        session: &str,
    ) -> std::result::Result<Record, RecordError> {
        let mut record = self.load(session).inspect_err(|err| {
            if self.observing(session) && !matches!(err, RecordError::InvalidSession) {
                self.needs_read = true;
            }
        })?;
        if let Some(admissions) = self.deferred_admissions.get(session) {
            let len = record.pending.len();
            record.pending.retain(|p| !admissions.contains_key(&p.id));
            let clear = record.draft.as_ref().is_some_and(|draft| {
                admissions
                    .values()
                    .flatten()
                    .any(|before| same_content(before, draft))
            });
            if clear {
                record.draft = None;
                if self.observing(session) {
                    self.needs_read = true;
                }
            }
            if (!clear && len == record.pending.len()) || self.save(session, &mut record).is_ok() {
                self.deferred_admissions.remove(session);
            } else {
                self.warn(state);
            }
        }
        Ok(record)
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

    fn observing(&self, session: &str) -> bool {
        matches!(&self.observed, Some((observed, _)) if observed == session)
    }

    fn observe(&mut self, state: &AppState) {
        self.observed = state
            .active_session()
            .map(|session| (session.to_owned(), state.composer.revision()));
    }

    fn track_rollback(&mut self, state: &AppState, session: &str, id: &str) {
        let empty = if state.active_session() == Some(session) {
            state.composer.draft().is_empty()
        } else {
            state.composer.saved_snapshot(session).is_empty()
        };
        if empty
            && let Some(entry) = state
                .composer
                .pending()
                .find(|entry| entry.session_id == session && entry.prompt_id == id)
        {
            self.rollbacks.insert(
                session.to_owned(),
                Rollback {
                    id: id.to_owned(),
                    client_id: entry.client_id.clone(),
                    checkpoint: None,
                },
            );
        }
    }

    fn unstaged_checkpoint(&self, session: &str, draft: &Option<Snapshot>) -> bool {
        draft.as_ref().is_some_and(|draft| {
            self.unstaged_drafts
                .iter()
                .any(|((owner, _), saved)| owner == session && same_content(saved, draft))
        })
    }

    /// The draft slot now belongs to this write, not to any earlier submission.
    fn replaced_checkpoint(&mut self, state: &AppState, session: &str, draft: &Option<Snapshot>) {
        self.unstaged_drafts
            .retain(|(owner, _), _| owner != session);
        if let Some(rollback) = self.rollbacks.get_mut(session) {
            rollback.checkpoint =
                if state.composer.draft_rollback(session) == Some(rollback.id.as_str()) {
                    draft.clone()
                } else {
                    None
                };
        }
    }

    pub(crate) fn enter(&mut self, state: &mut AppState) -> Vec<Effect> {
        self.conflict = None;
        self.needs_read = false;
        self.written = None;
        self.observe(state);
        let Some(session) = state.active_session().map(str::to_owned) else {
            return Vec::new();
        };
        let notice_before = state.notice.clone();
        let record = match self.read_record(state, &session) {
            Ok(record) => record,
            Err(err) => {
                err.report(state);
                return Vec::new();
            }
        };
        self.reconcile_draft(state, &session, &record.draft);
        let checks = checks(state, &session, &record.pending);
        if !record.pending.is_empty() && state.notice == notice_before {
            if record.pending.iter().all(|pending| pending.rejected) {
                state.notice = Some(Notice::info("Rejected draft saved; use /recover-draft"));
            } else {
                state.set_saved_input_notice(
                    &session,
                    unresolved_ids(&record.pending),
                    plasma_tui_core::app::CHECKING_SAVED_INPUTS,
                );
            }
        }
        self.written = record.draft;
        if self.conflict.is_none() {
            self.write(state);
        }
        checks
    }

    fn needs_reconcile(&self, session: &str, draft: &Option<Snapshot>) -> bool {
        self.needs_read || self.conflict.as_deref() == Some(session) || !same(&self.written, draft)
    }

    fn reconcile_draft(
        &mut self,
        state: &mut AppState,
        session: &str,
        draft: &Option<Snapshot>,
    ) -> bool {
        self.needs_read = false;
        self.conflict = None;
        // A matching checkpoint was submitted while the file was unreadable.
        // Keep it on disk until we can replace it, but never restore it as unsent.
        if self.unstaged_checkpoint(session, draft) {
            return false;
        }
        let live = Some(state.composer.snapshot());
        if let Some(snapshot) = draft
            && !same(draft, &live)
        {
            if restore(state, session, snapshot.clone()) {
                self.observe(state);
                return true;
            }
            self.conflict = Some(session.to_owned());
            let notice = Some(Notice::error(DRAFT_CONFLICT));
            if state.notice != notice {
                state.notice = notice;
                return true;
            }
        }
        false
    }

    fn changed(&self, state: &AppState) -> bool {
        matches!(&self.observed, Some((session, revision))
            if *revision != state.composer.revision() || self.needs_read
                || self.deferred_admissions.contains_key(session))
    }

    /// Returns whether the composer or notice changed.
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
        let Some((session, _)) = self.observed.clone() else {
            return false;
        };
        let active = state.active_session() == Some(session.as_str());
        let snapshot = if active {
            state.composer.snapshot()
        } else {
            state.composer.saved_snapshot(&session)
        };
        let mut draft = checkpointable(snapshot);
        if same(&self.written, &draft)
            && !self.needs_read
            && self.conflict.as_deref() != Some(&session)
            && !self.deferred_admissions.contains_key(&session)
        {
            // The bytes can match even when an edit has changed who owns them.
            if draft.is_some() {
                self.replaced_checkpoint(state, &session, &draft);
            }
            if active {
                self.observe(state);
            }
            return false;
        }
        let mut record = match self.read_record(state, &session) {
            Ok(record) => record,
            Err(err) => return err.report(state),
        };
        if active {
            self.observe(state);
        }
        let unstaged = self.unstaged_checkpoint(&session, &record.draft);
        let mut changed = false;
        if self.needs_reconcile(&session, &record.draft) {
            if active {
                changed = self.reconcile_draft(state, &session, &record.draft);
                self.written = record.draft.clone();
                if self.conflict.is_some() {
                    return changed;
                }
                draft = checkpointable(state.composer.snapshot());
            } else if !unstaged && record.draft.is_some() && !same(&record.draft, &draft) {
                return false;
            }
        }
        if unstaged && draft.is_none() {
            return changed;
        }
        if same(&record.draft, &draft) {
            if draft.is_some() {
                self.replaced_checkpoint(state, &session, &record.draft);
            }
            return changed;
        }
        record.draft = draft.clone();
        let saved = self.save(&session, &mut record);
        if saved.is_ok() {
            self.replaced_checkpoint(state, &session, &record.draft);
            self.written = record.draft;
        }
        ((saved.is_err() || self.written != draft) && self.warn(state)) || changed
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
        let live = self.observing(session_id)
            && state.active_session() == Some(session_id.as_str())
            && before.is_some();
        let mut record = match self.read_record(state, session_id) {
            Ok(record) => record,
            Err(err) => {
                if live
                    && valid_id(session_id)
                    && valid_id(prompt_id)
                    && let Some(snapshot) = self.written.as_ref().filter(|written| {
                        before.is_some_and(|before| same_content(written, before))
                    })
                {
                    self.unstaged_drafts
                        .insert((session_id.clone(), prompt_id.clone()), snapshot.clone());
                }
                err.report(state);
                return;
            }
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
        let replace = live
            && (!self.needs_reconcile(session_id, &record.draft)
                || record.draft.is_none()
                || same(&record.draft, &before.cloned()));
        if replace {
            record.draft = checkpointable(state.composer.snapshot());
        } else if live {
            self.needs_read = true;
        }
        if self.save(session_id, &mut record).is_err() {
            self.warn(state);
            return;
        }
        if record.pending.iter().any(|p| p.id == *prompt_id) {
            state.composer.set_draft_saved(client_id, true);
        }
        if replace {
            self.replaced_checkpoint(state, session_id, &record.draft);
            self.conflict = None;
            self.needs_read = false;
            self.observe(state);
            self.written = record.draft;
        }
    }

    pub(crate) fn acknowledge(&mut self, state: &mut AppState, msg: &Msg) {
        // HTTP results must still own their slot before touching disk.
        let fetched = match msg {
            Msg::InputReceiptFetched { token, receipt } => {
                if !state.owns_input_lookup(&receipt.session_id, &receipt.request_id, *token) {
                    return;
                }
                Some(Msg::InputReceiptLoaded(receipt.clone()))
            }
            Msg::InputReceiptAbsent {
                token,
                session_id,
                input_id,
            } if !state.owns_input_lookup(session_id, input_id, *token) => return,
            _ => None,
        };
        let msg = fetched.as_ref().unwrap_or(msg);
        // Absence can resolve a saved draft without publishing to a different view.
        if let Msg::InputReceiptAbsent {
            session_id,
            input_id,
            ..
        } = msg
            && (state.active_session() != Some(session_id.as_str())
                || !state
                    .input_fetches
                    .get(input_id)
                    .is_some_and(|(_, _, foreground)| *foreground))
        {
            let notice = state.notice.take();
            self.acknowledge_input(state, msg);
            state.notice = notice;
        } else {
            self.acknowledge_input(state, msg);
        }
    }

    fn acknowledge_input(&mut self, state: &mut AppState, msg: &Msg) {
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
                .map(|entry| (entry.session_id.clone(), entry.prompt_id.clone(), false))
                .or_else(|| {
                    self.rollbacks
                        .get(&item.session_id)
                        .filter(|r| &r.client_id == client_id && r.id == item.id)
                        .map(|_| (item.session_id.clone(), item.id.clone(), false))
                }),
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
            Msg::InputReceiptAbsent {
                session_id,
                input_id,
                ..
            } if state
                .input_fetches
                .get(input_id)
                .is_some_and(|(owner, _, _)| owner == session_id)
                && state
                    .input_receipts
                    .get(input_id)
                    .is_none_or(|receipt| &receipt.session_id != session_id)
                && !state.composer.pending().any(|entry| {
                    &entry.prompt_id == input_id && &entry.session_id == session_id
                }) =>
            {
                Some((session_id.clone(), input_id.clone(), true))
            }
            _ => None,
        };
        let Some((session, id, rejected)) = found else {
            return;
        };
        if !rejected {
            let rollback = if self.rollbacks.get(&session).is_some_and(|r| r.id == id) {
                self.rollbacks.remove(&session)
            } else {
                None
            };
            state.composer.clear_rollback(&session, &id);
            if valid_id(&session) && valid_id(&id) {
                let snapshot = self
                    .unstaged_drafts
                    .remove(&(session.clone(), id.clone()))
                    .or_else(|| rollback.and_then(|rollback| rollback.checkpoint));
                self.deferred_admissions
                    .entry(session.clone())
                    .or_default()
                    .entry(id.clone())
                    .or_insert(snapshot);
            }
        }
        let mut record = match self.read_record(state, &session) {
            Ok(record) => record,
            Err(err) => {
                if rejected {
                    self.track_rollback(state, &session, &id);
                    unsave(state, &id);
                }
                if state.active_session() == Some(session.as_str()) {
                    err.report(state);
                }
                return;
            }
        };
        if !rejected {
            return;
        }
        let Some(idx) = record.pending.iter().position(|p| p.id == id) else {
            // Without a saved submission to recover, roll back in memory.
            self.track_rollback(state, &session, &id);
            unsave(state, &id);
            return;
        };
        if record.pending[idx].rejected {
            return;
        }
        record.pending[idx].rejected = true;
        if self.save(&session, &mut record).is_err() {
            self.track_rollback(state, &session, &id);
            unsave(state, &id);
            self.warn(state);
        } else if state.active_session() == Some(session.as_str()) {
            state.notice = Some(Notice::info("Rejected draft saved; use /recover-draft"));
        }
    }

    pub(crate) fn recover(&mut self, state: &mut AppState) -> Result<Vec<Effect>> {
        let session = state
            .active_session()
            .ok_or("No session selected")?
            .to_string();
        let mut record = self
            .read_record(state, &session)
            .map_err(|err| err.message())?;
        if self.needs_reconcile(&session, &record.draft) {
            let reconciled = self.reconcile_draft(state, &session, &record.draft);
            self.written = record.draft.clone();
            if self.conflict.is_some() {
                return Err(DRAFT_CONFLICT);
            }
            if reconciled {
                return Ok(checks(state, &session, &record.pending));
            }
        }
        let Some(idx) = record.pending.iter().position(|p| p.rejected) else {
            if record.pending.is_empty() {
                return Err("No rejected draft to recover");
            }
            let effects = checks(state, &session, &record.pending);
            state.set_saved_input_notice(
                &session,
                unresolved_ids(&record.pending),
                plasma_tui_core::app::CHECKING_INPUT_RECOVERY,
            );
            return Ok(effects);
        };
        let snapshot = record.pending.remove(idx).snapshot;
        if !restore(state, &session, snapshot.clone()) {
            return Err(DRAFT_CONFLICT);
        }
        record.draft = Some(snapshot);
        if self.save(&session, &mut record).is_err() {
            self.warn(state);
            return Ok(Vec::new());
        }
        self.replaced_checkpoint(state, &session, &record.draft);
        self.observe(state);
        self.written = record.draft;
        Ok(Vec::new())
    }
}

fn read(path: &Path) -> std::result::Result<Option<Record>, RecordError> {
    match check_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(RecordError::Unreadable),
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| RecordError::Unreadable)?;
    let mut parts = bytes.splitn(2, |&b| b == b'\n');
    let header = parts.next().ok_or(RecordError::Malformed)?;
    let payload = parts.next().ok_or(RecordError::Malformed)?;
    let version = std::str::from_utf8(header)
        .ok()
        .and_then(|header| header.parse::<u32>().ok())
        .filter(|v| v.to_string().as_bytes() == header)
        .ok_or(RecordError::Malformed)?;
    if version > VERSION {
        return Err(RecordError::NewerVersion);
    }
    if version < VERSION {
        return Err(RecordError::UnsupportedVersion);
    }
    if bytes.len() > MAX_BYTES {
        return Err(RecordError::Malformed);
    }
    let record: Record = serde_json::from_slice(payload).map_err(|_| RecordError::Malformed)?;
    (record.draft.iter().all(valid_snapshot)
        && record.pending.len() <= MAX_PENDING
        && record
            .pending
            .iter()
            .all(|p| valid_id(&p.id) && valid_snapshot(&p.snapshot)))
    .then_some(Some(record))
    .ok_or(RecordError::Malformed)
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

fn unresolved_ids(pending: &[Pending]) -> Vec<String> {
    pending
        .iter()
        .filter(|p| !p.rejected)
        .map(|p| p.id.clone())
        .collect()
}

fn checks(state: &mut AppState, session: &str, pending: &[Pending]) -> Vec<Effect> {
    update(
        state,
        Msg::CheckSavedInputs {
            session_id: session.to_string(),
            input_ids: unresolved_ids(pending),
        },
    )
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

    fn connection(app: &mut AppState, status: plasma_tui_core::ConnectionStatus) -> Vec<Effect> {
        update(
            app,
            Msg::Connection {
                status,
                attempt: 0,
                error: None,
            },
        )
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
                session_id: None,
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
        assert!(store.enter(&mut app).is_empty());
        assert!(connection(&mut app, plasma_tui_core::ConnectionStatus::Connected)
            .iter()
            .any(|effect| matches!(effect, Effect::FetchInput { input_id, .. } if input_id == prompt_id)));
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
        assert!(
            store.recover(&mut app)?.is_empty(),
            "lookup already in flight"
        );
        store.acknowledge(&mut app, &receipt(prompt_id.clone(), InputState::Rejected));
        assert!(store.recover(&mut app).is_err());
        assert_eq!(app.composer.draft(), "newer unsent");
        // If admission is confirmed before recovery, don't offer the draft.
        let admitted = receipt(prompt_id.clone(), InputState::Admitted);
        store.acknowledge(&mut app, &admitted);
        // Mirror the runtime's SSE path: apply the receipt without completing the GET.
        let Msg::InputReceiptLoaded(positive) = admitted else {
            unreachable!()
        };
        let event = serde_json::from_value(serde_json::json!({
            "id": "positive", "type": "session.input.updated", "created": 1000.0,
            "data": positive,
        }))?;
        update(&mut app, Msg::Event(Box::new(event)));
        let absent = Msg::InputReceiptAbsent {
            token: app.input_fetches[prompt_id].1,
            session_id: "ses_one".into(),
            input_id: prompt_id.clone(),
        };
        app.notice = Some(Notice::info("keep this notice"));
        store.acknowledge(&mut app, &absent);
        assert!(update(&mut app, absent).is_empty());
        assert_eq!(app.notice, Some(Notice::info("keep this notice")));
        assert!(store.load("ses_one")?.pending.is_empty());
        assert_eq!(
            store.load("ses_one")?.draft.ok_or("draft")?.editor.text,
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
            dir.put(&format!("old_{i}.json"), b"1\n{\"pending\":[]}")?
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
            .load("ses_one")?
            .pending
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(saved, ids[2..]);
        Ok(())
    }

    #[test]
    fn invalid_records_survive_checkpoint_submission_recovery_and_reopen() -> Test {
        let dir = Store::new("version");
        let mut store = dir.open()?;
        let path = dir.0.join("ses_one.json");
        for (bytes, reason) in [
            (b"1\n{".as_slice(), "malformed"),
            (b"1\n{}".as_slice(), "malformed"),
            (b"2\n{}".as_slice(), "Newer"),
            (b"\xff".as_slice(), "malformed"),
        ] {
            dir.put("ses_one.json", bytes)?;
            let mut app = selected("ses_one");
            assert!(store.enter(&mut app).is_empty());
            let notice = app.notice.take().ok_or("missing saved draft notice")?;
            assert!(notice.error && notice.text.contains(reason) && notice.text.contains("kept"));

            app.composer.set_draft("live draft");
            assert!(store.checkpoint(&mut app, Instant::now()));
            assert_eq!(fs::read(&path)?, bytes);
            assert!(matches!(store.recover(&mut app), Err(err) if err.contains(reason)));
            assert_eq!(app.composer.draft(), "live draft");

            let (client_id, _) = submit(&mut store, &mut app, "sent")?;
            reject(&mut store, &mut app, client_id);
            assert_eq!(app.composer.draft(), "sent", "rolls back in memory");
            app.composer.clear_draft();
            store.flush(&mut app);
            assert_eq!(fs::read(&path)?, bytes);

            drop(store);
            store = dir.open()?;
            let mut app = selected("ses_one");
            assert!(store.enter(&mut app).is_empty());
            assert!(app.composer.snapshot().is_empty());
            assert!(matches!(store.recover(&mut app), Err(err) if err.contains(reason)));
        }
        Ok(())
    }

    #[test]
    fn nonprivate_records_are_not_opened_or_replaced() -> Test {
        let dir = Store::new("nonprivate");
        let mut store = dir.open()?;
        let path = dir.0.join("ses_one.json");
        let bytes = b"1\n{\"pending\":[]}";
        dir.put("ses_one.json", bytes)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("private draft");
        store.flush(&mut app);
        assert!(matches!(store.recover(&mut app), Err(err) if err.contains("unreadable")));
        assert_eq!(fs::read(&path)?, bytes);
        Ok(())
    }

    #[test]
    fn checkpoint_reconciles_a_repaired_draft_before_writing() -> Test {
        let dir = Store::new("repair-checkpoint");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("saved unsent");
        store.flush(&mut app);
        let path = dir.0.join("ses_one.json");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;

        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("live unsent");
        let now = Instant::now();
        store.checkpoint(&mut app, now);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        assert!(store.checkpoint(&mut app, now + INTERVAL));
        assert_eq!(app.composer.draft(), "live unsent");
        assert_eq!(
            store.load("ses_one")?.draft.ok_or("draft")?.editor.text,
            "saved unsent"
        );
        app.composer.clear_draft();
        store.flush(&mut app);
        assert_eq!(app.composer.draft(), "saved unsent");
        app.composer.set_draft("edited saved draft");
        store.flush(&mut app);
        assert_eq!(
            store.load("ses_one")?.draft.ok_or("draft")?.editor.text,
            "edited saved draft"
        );
        Ok(())
    }

    #[test]
    fn recovery_does_not_replace_an_unsent_draft_in_a_repaired_record() -> Test {
        let dir = Store::new("repair-recover");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        let (client_id, _) = submit(&mut store, &mut app, "rejected prompt")?;
        reject(&mut store, &mut app, client_id);
        app.composer.set_draft("saved unsent");
        store.flush(&mut app);
        let path = dir.0.join("ses_one.json");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;

        let mut app = selected("ses_one");
        store.enter(&mut app);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        assert!(store.recover(&mut app)?.is_empty());
        assert_eq!(app.composer.draft(), "saved unsent");
        assert!(store.recover(&mut app).is_err());
        assert_eq!(store.load("ses_one")?.pending.len(), 1);
        Ok(())
    }

    #[test]
    fn submission_preserves_an_unsent_draft_in_a_repaired_record() -> Test {
        let dir = Store::new("repair-stage");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("saved unsent");
        store.flush(&mut app);
        let path = dir.0.join("ses_one.json");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;

        let mut app = selected("ses_one");
        store.enter(&mut app);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let (_, prompt_id) = submit(&mut store, &mut app, "different prompt")?;
        let record = store.load("ses_one")?;
        assert_eq!(record.draft.ok_or("draft")?.editor.text, "saved unsent");
        assert_eq!(record.pending[0].id, prompt_id);
        store.flush(&mut app);
        assert_eq!(app.composer.draft(), "saved unsent");
        Ok(())
    }

    #[test]
    fn admission_seen_while_unreadable_prunes_the_repaired_rejected_record() -> Test {
        let dir = Store::new("repair-admission");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        let (client_id, prompt_id) = submit(&mut store, &mut app, "later admitted")?;
        reject(&mut store, &mut app, client_id);
        let (client_id, _) = submit(&mut store, &mut app, "still rejected")?;
        reject(&mut store, &mut app, client_id);
        let path = dir.0.join("ses_one.json");
        let bytes = fs::read(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;

        let msg = Msg::InputReceiptLoaded(InputReceipt {
            session_id: "ses_one".into(),
            request_id: prompt_id,
            revision: 1,
            intent: InputIntent::Steer,
            state: InputState::Admitted,
            admission: None,
            actual_delivery: None,
            message_id: None,
            turn_id: None,
            first_step_id: None,
            reason: None,
        });
        store.acknowledge(&mut app, &msg);
        update(&mut app, msg);
        assert_eq!(fs::read(&path)?, bytes);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        assert!(store.recover(&mut app)?.is_empty());
        assert_eq!(app.composer.draft(), "still rejected");
        assert!(store.load("ses_one")?.pending.is_empty());
        Ok(())
    }

    #[test]
    fn repair_before_admission_does_not_restore_the_submitted_checkpoint() -> Test {
        let dir = Store::new("repair-before-admission");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        assert!(store.enter(&mut app).is_empty());
        let (_, other_id) = submit(&mut store, &mut app, "another pending prompt")?;
        app.composer.set_draft("submitted prompt");
        store.flush(&mut app);
        let path = dir.0.join("ses_one.json");
        let bytes = fs::read(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;

        let (_, prompt_id) = submit(&mut store, &mut app, "submitted prompt")?;
        assert!(app.composer.snapshot().is_empty());
        assert_eq!(fs::read(&path)?, bytes);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        store.checkpoint(&mut app, Instant::now());
        assert!(app.composer.snapshot().is_empty());
        assert_eq!(fs::read(&path)?, bytes);

        let msg = admitted("ses_one", prompt_id);
        store.acknowledge(&mut app, &msg);
        assert!(update(&mut app, msg).is_empty());
        store.flush(&mut app);
        assert!(app.composer.snapshot().is_empty());
        let record = store.load("ses_one")?;
        assert!(record.draft.is_none());
        assert_eq!(record.pending.len(), 1);
        assert_eq!(record.pending[0].id, other_id);
        Ok(())
    }

    fn admitted(session: &str, prompt_id: String) -> Msg {
        Msg::InputReceiptLoaded(InputReceipt {
            session_id: session.into(),
            request_id: prompt_id,
            revision: 1,
            intent: InputIntent::Steer,
            state: InputState::Admitted,
            admission: None,
            actual_delivery: None,
            message_id: None,
            turn_id: None,
            first_step_id: None,
            reason: None,
        })
    }

    #[test]
    fn admission_while_unreadable_discards_only_the_unchanged_rollback() -> Test {
        for (session, checkpoint, edit, repaired) in [
            ("staged", None, None, None),
            ("staged_edited", None, Some("keep my edits"), None),
            ("staged_retyped", None, Some("later admitted"), None),
            ("unstaged", Some("later admitted"), None, None),
            (
                "unstaged_retyped",
                Some("later admitted"),
                Some("later admitted"),
                None,
            ),
            (
                "unstaged_edited",
                Some("later admitted"),
                Some("keep my edits"),
                None,
            ),
            (
                "different_checkpoint",
                Some("different unsent draft"),
                None,
                Some("different unsent draft"),
            ),
        ] {
            let dir = Store::new(session);
            let mut store = dir.open()?;
            let mut app = selected(session);
            store.enter(&mut app);
            let path = dir.0.join(format!("{session}.json"));
            if let Some(text) = checkpoint {
                app.composer.set_draft(text);
                store.flush(&mut app);
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
            }
            let (client_id, prompt_id) = submit(&mut store, &mut app, "later admitted")?;
            let bytes = fs::read(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;

            reject(&mut store, &mut app, client_id);
            assert_eq!(app.composer.draft(), "later admitted");
            if let Some(text) = edit {
                app.composer.clear_draft();
                app.composer.set_draft(text);
            }
            let msg = admitted(session, prompt_id);
            store.acknowledge(&mut app, &msg);
            update(&mut app, msg);
            assert_eq!(app.composer.draft(), edit.unwrap_or_default());
            assert_eq!(fs::read(&path)?, bytes);

            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            store.flush(&mut app);
            let expected = edit.or(repaired);
            assert_eq!(app.composer.draft(), expected.unwrap_or_default());
            let record = store.load(session)?;
            assert!(record.pending.is_empty());
            assert_eq!(
                record.draft.as_ref().map(|d| d.editor.text.as_str()),
                expected
            );
        }
        Ok(())
    }

    #[test]
    fn late_admission_preserves_retyped_checkpoint_after_restart() -> Test {
        const SESSION: &str = "ses_one";
        const TEXT: &str = "later admitted";

        for (name, retype, reread) in [
            ("retyped-cached", true, false),
            ("retyped-reread", true, true),
            ("unchanged-rollback", false, false),
        ] {
            let dir = Store::new(name);
            let mut store = dir.open()?;
            let mut app = selected(SESSION);
            assert!(store.enter(&mut app).is_empty());
            let (client_id, prompt_id) = submit(&mut store, &mut app, TEXT)?;
            let path = dir.0.join(format!("{SESSION}.json"));
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;

            reject(&mut store, &mut app, client_id);
            assert_eq!(
                app.composer.draft_rollback(SESSION),
                Some(prompt_id.as_str())
            );
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            store.flush(&mut app);
            let record = store.load(SESSION)?;
            assert_eq!(
                record.draft.as_ref().map(|d| d.editor.text.as_str()),
                Some(TEXT)
            );
            assert_eq!(record.pending.len(), 1);
            assert_eq!(record.pending[0].id, prompt_id);

            if retype {
                app.composer.clear_draft();
                app.composer.set_draft(TEXT);
                assert_eq!(app.composer.draft_rollback(SESSION), None);
            }
            let bytes = fs::read(&path)?;
            if reread {
                // A known read failure bypasses the cache on the repair flush.
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
                assert!(store.read_record(&mut app, SESSION).is_err());
                assert_eq!(fs::read(&path)?, bytes);
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            }
            store.flush(&mut app);
            assert_eq!(fs::read(&path)?, bytes);
            // Check before switching: the outgoing flush could otherwise fix ownership.
            assert_eq!(
                store.rollbacks[SESSION].checkpoint.is_some(),
                !retype,
                "{name}"
            );

            update(
                &mut app,
                Msg::SelectSession {
                    session_id: "ses_two".into(),
                },
            );
            store.flush(&mut app);
            assert!(store.enter(&mut app).is_empty());
            assert_eq!(app.active_session(), Some("ses_two"));

            let msg = admitted(SESSION, prompt_id);
            store.acknowledge(&mut app, &msg);
            assert!(update(&mut app, msg).is_empty());
            assert!(app.composer.snapshot().is_empty());
            let expected = if retype { TEXT } else { "" };
            assert_eq!(app.composer.saved_snapshot(SESSION).editor.text, expected);

            drop(store);
            let mut store = dir.open()?;
            let mut reopened = selected(SESSION);
            assert!(store.enter(&mut reopened).is_empty());
            assert_eq!(reopened.composer.draft(), expected);
            assert!(store.load(SESSION)?.pending.is_empty());
        }
        Ok(())
    }

    #[test]
    fn clearing_a_live_draft_does_not_delete_an_unreadable_checkpoint() -> Test {
        let dir = Store::new("clear-invalid");
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("first checkpoint");
        store.flush(&mut app);
        assert!(store.load("ses_one")?.draft.is_some());

        let bytes = b"2\n{}";
        dir.put("ses_one.json", bytes)?;
        app.composer.clear_draft();
        store.flush(&mut app);
        let path = dir.0.join("ses_one.json");
        assert_eq!(fs::read(&path)?, bytes);
        assert!(app.notice.ok_or("missing saved draft notice")?.error);
        Ok(())
    }

    #[test]
    fn eviction_preserves_invalid_records_without_growing_the_store() -> Test {
        let dir = Store::new("evict-invalid");
        let mut store = dir.open()?;
        let malformed = b"1\n{";
        let newer = b"2\n{}";
        for i in 0..MAX_SESSIONS {
            let bytes = if i == 0 { malformed.as_slice() } else { newer };
            dir.put(&format!("old_{i}.json"), bytes)?
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(i as u64 + 1))?;
        }

        let mut app = selected("ses_one");
        store.enter(&mut app);
        app.composer.set_draft("new draft");
        store.flush(&mut app);
        assert_eq!(app.notice, Some(Notice::error(NOT_SAVED)));
        assert!(!dir.0.join("ses_one.json").exists());
        assert_eq!(fs::read_dir(&dir.0)?.count(), MAX_SESSIONS + 1);

        dir.put("old_2.json", b"1\n{\"pending\":[]}")?;
        app.composer.set_draft("save after making space");
        store.flush(&mut app);
        assert!(dir.0.join("ses_one.json").exists());
        assert!(!dir.0.join("old_2.json").exists());
        assert_eq!(fs::read_dir(&dir.0)?.count(), MAX_SESSIONS + 1);
        for i in (0..MAX_SESSIONS).filter(|&i| i != 2) {
            let bytes = if i == 0 { malformed.as_slice() } else { newer };
            assert_eq!(fs::read(dir.0.join(format!("old_{i}.json")))?, bytes);
        }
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
            .load("ses_one")?
            .pending
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(saved, std::slice::from_ref(&second));
        let huge = "c".repeat(MAX_BYTES + 1);
        let (client_id, _) = submit(&mut store, &mut app, &huge)?;
        assert_eq!(store.load("ses_one")?.pending[0].id, second);
        assert!(fs::metadata(dir.0.join("ses_one.json"))?.len() <= MAX_BYTES as u64);
        reject(&mut store, &mut app, client_id);
        assert_eq!(app.composer.draft(), huge);
        store.flush(&mut app);
        assert!(store.load("ses_one")?.draft.is_none());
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
        let text = |store: &Drafts| -> std::result::Result<_, RecordError> {
            Ok(store.load("ses_one")?.draft.map(|draft| draft.editor.text))
        };
        let start = Instant::now();
        app.composer.set_draft("a");
        store.checkpoint(&mut app, start);
        assert_eq!(text(&store)?.as_deref(), Some("a"));
        app.composer.set_draft("ab");
        store.checkpoint(&mut app, start + INTERVAL / 2);
        assert_eq!(text(&store)?.as_deref(), Some("a"));
        store.checkpoint(&mut app, start + INTERVAL);
        assert_eq!(text(&store)?.as_deref(), Some("ab"));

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
        assert_eq!(text(&store)?.as_deref(), Some("abc"));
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
        assert!(store.load("ses_one")?.draft.is_none());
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
        connection(&mut app, plasma_tui_core::ConnectionStatus::Connected);
        app.composer
            .attach_file("note.txt".into(), "/work/note.txt".into());
        let (client_id, prompt_id) = submit(&mut store, &mut app, "lost @note.txt in transit")?;
        update(&mut app, Msg::PromptChecking { client_id });
        let missing = |token| Msg::InputReceiptAbsent {
            token,
            session_id: "ses_one".into(),
            input_id: prompt_id.clone(),
        };
        let token = app.input_fetches[&prompt_id].1;
        store.acknowledge(&mut app, &missing(token));
        let effects = update(&mut app, missing(token));
        let [resent @ Effect::AdmitPrompt { prompt_id: id, .. }] = effects.as_slice() else {
            return Err("the prompt wasn't resent".into());
        };
        assert_eq!(id, &prompt_id);
        store.stage(&mut app, resent, None);
        let record = store.load("ses_one")?;
        assert_eq!(record.pending.len(), 1);
        assert!(!record.pending[0].rejected);
        let original = record.pending[0].snapshot.clone();

        drop(store);
        let mut store = dir.open()?;
        let mut app = selected("ses_one");
        assert!(store.enter(&mut app).is_empty());
        let connected = |app: &mut AppState| {
            let effects = connection(app, plasma_tui_core::ConnectionStatus::Connected);
            assert!(effects.iter().any(|effect| matches!(effect,
                Effect::FetchInput { session_id, input_id, .. }
                    if session_id == "ses_one" && input_id == &prompt_id
            )));
            assert!(
                !effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::AdmitPrompt { .. }))
            );
        };
        connected(&mut app);
        let no_session = Msg::InputReceiptFailed {
            token: app.input_fetches[&prompt_id].1,
            session_id: "ses_one".into(),
            input_id: prompt_id.clone(),
            error: plasma_protocol::Error::NotFound("unknown session".into()),
        };
        assert_eq!(
            app.displayed_notice(),
            Some(&Notice::info(plasma_tui_core::app::CHECKING_SAVED_INPUTS))
        );
        store.acknowledge(&mut app, &no_session);
        assert!(update(&mut app, no_session).is_empty());
        assert!(
            app.displayed_notice().is_some_and(|notice| {
                notice.error && notice.text.contains("Session not found")
            })
        );
        let record = store.load("ses_one")?;
        assert_eq!(record.pending.len(), 1);
        assert_eq!(record.pending[0].id, prompt_id);
        assert!(!record.pending[0].rejected);
        assert_eq!(record.pending[0].snapshot, original);

        update(&mut app, Msg::Tick { now: 3000.0 });
        let old = app.input_fetches[&prompt_id].1;
        connection(&mut app, plasma_tui_core::ConnectionStatus::Reconnecting);
        let resumed = connection(&mut app, plasma_tui_core::ConnectionStatus::Connected);
        assert!(
            !resumed
                .iter()
                .any(|effect| matches!(effect, Effect::FetchInput { .. }))
        );
        assert_eq!(app.composer.pending().count(), 0);
        store.acknowledge(&mut app, &missing(old));
        let replacement = update(&mut app, missing(old));
        let [
            Effect::FetchInput {
                token: fresh,
                input_id,
                ..
            },
        ] = replacement.as_slice()
        else {
            return Err("obsolete completion must emit only a replacement GET".into());
        };
        let fresh = *fresh;
        assert_eq!(input_id, &prompt_id);
        assert_ne!(old, fresh);
        let record = store.load("ses_one")?;
        assert!(!record.pending[0].rejected);
        assert_eq!(record.pending[0].snapshot, original);
        assert!(app.owns_input_lookup("ses_one", &prompt_id, fresh));

        store.acknowledge(&mut app, &missing(fresh));
        assert!(
            update(&mut app, missing(fresh)).is_empty(),
            "saved-only absence cannot send"
        );
        assert!(store.recover(&mut app)?.is_empty());
        assert_eq!(app.composer.snapshot(), original);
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
        assert!(store.load("ses_one")?.pending[0].rejected);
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
        let record = store.load("ses_one")?;
        assert_eq!(record.pending.len(), 1);
        assert_eq!(&record.pending[0].id, prompt_id);
        assert!(!record.pending[0].rejected);
        assert!(store.recover(&mut app)?.is_empty(), "disconnected");
        assert!(connection(&mut app, plasma_tui_core::ConnectionStatus::Connected)
            .iter()
            .any(|effect| matches!(effect, Effect::FetchInput { input_id, .. } if input_id == prompt_id)));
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
        assert_eq!(store.load("ses_one")?.pending.len(), MAX_PENDING);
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
