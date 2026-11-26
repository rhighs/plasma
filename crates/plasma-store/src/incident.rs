//! A bounded metadata projection of the durable state at one snapshot.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::{Reader, Result, Snapshot, State};

impl Reader {
    /// Read allowlisted session, turn, and message metadata without opening a writer.
    pub fn incident(&self, selector: &str) -> Result<Snapshot<Option<Value>>> {
        let target = self.with_state(|s| {
            let sid = if selector == "last" {
                s.sessions
                    .values()
                    .filter(|sess| sess.parent_id.is_none())
                    .max_by(|a, b| a.updated.cmp(&b.updated).then_with(|| b.id.cmp(&a.id)))
                    .map(|sess| sess.id.clone())
            } else {
                s.sessions
                    .contains_key(selector)
                    .then(|| selector.to_owned())
            };
            let Some(sid) = sid else {
                return Ok(None);
            };
            let mut child_ids: Vec<String> = s
                .sessions
                .values()
                .filter(|sess| sess.parent_id.as_deref() == Some(sid.as_str()))
                .map(|sess| sess.id.clone())
                .collect();
            child_ids.sort_unstable();
            Ok(Some((sid, child_ids)))
        })?;
        let Some((sid, child_ids)) = target else {
            return self.snapshot(|_| Ok(None));
        };
        let to_load: Vec<String> = std::iter::once(sid.clone())
            .chain(child_ids.iter().take(16).cloned())
            .collect();
        self.read_with(
            |s| to_load.iter().any(|id| !s.loaded_aggs.contains(id)),
            |s| {
                for id in &to_load {
                    s.ensure_aggregate(id)?;
                }
                Ok(())
            },
            |s| {
                let children_truncated = child_ids.len() > 16;
                let children: Vec<Value> = child_ids
                    .iter()
                    .take(16)
                    .filter_map(|id| session_view(s, id))
                    .collect();

                let recent: Vec<Value> = s
                    .messages
                    .get(&sid)
                    .into_iter()
                    .flat_map(|msgs| msgs.iter().rev())
                    .take(33)
                    .map(|m| {
                        json!({
                            "id": internal_id(&m.message.id, "msg_"),
                            "role": label(&m.message.role, &["user", "assistant", "compaction"]),
                            "created_ms": m.message.created,
                        })
                    })
                    .collect();
                let Some(root) = session_view(s, &sid) else {
                    return Ok(Snapshot {
                        at: s.head,
                        val: None,
                    });
                };
                Ok(Snapshot {
                    at: s.head,
                    val: Some(json!({
                        "session": root,
                        "children": children,
                        "children_truncated": children_truncated,
                        "transcript": {
                            "source": "durable_projection",
                            "order": "newest_first",
                            "truncated": recent.len() > 32,
                            "messages": &recent[..recent.len().min(32)],
                        },
                        "retention_floor": s.floor,
                    })),
                })
            },
        )
    }
}

fn label<'a>(value: &str, labels: &'a [&str]) -> Option<&'a str> {
    labels.iter().copied().find(|&label| label == value)
}

fn internal_id<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let suffix = value.strip_prefix(prefix)?;
    (suffix.len() == 17 && suffix.bytes().all(|b| b.is_ascii_hexdigit())).then_some(value)
}

fn session_id(value: &str) -> Option<&str> {
    let uuid = value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    if uuid {
        Some(value)
    } else {
        internal_id(value, "ses_")
    }
}

fn session_view(s: &State, sid: &str) -> Option<Value> {
    let sess = s.sessions.get(sid)?;
    let cursor = s
        .aggregate_events(sid)
        .last()
        .map(|ev| (ev.stream_seq, ev.aggregate_seq));
    let active = if sess.status == "running" {
        active_turn(s, sid)
    } else {
        Value::Null
    };
    Some(json!({
        "id": session_id(sid),
        "status": label(&sess.status, &["idle", "running", "archived"]),
        "updated_ms": sess.updated,
        "last_event": cursor.map(|(stream, session)| json!({"stream_seq": stream, "session_seq": session})),
        "active_turn": active,
        "active_turn_unavailable": sess.status == "running" && active.is_null(),
    }))
}

