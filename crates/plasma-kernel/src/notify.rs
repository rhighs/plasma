use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use plasma_store::{Event, NewEvent, Store};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::task::{self, Task};
use crate::{Error, Job, Kernel, Result, Synthetic, ev, id, kind};

pub(crate) const DEFAULT_WINDOW: Duration = Duration::from_millis(150);
const MINUTE: Duration = Duration::from_secs(60);
pub(crate) const DEFAULT_GAP: Duration = Duration::from_secs(2);
const CAP: usize = 4000;
const LIMIT: usize = 32_000;
const OLD: &str = "notify:";

#[derive(Clone)]
pub(crate) struct Note {
    pub id: String,
    pub attempt: u32,
    pub title: String,
    pub status: String,
    pub body: String,
    pub row: Option<String>,
}

#[derive(Default)]
pub(crate) struct Notes {
    pending: Vec<Note>,
    inflight: Option<(String, Vec<Note>)>,
    last: Option<Instant>,
    active: bool,
    flushing: bool,
    waiters: usize,
    wake: Arc<Notify>,
}

impl Notes {
    pub(crate) fn idle(&self) -> bool {
        self.pending.is_empty() && self.inflight.is_none() && !self.active && !self.flushing
    }
}

struct FlushGuard<'a> {
    kernel: &'a Kernel,
    sid: &'a str,
    armed: bool,
}

impl Drop for FlushGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let wake = {
            let mut m = self.kernel.notes();
            m.get_mut(self.sid).map(|e| {
                e.flushing = false;
                Arc::clone(&e.wake)
            })
        };
        if let Some(wake) = wake {
            wake.notify_waiters();
        }
        self.kernel.sync_task_lock(self.sid);
    }
}

pub(crate) struct NoteWaitGuard {
    kernel: Kernel,
    sid: String,
    wake: Arc<Notify>,
}

impl NoteWaitGuard {
    pub(crate) fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }
}

impl Drop for NoteWaitGuard {
    fn drop(&mut self) {
        let restart = {
            let mut m = self.kernel.notes();
            if let Some(e) = m.get_mut(&self.sid) {
                e.waiters = e.waiters.saturating_sub(1);
                e.waiters == 0
                    && (!e.pending.is_empty() || e.inflight.is_some())
                    && !std::mem::replace(&mut e.active, true)
            } else {
                false
            }
        };
        if restart {
            self.kernel.spawn_flusher(self.sid.clone());
        }
    }
}

pub(crate) fn note_of(t: &Task) -> Note {
    let body = if t.kind == "shell" || t.status == "completed" {
        t.result.clone()
    } else {
        t.error.clone()
    };
    Note {
        id: t.id.clone(),
        attempt: t.attempt,
        title: t.title.clone(),
        status: t.status.clone(),
        body: body.unwrap_or_default(),
        row: None,
    }
}

fn clipped(mut n: Note) -> Note {
    n.body = clip(&n.body);
    n
}

fn clip(s: &str) -> String {
    match s.char_indices().nth(CAP) {
        Some((i, _)) => format!(
            "{}\n(truncated, {} more characters)",
            &s[..i],
            s.chars().count() - CAP
        ),
        None => s.to_owned(),
    }
}

fn verb(status: &str) -> &str {
    if status == "completed" {
        "finished"
    } else {
        status
    }
}

fn block(n: &Note) -> String {
    format!(
        "<task-notification>task {} \"{}\" {}\n{}</task-notification>",
        n.id, n.title, n.status, n.body
    )
}

fn fit(list: &[Note]) -> usize {
    let mut size = 0;
    for (i, n) in list.iter().enumerate() {
        size += block(n).len() + 1;
        if i > 0 && size > LIMIT {
            return i;
        }
    }
    list.len()
}

fn is_cancel(list: &[Note]) -> bool {
    list.iter().all(|n| n.status == "cancelled")
}

fn is_note(j: &Job) -> bool {
    j.synthetic
        .as_ref()
        .and_then(|s| s.metadata.as_ref()?.get("source")?.as_str())
        == Some("task")
}

