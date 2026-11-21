//! Completion notifications: when a background task or a workflow run ends,
//! the parent session gets a synthetic user message with each result, so the
//! model never has to poll. Completions gather into one message while the
//! parent has not read the previous one, and a session is woken at most once
//! per `GAP`. Whether a task was already told about is read from the parent's
//! log, so a restart neither repeats nor drops one.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use plasma_store::{Event, NewEvent, Store};
use serde_json::{Value, json};

use crate::task::{self, Task};
use crate::{Job, Kernel, Result, Synthetic, ev, id, kind};

const WINDOW: Duration = Duration::from_millis(150);
const MINUTE: Duration = Duration::from_secs(60);
const GAP: Duration = Duration::from_secs(2);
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
}

#[derive(Default)]
pub(crate) struct Notes {
    pending: Vec<Note>,
    last: Option<Instant>,
    active: bool,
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
    }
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
        n.id,
        n.title,
        n.status,
        clip(&n.body)
    )
}

/// How many leading notes fit one message; a message holds at least one.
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

/// The text the model reads, the transcript description and the metadata
/// that records which tasks the message covers.
fn compose(list: &[Note]) -> (String, String, Value) {
    let text = list.iter().map(block).collect::<Vec<_>>().join("\n");
    let desc = match list {
        [n] => format!("task {} {}", n.title, verb(&n.status)),
        _ => format!("{} tasks finished", list.len()),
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

/// A transcript line no turn follows.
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
    for e in evs.iter().filter(|e| e.kind == kind::PROMPT_QUEUED) {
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
    out
}

impl Kernel {
    /// Queues a notification for `sid`. Notes that arrive within a short
    /// window, or while an earlier notification still waits in the queue,
    /// leave as one message; a long backlog splits into messages of at most
    /// `LIMIT` bytes, one per `GAP`. A flush the session cannot queue yet,
    /// such as one whose model does not resolve, is retried until it lands.
    pub(crate) fn notify(&self, sid: &str, n: Note) {
        let start = {
            let mut m = self.notes();
            let e = m.entry(sid.to_owned()).or_default();
            e.pending.push(n);
            !std::mem::replace(&mut e.active, true)
        };
        if !start {
            return;
        }
        let (k, sid) = (self.clone(), sid.to_owned());
        tokio::spawn(async move {
            let mut wait = WINDOW;
            let mut said = false;
            loop {
                tokio::time::sleep(wait).await;
                match k.flush_notes(&sid).await {
                    Ok(None) => break,
                    Ok(Some(next)) => wait = next,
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

    /// Sends the oldest notes that fit one message. Returns how long to wait
    /// before the next flush, or `None` once nothing is pending.
    async fn flush_notes(&self, sid: &str) -> Result<Option<Duration>> {
        if self
            .runs()
            .get(sid)
            .is_some_and(|r| r.queue.iter().any(is_note))
        {
            return Ok(Some(WINDOW));
        }
        let gone = self.session(sid).is_err();
        let batch = {
            let mut m = self.notes();
            if gone {
                m.remove(sid);
                return Ok(None);
            }
            let Some(e) = m.get_mut(sid) else {
                return Ok(None);
            };
            if e.pending.is_empty() {
                e.active = false;
                return Ok(None);
            }
            if let Some(left) = e.last.and_then(|t| GAP.checked_sub(t.elapsed())) {
                return Ok(Some(left));
            }
            let n = fit(&e.pending);
            e.pending.drain(..n).collect::<Vec<_>>()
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
            self.enqueue(sid, &id("inbox"), &text, job, false)
                .await
                .map(|_| ())
        };
        let mut m = self.notes();
        let Some(e) = m.get_mut(sid) else {
            return out.map(|()| None);
        };
        if let Err(err) = out {
            e.pending.splice(0..0, batch);
            return Err(err);
        }
        e.last = Some(Instant::now());
        if e.pending.is_empty() {
            e.active = false;
            return Ok(None);
        }
        Ok(Some(GAP))
    }

    fn notes(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Notes>> {
        self.inner
            .notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Finished background tasks whose parent was never told, because the
/// process ended first. Returns the jobs that start a turn.
pub(crate) fn recover(store: &mut Store) -> Result<Vec<(String, Job)>> {
    let read = store.reader()?;
    let live: HashSet<String> = read.sessions()?.val.into_iter().map(|s| s.id).collect();
    let mut evs = Vec::new();
    let mut jobs = Vec::new();
    for p in read
        .aggregates_with(kind::TASK_UPDATED)?
        .into_iter()
        .filter(|p| live.contains(p))
    {
        let log = read.aggregate_of(&p, &[kind::PROMPT_QUEUED, kind::TASK_UPDATED])?;
        let seen = notified(&log);
        let notes: Vec<Note> = task::fold(&log)
            .iter()
            .filter(|t| t.done() && t.background)
            .map(note_of)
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
            evs.push(ev(
                &p,
                kind::PROMPT_QUEUED,
                json!({ "request_id": rid, "text": text, "synthetic": true, "description": desc, "metadata": meta }),
            ));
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
