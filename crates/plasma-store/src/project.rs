use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Event, Message, Part, Result, Session, SessionRecovery, State, StoredMessage, TranscriptRow,
    is_meta_aggregate, is_truthy, kind,
};

#[derive(Debug, Default)]
struct InputTrack {
    queued_seen: bool,
    delivered: bool,
    has_turn_id: bool,
}

#[derive(Debug, Default)]
struct TaskTrack {
    done: bool,
    background: bool,
    attempt: u32,
}

/// Per-session incremental state used to maintain [`SessionRecovery`] flags in
/// the store index without scanning unloaded session logs on reopen.
#[derive(Debug, Default)]
pub(crate) struct SessionTracker {
    queued_pending: HashSet<String>,
    done_rids: HashSet<String>,
    input_rids: HashMap<String, InputTrack>,
    tasks: HashMap<String, TaskTrack>,
    notified_tasks: HashSet<(String, u32)>,
    last_turn_restarted: bool,
}

impl SessionTracker {
    fn apply(&mut self, ev: &Event) -> bool {
        match ev.kind.as_str() {
            "prompt.queued" => {
                if let Some(rid) = ev.data.get("request_id").and_then(Value::as_str) {
                    self.input_rids.insert(
                        rid.to_owned(),
                        InputTrack {
                            queued_seen: true,
                            delivered: false,
                            has_turn_id: false,
                        },
                    );
                    if ev.data.get("text").and_then(Value::as_str).is_some()
                        && !self.done_rids.contains(rid)
                    {
                        self.queued_pending.insert(rid.to_owned());
                    }
                    if let Some((t, n)) =
                        rid.strip_prefix("notify:").and_then(|r| r.split_once(':'))
                        && let Ok(n) = n.parse::<u32>()
                    {
                        self.notified_tasks.insert((t.to_owned(), n));
                    }
                }
                if let Some(list) = ev.data.pointer("/metadata/tasks").and_then(Value::as_array) {
                    for t in list {
                        if let (Some(id), Some(attempt)) = (
                            t.get("id").and_then(Value::as_str),
                            t.get("attempt")
                                .and_then(Value::as_u64)
                                .and_then(|n| u32::try_from(n).ok()),
                        ) {
                            self.notified_tasks.insert((id.to_owned(), attempt));
                        }
                    }
                }
                true
            }
            "prompt.cancelled" => {
                if let Some(rid) = ev.data.get("request_id").and_then(Value::as_str) {
                    self.done_rids.insert(rid.to_owned());
                    self.queued_pending.remove(rid);
                    if let Some(track) = self.input_rids.get_mut(rid) {
                        track.delivered = false;
                    }
                }
                true
            }
            "queue.cleared" => {
                self.queued_pending.clear();
                true
            }
            kind::MESSAGE_CREATED => {
                if let Some(rid) = ev.data.get("request_id").and_then(Value::as_str) {
                    self.done_rids.insert(rid.to_owned());
                    self.queued_pending.remove(rid);
                    true
                } else {
                    false
                }
            }
            crate::input::UPDATED => {
                let Some(rid) = ev.data.get("request_id").and_then(Value::as_str) else {
                    return false;
                };
                if matches!(
                    ev.data.get("state").and_then(Value::as_str),
                    Some("rejected" | "consumed")
                ) {
                    self.queued_pending.remove(rid);
                }
                if ev.aggregate_seq > 0 {
                    let track = self.input_rids.entry(rid.to_owned()).or_default();
                    if let Some(s) = ev.data.get("state") {
                        track.delivered = s == "delivered";
                    }
                    if ev.data.get("turnID").is_some_and(Value::is_string) {
                        track.has_turn_id = true;
                    }
                }
                true
            }
            "task.updated" => {
                let Some(task) = ev.data.get("task") else {
                    return false;
                };
                let (Some(tid), Some(status)) = (
                    task.get("id").and_then(Value::as_str),
                    task.get("status").and_then(Value::as_str),
                ) else {
                    return false;
                };
                let done = matches!(status, "completed" | "failed" | "cancelled");
                let background = task
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let attempt = task
                    .get("attempt")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .unwrap_or(0);
                self.tasks.insert(
                    tid.to_owned(),
                    TaskTrack {
                        done,
                        background,
                        attempt,
                    },
                );
                true
            }
            "turn.started" => {
                self.last_turn_restarted = false;
                true
            }
            "turn.finished" => {
                self.last_turn_restarted =
                    ev.data.get("by").and_then(Value::as_str) == Some("restart");
                true
            }
            _ => false,
        }
    }

    fn summary(&self) -> SessionRecovery {
        SessionRecovery {
            has_pending_queue: !self.queued_pending.is_empty(),
            has_open_tasks: self.tasks.values().any(|t| !t.done),
            has_unnotified_tasks: self.tasks.iter().any(|(id, t)| {
                t.done
                    && t.background
                    && !self
                        .notified_tasks
                        .iter()
                        .any(|(nid, att)| nid == id && *att == t.attempt)
            }),
            has_pending_inputs: self
                .input_rids
                .values()
                .any(|t| t.queued_seen && t.delivered && t.has_turn_id),
            last_turn_restarted: self.last_turn_restarted,
        }
    }
}

