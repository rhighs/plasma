//! Completion notifications: when a background task or a workflow run ends,
//! the parent session gets one synthetic user message, so the model never
//! has to poll. Whether a task was already told about is read from the
//! parent's log, so a restart neither repeats nor drops one.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use plasma_store::{Event, NewEvent, Store};
use serde_json::{Value, json};

use crate::task::{self, Task};
use crate::{Job, Kernel, Result, Synthetic, ev, id, kind};

const WINDOW: Duration = Duration::from_millis(150);
const MINUTE: Duration = Duration::from_secs(60);
const STORM: usize = 20;
const CAP: usize = 4000;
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
    sent: VecDeque<Instant>,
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

/// The text the model reads, the transcript description and the metadata
/// that records which tasks the message covers.
fn compose(list: &[Note], rest: &[Note]) -> Option<(String, String, Value)> {
    let all: Vec<&Note> = list.iter().chain(rest).collect();
    let first = all.first()?;
    let mut parts: Vec<String> = list.iter().map(block).collect();
    if !rest.is_empty() {
        parts.push(format!(
            "<task-notification>{} more tasks finished; see the task list</task-notification>",
            rest.len()
        ));
    }
    let desc = match all.as_slice() {
        [n] => format!("task {} {}", n.title, verb(&n.status)),
        _ => format!("{} tasks finished", all.len()),
    };
    let tasks: Vec<Value> = all
        .iter()
        .map(|n| json!({ "id": n.id, "attempt": n.attempt, "status": n.status }))
        .collect();
    let meta = json!({
        "source": "task",
        "task_id": first.id,
        "status": first.status,
        "tasks": tasks,
    });
    Some((parts.join("\n"), desc, meta))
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
    /// Queues a notification for `sid`; notes that arrive within a short
    /// window leave as one message. A flush the session cannot queue yet,
    /// such as one whose model does not resolve, is retried until it lands.
    pub(crate) fn notify(&self, sid: &str, n: Note) {
        let first = {
            let mut m = self.notes();
            let e = m.entry(sid.to_owned()).or_default();
            e.pending.push(n);
            e.pending.len() == 1
        };
        if first {
            let (k, sid) = (self.clone(), sid.to_owned());
            tokio::spawn(async move {
                let mut wait = WINDOW;
                let mut said = false;
                loop {
                    tokio::time::sleep(wait).await;
                    match k.flush_notes(&sid).await {
                        Ok(()) => break,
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
    }

    async fn flush_notes(&self, sid: &str) -> Result<()> {
        let (batch, room) = {
            let mut m = self.notes();
            let Some(e) = m.get_mut(sid) else {
                return Ok(());
            };
            let batch = std::mem::take(&mut e.pending);
            let now = Instant::now();
            e.sent.retain(|t| now.duration_since(*t) < MINUTE);
            let room = STORM.saturating_sub(e.sent.len()).min(batch.len());
            (batch, room)
        };
        if self.session(sid).is_err() {
            return Ok(());
        }
        let (list, rest) = batch.split_at(room);
        let Some((text, desc, meta)) = compose(list, rest) else {
            return Ok(());
        };
        let running = self.runs().get(sid).is_some_and(|r| r.task.is_some());
        let out = if !running && batch.iter().all(|n| n.status == "cancelled") {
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
        if let Err(e) = out {
            let mut m = self.notes();
            if let Some(slot) = m.get_mut(sid) {
                slot.pending.splice(0..0, batch);
            }
            return Err(e);
        }
        let now = Instant::now();
        let mut m = self.notes();
        if let Some(e) = m.get_mut(sid) {
            e.sent.retain(|t| now.duration_since(*t) < MINUTE);
            e.sent.extend(std::iter::repeat_n(now, room));
        }
        Ok(())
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
        let (list, rest) = notes.split_at(notes.len().min(STORM));
        let Some((text, desc, meta)) = compose(list, rest) else {
            continue;
        };
        if notes.iter().all(|n| n.status == "cancelled") {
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
            p,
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
    if !evs.is_empty() {
        store.append(evs)?;
    }
    Ok(jobs)
}