fn batch_desc(list: &[Note]) -> String {
    let total = list.len();
    let failed = list.iter().filter(|n| n.status == "failed").count();
    let cancelled = list.iter().filter(|n| n.status == "cancelled").count();
    if failed == total {
        return format!("{total} tasks failed");
    }
    if cancelled == total {
        return format!("{total} tasks cancelled");
    }
    if failed == 0 && cancelled == 0 {
        return format!("{total} tasks finished");
    }
    let mut parts = Vec::new();
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if cancelled > 0 {
        parts.push(format!("{cancelled} cancelled"));
    }
    format!("{total} tasks finished ({})", parts.join(", "))
}

fn compose(list: &[Note]) -> (String, String, Value) {
    let text = list.iter().map(block).collect::<Vec<_>>().join("\n");
    let desc = match list {
        [n] => n
            .row
            .clone()
            .unwrap_or_else(|| format!("task {} {}", n.title, verb(&n.status))),
        _ => batch_desc(list),
    };
    let tasks: Vec<Value> = list
        .iter()
        .map(|n| json!({ "id": n.id, "attempt": n.attempt, "status": n.status }))
        .collect();
    let first = list.first();
    let meta = json!({
        "source": "task",
        "task_id": first.map(|n| &n.id),
        "status": first.map(|n| &n.status),
        "tasks": tasks,
    });
    (text, desc, meta)
}

pub(crate) fn note_events(sid: &str, text: &str, desc: &str, meta: &Value) -> Vec<NewEvent> {
    let (rid, mid) = (id("inbox"), id("msg"));
    vec![
        ev(
            sid,
            kind::PROMPT_QUEUED,
            json!({ "request_id": rid, "text": text, "synthetic": true, "description": desc, "metadata": meta }),
        ),
        ev(
            sid,
            kind::MESSAGE_CREATED,
            json!({ "id": mid, "role": "user", "request_id": rid, "synthetic": true, "description": desc, "metadata": meta }),
        ),
        crate::turn::part(
            sid,
            &mid,
            "text",
            "text",
            json!({ "text": text, "synthetic": true }),
        ),
    ]
}

fn notified(evs: &[Event]) -> HashSet<(String, u32)> {
    let mut out = HashSet::new();
    for e in evs {
        match e.kind.as_str() {
            kind::PROMPT_QUEUED => {
                if let Some(list) = e.data.pointer("/metadata/tasks").and_then(Value::as_array) {
                    out.extend(list.iter().filter_map(|t| {
                        let n = u32::try_from(t.get("attempt")?.as_u64()?).ok()?;
                        Some((t.get("id")?.as_str()?.to_owned(), n))
                    }));
                }
                if let Some((t, n)) = e
                    .data
                    .get("request_id")
                    .and_then(Value::as_str)
                    .and_then(|r| r.strip_prefix(OLD)?.split_once(':'))
                    && let Ok(n) = n.parse()
                {
                    out.insert((t.to_owned(), n));
                }
            }
            kind::TASK_NOTIFIED => {
                if let Some(list) = e.data.get("tasks").and_then(Value::as_array) {
                    out.extend(list.iter().filter_map(|t| {
                        let n = u32::try_from(t.get("attempt")?.as_u64()?).ok()?;
                        Some((t.get("id")?.as_str()?.to_owned(), n))
                    }));
                }
            }
            _ => {}
        }
    }
    out
}

impl Kernel {
    pub(crate) fn enter_note_wait(&self, sid: &str) -> NoteWaitGuard {
        let wake = {
            let mut m = self.notes();
            let e = m.entry(sid.to_owned()).or_default();
            e.waiters += 1;
            Arc::clone(&e.wake)
        };
        NoteWaitGuard {
            kernel: self.clone(),
            sid: sid.to_owned(),
            wake,
        }
    }

    pub(crate) fn notify(&self, sid: &str, n: Note) {
        let n = clipped(n);
        if self.inner.stopping.load(Ordering::Acquire) {
            return;
        }
        let (start, wake) = {
            let mut m = self.notes();
            let e = m.entry(sid.to_owned()).or_default();
            e.pending.push(n);
            let wake = Arc::clone(&e.wake);
            let start = e.waiters == 0 && !std::mem::replace(&mut e.active, true);
            (start, wake)
        };
        self.sync_task_lock(sid);
        wake.notify_waiters();
        if start {
            self.spawn_flusher(sid.to_owned());
        }
    }