#[derive(Deserialize)]
struct SessionCreated {
    parent_id: Option<String>,
    title: String,
    directory: String,
    model: Option<String>,
    agent: Option<String>,
    slug: Option<String>,
}

#[derive(Deserialize)]
struct SessionUpdated {
    title: Option<String>,
    directory: Option<String>,
    model: Option<String>,
    agent: Option<String>,
    slug: Option<String>,
    status: Option<String>,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
struct Granted {
    tool: String,
    pattern: String,
}

#[derive(Deserialize)]
struct MessageCreated {
    id: String,
    role: String,
}

#[derive(Deserialize)]
struct Compacted {
    id: String,
    summary: String,
    reason: String,
}

#[derive(Deserialize)]
struct PartUpdated {
    message_id: String,
    id: String,
    kind: String,
    data: Value,
}

/// Validate a projected event before writing its batch to disk, so a malformed
/// event rejects the whole batch cleanly.
pub(crate) fn validate(ev: &Event) -> Result<()> {
    match ev.kind.as_str() {
        kind::SESSION_CREATED => {
            let _ = SessionCreated::deserialize(&ev.data)?;
        }
        kind::SESSION_UPDATED => {
            let _ = SessionUpdated::deserialize(&ev.data)?;
        }
        kind::MESSAGE_CREATED => {
            let _ = MessageCreated::deserialize(&ev.data)?;
        }
        kind::MESSAGE_PART_UPDATED => {
            let _ = PartUpdated::deserialize(&ev.data)?;
        }
        kind::SESSION_COMPACTED => {
            let _ = Compacted::deserialize(&ev.data)?;
        }
        kind::PERMISSION_GRANTED => {
            let _ = Granted::deserialize(&ev.data)?;
        }
        _ => {}
    }
    Ok(())
}

// Projections read only the event, never the clock, so a rebuild reproduces
// the live state exactly. Kinds without a projection are log-only.
pub(crate) fn apply(state: &mut State, ev: &Event) -> Result<()> {
    let sid = &ev.aggregate_id;
    match ev.kind.as_str() {
        kind::SESSION_CREATED => {
            let d = SessionCreated::deserialize(&ev.data)?;
            state
                .sessions
                .entry(sid.clone())
                .or_insert_with(|| Session {
                    id: sid.clone(),
                    parent_id: d.parent_id,
                    title: d.title,
                    directory: d.directory,
                    model: d.model,
                    agent: d.agent.filter(|a| a != "build"),
                    slug: d.slug,
                    status: "idle".to_owned(),
                    created: ev.created,
                    updated: ev.created,
                    metadata: None,
                });
            state.recovery.entry(sid.clone()).or_default();
        }
        kind::SESSION_UPDATED => {
            let d = SessionUpdated::deserialize(&ev.data)?;
            if let Some(s) = state.sessions.get_mut(sid) {
                if let Some(title) = d.title {
                    s.title = title;
                }
                if let Some(model) = d.model {
                    s.model = Some(model);
                }
                if let Some(agent) = d.agent {
                    s.agent = (agent != "build").then_some(agent);
                }
                if let Some(status) = d.status {
                    s.status = status;
                }
                if let Some(directory) = d.directory {
                    s.directory = directory;
                }
                if let Some(metadata) = d.metadata {
                    s.metadata = Some(metadata);
                }
                if s.slug.is_none() {
                    s.slug = d.slug;
                }
                s.updated = ev.created;
            }
        }
        kind::SESSION_DELETED => {
            if let Some(msgs) = state.messages.remove(sid) {
                for m in msgs {
                    state.msg_index.remove(&m.message.id);
                }
            }
            state.transcript.remove(sid);
            state.sessions.remove(sid);
            state.recovery.remove(sid);
            state.recovery_trackers.remove(sid);
            state.grants.remove(sid);
            state.files.remove(sid);
        }
        kind::MESSAGE_CREATED => {
            let d = MessageCreated::deserialize(&ev.data)?;
            if !state.msg_index.contains_key(&d.id) {
                let public_id = if d.role == "user"
                    && let Some(rid) = ev.data["request_id"].as_str()
                {
                    rid.to_owned()
                } else {
                    d.id.clone()
                };
                let parts = state.orphan_parts.remove(&d.id).unwrap_or_default();
                let msg = Message {
                    id: d.id.clone(),
                    session_id: sid.clone(),
                    role: d.role,
                    data: ev.data.clone(),
                    created: ev.created,
                    parts,
                };
                let list = state.messages.entry(sid.clone()).or_default();
                let idx = list.len();
                list.push(StoredMessage {
                    ord: ev.stream_seq,
                    message: msg,
                });
                state.msg_index.insert(d.id.clone(), (sid.clone(), idx));
                state
                    .transcript
                    .entry(sid.clone())
                    .or_default()
                    .push(TranscriptRow {
                        kind: "message",
                        id: d.id,
                        rev: -ev.created,
                        synthetic: 0,
                        tie: -ev.stream_seq,
                        public_id,
                    });
            }
        }
        // A synthetic input is for the model, not a draft the user can resend,
        // so it stays in history. Restart recovery once rejected inputs that
        // its rerun then answered, with the reason `restart`; a rebuild must
        // not hide those.
        crate::input::UPDATED
            if ev.data["state"] == "rejected" && ev.data["reason"]["type"] != "restart" =>
        {
            if let Some(rid) = ev.data["request_id"].as_str()
                && let Some(msgs) = state.messages.get_mut(sid)
            {
                for m in msgs {
                    if m.message.role == "user"
                        && m.message.data["request_id"].as_str() == Some(rid)
                        && !is_truthy(&m.message.data["denied"])
                        && !is_truthy(&m.message.data["synthetic"])
                        && let Value::Object(map) = &mut m.message.data
                    {
                        map.insert("denied".to_owned(), Value::Bool(true));
                    }
                }
            }
        }
        kind::MESSAGE_PART_UPDATED => {
            let d = PartUpdated::deserialize(&ev.data)?;
            let target = if let Some((msg_sid, idx)) = state.msg_index.get(&d.message_id).cloned()
                && let Some(msgs) = state.messages.get_mut(&msg_sid)
                && let Some(stored) = msgs.get_mut(idx)
            {
                &mut stored.message.parts
            } else {
                state.orphan_parts.entry(d.message_id).or_default()
            };
            if let Some(part) = target.iter_mut().find(|p| p.id == d.id) {
                part.kind = d.kind;
                part.data = d.data.clone();
            } else {
                target.push(Part {
                    id: d.id,
                    kind: d.kind,
                    data: d.data.clone(),
                });
            }
            // A read, write, edit or change reminder records what a file's
            // mtime was when this session saw it; the newest part wins.
            if let (Some(path), Some(mtime)) = (
                d.data["file"]["path"].as_str(),
                d.data["file"]["mtime"].as_u64(),
            ) {
                state
                    .files
                    .entry(sid.clone())
                    .or_default()
                    .insert(PathBuf::from(path), mtime);
            }
        }
        kind::SESSION_COMPACTED => {
            let d = Compacted::deserialize(&ev.data)?;
            if !state.msg_index.contains_key(&d.id) {
                let msg = Message {
                    id: d.id.clone(),
                    session_id: sid.clone(),
                    role: "compaction".to_owned(),
                    data: json!({ "reason": d.reason }),
                    created: ev.created,
                    parts: vec![Part {
                        id: "summary".to_owned(),
                        kind: "summary".to_owned(),
                        data: json!({ "text": d.summary }),
                    }],
                };
                let list = state.messages.entry(sid.clone()).or_default();
                let idx = list.len();
                list.push(StoredMessage {
                    ord: ev.stream_seq,
                    message: msg,
                });
                state.msg_index.insert(d.id.clone(), (sid.clone(), idx));
                state
                    .transcript
                    .entry(sid.clone())
                    .or_default()
                    .push(TranscriptRow {
                        kind: "message",
                        id: d.id.clone(),
                        rev: -ev.created,
                        synthetic: 0,
                        tie: -ev.stream_seq,
                        public_id: d.id,
                    });
            }
        }
        kind::PERMISSION_GRANTED => {
            let d = Granted::deserialize(&ev.data)?;
            state
                .grants
                .entry(sid.clone())
                .or_default()
                .insert((d.tool, d.pattern));
        }
        "hook.decision" => {
            if ev.data["source"].as_str() == Some("aclp")
                && matches!(
                    ev.data["outcome"]["type"].as_str(),
                    Some("allow" | "deny" | "rewrite" | "context")
                )
            {
                let rows = state.transcript.entry(sid.clone()).or_default();
                if !rows.iter().any(|r| r.kind == "hook" && r.id == ev.id) {
                    rows.push(TranscriptRow {
                        kind: "hook",
                        id: ev.id.clone(),
                        rev: -ev.created,
                        synthetic: 1,
                        tie: -ev.aggregate_seq,
                        public_id: format!("msg_aclp_{}", ev.id),
                    });
                }
            }
        }
        "step.failed" => {
            if ev.data["message_id"].is_null() && !is_truthy(&ev.data["aborted"]) {
                let rows = state.transcript.entry(sid.clone()).or_default();
                if !rows.iter().any(|r| r.kind == "failure" && r.id == ev.id) {
                    rows.push(TranscriptRow {
                        kind: "failure",
                        id: ev.id.clone(),
                        rev: -ev.created,
                        synthetic: 2,
                        tie: -ev.aggregate_seq,
                        public_id: format!("msg_err_{}", ev.id),
                    });
                }
            }
        }
        _ => {}
    }
    if ev.kind != kind::SESSION_DELETED && !is_meta_aggregate(sid) {
        let tracker = state.recovery_trackers.entry(sid.clone()).or_default();
        if tracker.apply(ev) {
            state.recovery.insert(sid.clone(), tracker.summary());
        }
    }
    Ok(())
}