fn active_turn(s: &State, sid: &str) -> Value {
    let turn = s
        .aggregate_events(sid)
        .rev()
        .find(|ev| matches!(ev.kind.as_str(), "turn.started" | "turn.finished"));
    let Some(turn) = turn else {
        return Value::Null;
    };
    if turn.kind != "turn.started" {
        return Value::Null;
    }
    let Some(turn_id) = turn.data["turn_id"].as_str() else {
        return Value::Null;
    };
    let turn_seq = turn.aggregate_seq;
    let step = s
        .aggregate_events(sid)
        .rev()
        .take_while(|ev| ev.aggregate_seq > turn_seq)
        .find(|ev| {
            matches!(
                ev.kind.as_str(),
                "step.started" | "step.finished" | "step.failed"
            )
        });
    let pending = pending_requests(s, sid, turn_seq);
    let mut result = json!({
        "id": internal_id(turn_id, "turn_"),
        "started_ms": turn.created,
        "step": null,
        "recorded_phase": "between_steps_or_unavailable",
        "recorded_pending_requests": pending,
    });
    if let Some(step) = step
        && step.kind == "step.started"
        && let Some(mid) = step.data["message_id"].as_str()
    {
        let retry = s
            .aggregate_events(sid)
            .rev()
            .take_while(|ev| ev.aggregate_seq > step.aggregate_seq)
            .find(|ev| ev.kind == "step.retrying" && ev.data["model_call_id"].as_str() == Some(mid))
            .map(|ev| {
                json!({
                    "attempt": ev.data["attempt"].as_i64(),
                    "of": ev.data["of"].as_i64(),
                    "next_at_ms": ev.data["next_at"].as_i64(),
                })
            });

        let mut tools: usize = 0;
        let mut tool_running = false;
        if let Some((msg_sid, idx)) = s.msg_index.get(mid)
            && let Some(msg) = s.messages.get(msg_sid).and_then(|v| v.get(*idx))
        {
            for p in &msg.message.parts {
                if p.kind == "tool" {
                    let st = p.data["status"].as_str();
                    if matches!(st, Some("pending" | "running")) {
                        tools += 1;
                    }
                    if st == Some("running") {
                        tool_running = true;
                    }
                }
            }
        }

        let provider_phase = s
            .aggregate_events(sid)
            .rev()
            .take_while(|ev| ev.aggregate_seq > step.aggregate_seq)
            .find(|ev| {
                matches!(
                    ev.kind.as_str(),
                    "step.provider.started" | "step.provider.finished"
                ) && ev.data["message_id"].as_str() == Some(mid)
            })
            .map(|ev| ev.kind.as_str());

        result["step"] = json!({
            "number": step.data["step"].as_i64(),
            "message_id": internal_id(mid, "msg_"),
            "started_ms": step.created,
            "last_recorded_retry": retry,
            "unfinished_tool_parts": tools.min(16),
            "unfinished_tool_parts_truncated": tools > 16,
        });
        result["recorded_phase"] = json!(if tool_running {
            "tool_running"
        } else if tools > 0 {
            "tool_parts_unfinished"
        } else if provider_phase == Some("step.provider.started") {
            "provider_in_flight"
        } else {
            "step_open"
        });
    }
    result
}

fn pending_requests(s: &State, sid: &str, turn_seq: i64) -> Value {
    let mut open = HashMap::new();
    for (count, ev) in s
        .aggregate_events(sid)
        .filter(|ev| ev.aggregate_seq > turn_seq)
        .filter(|ev| matches!(ev.kind.as_str(), "request.opened" | "request.resolved"))
        .enumerate()
    {
        if count == 64 {
            return json!({"unavailable": "request_event_limit"});
        }
        let Some(id) = ev.data["request_id"].as_str() else {
            continue;
        };
        if ev.kind == "request.resolved" {
            open.remove(id);
        } else {
            let kind = ev.data["type"].as_str().unwrap_or("");
            open.insert(id, label(kind, &["permission", "question"]));
        }
    }
    json!({
        "permissions": open.values().filter(|v| **v == Some("permission")).count(),
        "questions": open.values().filter(|v| **v == Some("question")).count(),
    })
}