    fn spawn_flusher(&self, sid: String) {
        let k = self.clone();
        tokio::spawn(async move {
            let window = k.inner.cfg.notify_window;
            let mut wait = window;
            let mut said = false;
            loop {
                tokio::time::sleep(wait).await;
                if k.inner.stopping.load(Ordering::Acquire) {
                    if let Some(e) = k.notes().get_mut(&sid) {
                        e.active = false;
                    }
                    k.sync_task_lock(&sid);
                    break;
                }
                match k.flush_notes(&sid).await {
                    Ok(false) => break,
                    Err(Error::Stopped) => {
                        if let Some(e) = k.notes().get_mut(&sid) {
                            e.active = false;
                        }
                        k.sync_task_lock(&sid);
                        break;
                    }
                    Err(Error::UnknownSession(_)) => {
                        k.notes().remove(&sid);
                        k.sync_task_lock(&sid);
                        break;
                    }
                    Ok(true) => wait = window,
                    Err(e) => {
                        if !said {
                            said = true;
                            k.error(&sid, &e.to_string());
                        }
                        wait = (wait * 2).min(MINUTE);
                    }
                }
            }
        });
    }

    async fn flush_notes(&self, sid: &str) -> Result<bool> {
        let held = self
            .runs()
            .get(sid)
            .is_some_and(|r| r.queue.iter().any(is_note));
        let gone = matches!(self.session(sid), Err(Error::UnknownSession(_)));
        let (rid, batch) = {
            let mut m = self.notes();
            if gone {
                m.remove(sid);
                drop(m);
                self.sync_task_lock(sid);
                return Ok(false);
            }
            let Some(e) = m.get_mut(sid) else {
                return Ok(false);
            };
            if e.waiters > 0 {
                e.active = false;
                drop(m);
                self.sync_task_lock(sid);
                return Ok(false);
            }
            let next = if let Some(b) = e.inflight.take() {
                b
            } else if e.pending.is_empty() {
                e.active = false;
                drop(m);
                self.sync_task_lock(sid);
                return Ok(false);
            } else if !held
                && e.last
                    .is_none_or(|t| t.elapsed() >= self.inner.cfg.notify_gap)
            {
                let n = fit(&e.pending);
                (id("inbox"), e.pending.drain(..n).collect())
            } else {
                return Ok(true);
            };
            e.flushing = true;
            next
        };
        let mut flush_guard = FlushGuard {
            kernel: self,
            sid,
            armed: true,
        };
        let (text, desc, meta) = compose(&batch);
        let running = self.runs().get(sid).is_some_and(|r| r.task.is_some());
        let out = if !running && is_cancel(&batch) {
            self.append(note_events(sid, &text, &desc, &meta))
                .await
                .map(|_| ())
        } else {
            let job = Job {
                steer: true,
                synthetic: Some(Synthetic {
                    description: Some(desc),
                    metadata: Some(meta),
                }),
                ..Job::default()
            };
            self.enqueue(sid, &rid, &text, job, false).await.map(|_| ())
        };
        let (more, wake) = {
            let mut m = self.notes();
            flush_guard.armed = false;
            let Some(e) = m.get_mut(sid) else {
                drop(m);
                self.sync_task_lock(sid);
                return out.map(|()| false);
            };
            e.flushing = false;
            if let Err(err) = out {
                e.inflight = Some((rid, batch));
                let wake = Arc::clone(&e.wake);
                drop(m);
                wake.notify_waiters();
                return Err(err);
            }
            e.last = Some(Instant::now());
            let wake = Arc::clone(&e.wake);
            if e.pending.is_empty() || e.waiters > 0 {
                e.active = false;
                (false, wake)
            } else {
                (true, wake)
            }
        };
        wake.notify_waiters();
        self.sync_task_lock(sid);
        Ok(more)
    }

