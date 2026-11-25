use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Event, Message, Part, Result, Session, State, StoredMessage, TranscriptRow, is_truthy, kind,
};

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
    Ok(())
}