    pub(crate) async fn take_notes(&self, sid: &str) -> Result<Option<String>> {
        let (inflight, pending) = {
            let mut m = self.notes();
            if let Some(e) = m.get_mut(sid) {
                (e.inflight.take(), std::mem::take(&mut e.pending))
            } else {
                (None, Vec::new())
            }
        };
        let stolen: Vec<Job> = {
            let mut runs = self.runs();
            if let Some(run) = runs.get_mut(sid) {
                let mut kept = VecDeque::with_capacity(run.queue.len());
                let mut taken = Vec::new();
                while let Some(job) = run.queue.pop_front() {
                    if is_note(&job) {
                        taken.push(job);
                    } else {
                        kept.push_back(job);
                    }
                }
                run.queue = kept;
                taken
            } else {
                Vec::new()
            }
        };
        if inflight.is_none() && pending.is_empty() && stolen.is_empty() {
            return Ok(None);
        }
        let restore =
            |inflight: Option<(String, Vec<Note>)>, pending: Vec<Note>, stolen: Vec<Job>| {
                if inflight.is_some() || !pending.is_empty() {
                    let mut m = self.notes();
                    let e = m.entry(sid.to_owned()).or_default();
                    let mut restored = Vec::new();
                    if let Some((rid, batch)) = inflight {
                        if e.inflight.is_none() {
                            e.inflight = Some((rid, batch));
                        } else {
                            restored.extend(batch);
                        }
                    }
                    restored.extend(pending);
                    restored.append(&mut e.pending);
                    e.pending = restored;
                }
                if !stolen.is_empty()
                    && let Some(run) = self.runs().get_mut(sid)
                {
                    for job in stolen.into_iter().rev() {
                        run.queue.push_front(job);
                    }
                }
            };
        let mut evs = Vec::new();
        let mut tasks = Vec::new();
        let mut texts = Vec::new();
        for job in &stolen {
            if let Some(rid) = &job.request_id {
                evs.push(ev(
                    sid,
                    kind::PROMPT_CANCELLED,
                    json!({ "request_id": rid }),
                ));
            }
            if let Some(list) = job
                .synthetic
                .as_ref()
                .and_then(|s| s.metadata.as_ref())
                .and_then(|m| m.get("tasks"))
                .and_then(Value::as_array)
            {
                tasks.extend(list.iter().cloned());
            }
            if let Some(text) = &job.text
                && !text.is_empty()
            {
                texts.push(text.clone());
            }
        }
        if let Some((ref rid, ref batch)) = inflight {
            let event_id = format!("prompt:{sid}:{rid}");
            let has_prompt = match self.read(|r| Ok(r.has_in(sid, &event_id)?)) {
                Ok(has) => has,
                Err(err) => {
                    restore(inflight, pending, stolen);
                    return Err(err);
                }
            };
            if has_prompt {
                evs.push(ev(
                    sid,
                    kind::PROMPT_CANCELLED,
                    json!({ "request_id": rid }),
                ));
            }
            for n in batch {
                tasks.push(json!({ "id": n.id, "attempt": n.attempt }));
                texts.push(block(n));
            }
        }
        for n in &pending {
            tasks.push(json!({ "id": n.id, "attempt": n.attempt }));
            texts.push(block(n));
        }
        if !tasks.is_empty() {
            evs.push(ev(sid, kind::TASK_NOTIFIED, json!({ "tasks": tasks })));
        }
        if !evs.is_empty()
            && let Err(err) = self.append(evs).await
        {
            restore(inflight, pending, stolen);
            return Err(err);
        }
        self.sync_task_lock(sid);
        Ok((!texts.is_empty()).then(|| texts.join("\n")))
    }

    pub(crate) fn notes_flushing(&self, sid: &str) -> bool {
        self.notes().get(sid).is_some_and(|e| e.flushing)
    }

    pub(crate) fn active_note_sessions(&self) -> Vec<String> {
        self.notes()
            .iter()
            .filter(|(_, e)| !e.idle())
            .map(|(sid, _)| sid.clone())
            .collect()
    }

    pub(crate) fn notes(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Notes>> {
        self.inner
            .notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn pending_attempts(&self, sid: &str) -> Vec<(String, u32)> {
        self.notes()
            .get(sid)
            .map(|e| {
                e.pending
                    .iter()
                    .map(|n| (n.id.clone(), n.attempt))
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub(crate) fn recover(store: &mut Store) -> Result<Vec<(String, Job)>> {
    let read = store.reader()?;
    let live: HashSet<String> = read.sessions()?.val.into_iter().map(|s| s.id).collect();
    let mut parents: Vec<String> = read
        .recovery()?
        .into_iter()
        .filter(|(p, rec)| {
            rec.has_unnotified_tasks && live.contains(p) && !store.is_session_active(p)
        })
        .map(|(p, _)| p)
        .collect();
    parents.sort();
    let mut evs = Vec::new();
    let mut jobs = Vec::new();
    for p in parents {
        if !read.readable(&p)? {
            continue;
        }
        let log = read.aggregate_of(
            &p,
            &[kind::PROMPT_QUEUED, kind::TASK_UPDATED, kind::TASK_NOTIFIED],
        )?;
        let seen = notified(&log);
        let notes: Vec<Note> = task::fold(&log)
            .iter()
            .filter(|t| t.done() && t.background && t.kind != plasma_store::LEGACY_RESUMED_TASK)
            .map(|t| {
                if t.kind == "shell" {
                    note_of(t)
                } else {
                    task::agent_completion_note(t)
                }
            })
            .collect();
        let notes: Vec<Note> = notes
            .into_iter()
            .map(clipped)
            .filter(|n| !seen.contains(&(n.id.clone(), n.attempt)))
            .collect();
        let mut rest = notes.as_slice();
        while !rest.is_empty() {
            let (list, tail) = rest.split_at(fit(rest));
            rest = tail;
            let (text, desc, meta) = compose(list);
            if is_cancel(list) {
                evs.extend(note_events(&p, &text, &desc, &meta));
                continue;
            }
            let rid = id("inbox");
            let queued = json!({ "request_id": rid, "text": text, "synthetic": true, "description": desc, "metadata": meta });
            evs.push(ev(&p, kind::PROMPT_QUEUED, queued));
            jobs.push((
                p.clone(),
                Job {
                    request_id: Some(rid),
                    text: Some(text),
                    steer: true,
                    synthetic: Some(Synthetic {
                        description: Some(desc),
                        metadata: Some(meta),
                    }),
                    ..Job::default()
                },
            ));
        }
    }
    if !evs.is_empty() {
        store.append(evs)?;
    }
    Ok(jobs)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};

    use super::*;
    use crate::{Config, NewSession, Run};

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    fn note(id: &str) -> Note {
        Note {
            id: id.into(),
            attempt: 1,
            title: id.into(),
            status: "completed".into(),
            body: format!("result {id}"),
            row: None,
        }
    }

    async fn open()
    -> std::result::Result<(tempfile::TempDir, Kernel, String), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let provider = Provider {
            name: "fake".into(),
            wire: Wire::OpenaiChat,
            base_url: "http://127.0.0.1:9/v1".into(),
            auth: Auth::None,
            headers: Vec::new(),
            models: vec![Model {
                id: "m1".into(),
                ..Model::default()
            }],
            reasoning: Reasoning::default(),
        };
        let mut cfg = Config::new(vec![provider], dir.path().join("cred"));
        cfg.model = Some("fake/m1".into());
        let k = Kernel::open(dir.path(), cfg)?;
        let sid = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..NewSession::default()
            })
            .await?;
        k.runs().insert(
            sid.clone(),
            Run {
                task: Some(tokio::spawn(std::future::pending())),
                ..Run::default()
            },
        );
        Ok((dir, k, sid))
    }

    fn push(k: &Kernel, sid: &str, n: Note) {
        k.notes()
            .entry(sid.to_owned())
            .or_default()
            .pending
            .push(clipped(n));
    }

    async fn rows(
        k: &Kernel,
        sid: &str,
    ) -> std::result::Result<Vec<Vec<String>>, Box<dyn std::error::Error>> {
        Ok(k.reader()
            .await?
            .aggregate(sid)?
            .iter()
            .filter(|e| e.kind == kind::PROMPT_QUEUED)
            .filter_map(|e| e.data.pointer("/metadata/tasks")?.as_array())
            .map(|ts| {
                ts.iter()
                    .filter_map(|t| t["id"].as_str().map(str::to_owned))
                    .collect()
            })
            .collect())
    }

    #[tokio::test]
    async fn a_flush_that_fails_after_the_append_does_not_queue_twice() -> Test {
        let (_dir, k, sid) = open().await?;
        push(&k, &sid, note("t1"));
        k.inner.stopping.store(true, Ordering::Release);
        assert!(matches!(k.flush_notes(&sid).await, Err(Error::Stopped)));
        assert_eq!(rows(&k, &sid).await?, [["t1"]]);
        k.inner.stopping.store(false, Ordering::Release);
        assert!(!k.flush_notes(&sid).await?);
        assert_eq!(rows(&k, &sid).await?, [["t1"]]);
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn a_deleted_session_drops_its_backlog_and_ends_the_flusher() -> Test {
        let (_dir, k, sid) = open().await?;
        k.runs().remove(&sid);
        k.delete(&sid).await?;
        push(&k, &sid, note("t1"));
        assert!(!k.flush_notes(&sid).await?);
        assert!(k.notes().get(&sid).is_none());
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn a_note_is_clipped_when_it_is_queued() -> Test {
        let (_dir, k, sid) = open().await?;
        k.notify(
            &sid,
            Note {
                body: "x".repeat(10 * CAP),
                ..note("t1")
            },
        );
        let len = k
            .notes()
            .get(&sid)
            .and_then(|e| e.pending.first().map(|n| n.body.len()));
        assert!(len.is_some_and(|n| n < CAP + 100), "{len:?}");
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn take_notes_persists_task_notified_so_recover_does_not_replay() -> Test {
        let (dir, k, sid) = open().await?;
        let at = crate::now();
        let t = Task {
            id: "task_wait_1".into(),
            parent_id: sid.clone(),
            session_id: String::new(),
            agent: None,
            slug: None,
            kind: "shell".into(),
            title: "echo hi".into(),
            prompt: "echo hi".into(),
            model: None,
            background: true,
            status: "completed".into(),
            attempt: 1,
            result: Some("exit 0\nhi".into()),
            error: None,
            log: None,
            call_id: None,
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: Some(at),
            stats: None,
        };
        k.save(&t).await?;
        push(&k, &sid, note_of(&t));
        let taken = k.take_notes(&sid).await?;
        assert!(taken.is_some_and(|s| s.contains("task_wait_1")));
        k.runs().remove(&sid);
        k.shutdown().await;
        drop(k);

        let mut store = Store::open(dir.path())?;
        let recovered = recover(&mut store)?;
        assert!(
            recovered.is_empty(),
            "shell(wait)-consumed task must not replay on restart"
        );
        let log = store.reader()?.aggregate(&sid)?;
        assert!(log.iter().any(|e| e.kind == kind::TASK_NOTIFIED));
        assert!(!log.iter().any(|e| e.kind == kind::PROMPT_QUEUED));
        Ok(())
    }

    #[tokio::test]
    async fn notify_flusher_stops_promptly_on_shutdown() -> Test {
        let (_dir, k, sid) = open().await?;
        k.notify(&sid, note("t_stop"));
        assert!(k.notes().get(&sid).is_some_and(|e| e.active));
        k.shutdown().await;
        let deadline = Instant::now() + Duration::from_secs(2);
        while k.notes().get(&sid).is_some_and(|e| e.active) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !k.notes().get(&sid).is_some_and(|e| e.active),
            "notify flusher must exit promptly on shutdown"
        );
        Ok(())
    }

    #[tokio::test]
    async fn take_notes_claims_already_flushed_steering_notes_from_run_queue() -> Test {
        let (_dir, k, sid) = open().await?;
        push(&k, &sid, note("t_flushed"));
        assert!(!k.flush_notes(&sid).await?);
        assert_eq!(k.runs().get(&sid).map(|r| r.queue.len()), Some(1));
        if let Some(run) = k.runs().get_mut(&sid) {
            run.queue.push_back(Job {
                request_id: Some("user_req".into()),
                text: Some("keep me".into()),
                ..Job::default()
            });
        }
        let taken = k.take_notes(&sid).await?;
        assert!(
            taken.as_deref().is_some_and(|s| s.contains("t_flushed")),
            "{taken:?}"
        );
        let remaining: Vec<Option<String>> = k
            .runs()
            .get(&sid)
            .map(|r| r.queue.iter().map(|j| j.request_id.clone()).collect())
            .unwrap_or_default();
        assert_eq!(remaining, vec![Some("user_req".into())]);
        let log = k.reader().await?.aggregate(&sid)?;
        assert!(log.iter().any(|e| e.kind == kind::PROMPT_CANCELLED));
        assert!(log.iter().any(|e| e.kind == kind::TASK_NOTIFIED));
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn take_notes_claims_flushed_and_pending_notes_together_with_unified_rollback() -> Test {
        let (_dir, k, sid) = open().await?;
        push(&k, &sid, note("t_flushed"));
        assert!(!k.flush_notes(&sid).await?);
        if let Some(run) = k.runs().get_mut(&sid) {
            run.queue.push_back(Job {
                request_id: Some("user_req".into()),
                text: Some("keep me".into()),
                ..Job::default()
            });
        }
        push(&k, &sid, note("t_pending"));

        let taken = k.take_notes(&sid).await?.ok_or("missing notes")?;
        let first = taken.find("t_flushed").ok_or("missing flushed note")?;
        let second = taken.find("t_pending").ok_or("missing pending note")?;
        assert!(first < second, "{taken}");
        assert!(k.pending_attempts(&sid).is_empty());
        let remaining: Vec<Option<String>> = k
            .runs()
            .get(&sid)
            .map(|r| r.queue.iter().map(|j| j.request_id.clone()).collect())
            .unwrap_or_default();
        assert_eq!(remaining, vec![Some("user_req".into())]);
        let log = k.reader().await?.aggregate(&sid)?;
        assert_eq!(
            log.iter()
                .filter(|e| e.kind == kind::PROMPT_CANCELLED)
                .count(),
            1
        );
        let seen = notified(&log);
        assert!(seen.contains(&("t_flushed".into(), 1)));
        assert!(seen.contains(&("t_pending".into(), 1)));

        if let Some(e) = k.notes().get_mut(&sid) {
            e.last = None;
        }
        push(&k, &sid, note("t_flushed_2"));
        assert!(!k.flush_notes(&sid).await?);
        push(&k, &sid, note("t_pending_2"));
        k.shutdown().await;
        assert!(matches!(k.take_notes(&sid).await, Err(Error::Stopped)));
        assert_eq!(k.pending_attempts(&sid), vec![("t_pending_2".into(), 1)]);
        assert!(
            k.runs()
                .get(&sid)
                .is_some_and(|r| r.queue.front().is_some_and(is_note))
        );
        Ok(())
    }

    #[tokio::test]
    async fn recover_skips_completed_resumed_tasks_and_batch_desc_reports_failures() -> Test {
        let (dir, k, sid) = open().await?;
        let at = crate::now();
        let t = Task {
            id: "task_resumed_done".into(),
            parent_id: sid.clone(),
            session_id: "ses_old".into(),
            agent: None,
            slug: None,
            kind: plasma_store::LEGACY_RESUMED_TASK.into(),
            title: "old".into(),
            prompt: "carry on".into(),
            model: None,
            background: true,
            status: "completed".into(),
            attempt: 1,
            result: Some("ok".into()),
            error: None,
            log: None,
            call_id: None,
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: Some(at),
            stats: None,
        };
        k.save(&t).await?;
        k.runs().remove(&sid);
        k.shutdown().await;
        drop(k);

        let mut store = Store::open(dir.path())?;
        assert!(
            recover(&mut store)?.is_empty(),
            "completed resumed tasks must never wake their parent on restart"
        );

        let (_, desc_fail, _) = compose(&[
            Note {
                status: "failed".into(),
                ..note("a")
            },
            Note {
                status: "failed".into(),
                ..note("b")
            },
        ]);
        assert_eq!(desc_fail, "2 tasks failed");
        let (_, desc_mix, _) = compose(&[
            note("a"),
            Note {
                status: "failed".into(),
                ..note("b")
            },
            Note {
                status: "cancelled".into(),
                ..note("c")
            },
        ]);
        assert_eq!(desc_mix, "3 tasks finished (1 failed, 1 cancelled)");
        Ok(())
    }
}
