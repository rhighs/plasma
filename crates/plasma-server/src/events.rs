//! Kernel signals rendered as the protocol events the TUI reducer handles.
//! Durable events translate without state; live deltas need to know whether
//! their part already started, which is per connection.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use plasma_kernel::{Signal, kind};
use plasma_store::Event;
use serde_json::{Value, json};

use crate::view;

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;

const OUTPUT_CAP: usize = 64 * 1024;

#[derive(Default)]
pub struct Translator {
    users: HashSet<String>,
    started: HashSet<(String, &'static str)>,
    output: HashMap<String, String>,
}

/// Live ids are unique for the process: a client remembers recent ids across
/// reconnects and drops repeats.
static LIVE: AtomicU64 = AtomicU64::new(0);

/// One SSE frame: the payload and, on the last frame of a durable event, the
/// stream cursor, so a resume from it never skips the event's other frames.
pub struct Out {
    pub seq: Option<i64>,
    pub json: Value,
}

impl Translator {
    pub fn with_input(
        &mut self,
        reader: &plasma_store::Reader,
        e: &Event,
    ) -> plasma_store::Result<Vec<Out>> {
        let mut out = self.durable(e);
        if matches!(
            e.kind.as_str(),
            kind::PROMPT_QUEUED | kind::PROMPT_CANCELLED | plasma_store::input::UPDATED
        ) && let Some(rid) = e.data["request_id"].as_str()
            && let Some(receipt) = reader.input_at(&e.aggregate_id, rid, e.stream_seq)?.val
        {
            for frame in &mut out {
                frame.seq = None;
            }
            out.push(Out {
                seq: Some(e.stream_seq),
                json: envelope(
                    &format!("{}:input", e.id),
                    "session.input.updated",
                    e.created,
                    receipt,
                    None,
                ),
            });
        }
        Ok(out)
    }

    pub fn signal(&mut self, s: &Signal) -> Vec<Out> {
        match s {
            Signal::Durable(e) => self.durable(e),
            Signal::Live {
                session_id,
                kind,
                data,
                ..
            } => self.live(session_id, kind, data),
        }
    }

    pub fn durable(&mut self, e: &Event) -> Vec<Out> {
        let sid = e.aggregate_id.as_str();
        let d = &e.data;
        let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
        // A compaction's summary call shows as its compaction message.
        let compaction = d.get("compaction") == Some(&json!(true));
        let warming = d.get("warming") == Some(&json!(true));
        let out: Vec<(&str, Value)> = match e.kind.as_str() {
            plasma_store::kind::MODEL_SELECTED => vec![("model.selected", json!({}))],
            kind::STEP_STARTED | kind::STEP_FINISHED | kind::STEP_FAILED
                if compaction || warming =>
            {
                Vec::new()
            }
            kind::PROMPT_QUEUED => {
                let syn = d.get("synthetic") == Some(&json!(true));
                let payload = if syn {
                    json!({
                        "text": d.get("text"),
                        "description": d.get("description"),
                        "metadata": d.get("metadata"),
                    })
                } else {
                    json!({ "text": d.get("text") })
                };
                vec![(
                    "session.inbox.enqueued",
                    json!({
                        "sessionID": sid,
                        "inboxID": d.get("request_id"),
                        "item": { "type": if syn { "synthetic" } else { "user" }, "payload": payload },
                    }),
                )]
            }
            kind::PROMPT_CANCELLED => vec![(
                "session.inbox.cancelled",
                json!({ "sessionID": sid, "inboxID": d.get("request_id") }),
            )],
            kind::MESSAGE_CREATED if d.get("role").and_then(Value::as_str) == Some("user") => {
                let id = d.get("id").and_then(Value::as_str).unwrap_or("");
                self.users.insert(id.to_owned());
                vec![(
                    "session.inbox.delivered",
                    json!({ "sessionID": sid, "inboxID": d.get("request_id").filter(|v| !v.is_null()).unwrap_or(&json!(id)) }),
                )]
            }
            kind::TURN_STARTED => vec![
                ("session.execution.started", json!({ "sessionID": sid })),
                (
                    "session.status",
                    json!({ "sessionID": sid, "status": { "type": "busy" } }),
                ),
            ],
            kind::STEP_RETRYING => {
                let mid = d.get("model_call_id").and_then(Value::as_str).unwrap_or("");
                self.started.retain(|(m, _)| m != mid);
                vec![(
                    "session.status",
                    json!({ "sessionID": sid, "status": {
                    "messageID": mid,
                    "type": "retry",
                    "attempt": d.get("attempt"),
                    "of": d.get("of"),
                    "message": d.get("error"),
                    "next": d.get("next_at"),
                    "wait": d.get("wait_ms"),
                } }),
                )]
            }
            "step.provider.started" => vec![(
                "session.status",
                json!({ "sessionID": sid, "status": { "type": "busy" } }),
            )],
            kind::STEP_STARTED => vec![(
                "session.step.started",
                json!({
                    "sessionID": sid,
                    "assistantMessageID": mid,
                    "agent": view::AGENT,
                    "model": view::model_ref(d.get("model").and_then(Value::as_str).unwrap_or("")),
                    "started": e.created,
                }),
            )],
            kind::MESSAGE_PART_UPDATED => self.part(sid, d),
            kind::STEP_FINISHED => vec![(
                "session.step.ended",
                json!({
                    "sessionID": sid,
                    "assistantMessageID": mid,
                    "finish": view::finish(d.get("finish").and_then(Value::as_str)),
                    "cost": d.get("cost").and_then(Value::as_f64).unwrap_or(0.0),
                    "tokens": view::Tokens::reported(d).map(view::Tokens::json),
                }),
            )],
            kind::STEP_FAILED if !mid.is_empty() => {
                let mut body = json!({
                    "sessionID": sid,
                    "assistantMessageID": mid,
                    "error": view::error(if d.get("aborted") == Some(&json!(true)) { "aborted" } else { "provider" }, d.get("error")),
                });
                if let Some(cause) = d.get("cause").and_then(|v| {
                    serde_json::from_value::<plasma_protocol::FailureCause>(v.clone()).ok()
                }) {
                    body["recoverable"] = json!(cause.retryable);
                    body["cause"] = json!(cause);
                }
                if let Some(tokens) = view::Tokens::reported(d) {
                    body["tokens"] = tokens.json();
                }
                vec![("session.step.failed", body)]
            }
            kind::TURN_FINISHED => {
                let ended = match view::outcome(d.get("reason").and_then(Value::as_str)) {
                    "failed" => "session.execution.failed",
                    "interrupted" => "session.execution.interrupted",
                    _ => "session.execution.succeeded",
                };
                let mut body = json!({ "sessionID": sid, "turnID": d.get("turn_id") });
                if ended == "session.execution.failed" {
                    if let Some(e) = d.get("error").filter(|e| !e.is_null()) {
                        body["error"] = e.clone();
                    }
                    if let Some(cause) = d.get("cause").and_then(|v| {
                        serde_json::from_value::<plasma_protocol::FailureCause>(v.clone()).ok()
                    }) {
                        body["recoverable"] = json!(cause.retryable);
                        body["cause"] = json!(cause);
                    }
                }
                vec![
                    (ended, body),
                    (
                        "session.status",
                        json!({ "sessionID": sid, "status": { "type": "idle" } }),
                    ),
                    ("session.idle", json!({ "sessionID": sid })),
                ]
            }
            kind::REQUEST_OPENED => match d.get("type").and_then(Value::as_str) {
                Some("question") => vec![("form.created", json!({ "form": view::form(sid, d) }))],
                _ => vec![("permission.asked", view::permission(sid, d))],
            },
            kind::REQUEST_RESOLVED => {
                let rid = d.get("request_id");
                let cancelled = d.pointer("/reply/type").and_then(Value::as_str) == Some("cancel");
                vec![
                    ("permission.replied", json!({ "requestID": rid })),
                    (
                        if cancelled {
                            "form.cancelled"
                        } else {
                            "form.replied"
                        },
                        json!({ "id": rid }),
                    ),
                ]
            }
            "skill.loading" | "skill.loaded" | "skill.failed" | "skill.canceled" => vec![(
                e.kind.as_str(),
                json!({ "sessionID": sid, "name": d["name"], "turnID": d["turn_id"] }),
            )],
            kind::HOOK_DECISION => view::hook_message(e)
                .map(|m| {
                    vec![(
                        "session.hook.decided",
                        json!({ "sessionID": sid, "message": m }),
                    )]
                })
                .unwrap_or_default(),
            kind::SESSION_UPDATED if d["model"].is_string() => {
                vec![("session.model.updated", json!({ "sessionID": sid }))]
            }
            kind::SESSION_UPDATED if d.get("metadata").is_some() => vec![(
                "session.updated",
                json!({ "sessionID": sid, "metadata": d["metadata"] }),
            )],
            kind::TASK_UPDATED => d
                .get("task")
                .and_then(|t| serde_json::from_value::<plasma_kernel::Task>(t.clone()).ok())
                .map(|t| vec![("task.updated", json!({ "task": view::task(&t, None) }))])
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let n = out.len();
        out.into_iter()
            .enumerate()
            .map(|(i, (t, data))| Out {
                seq: (i + 1 == n).then_some(e.stream_seq),
                json: envelope(&format!("{}:{i}", e.id), t, e.created, data, Some(e)),
            })
            .collect()
    }

    fn part(&mut self, sid: &str, d: &Value) -> Vec<(&'static str, Value)> {
        let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
        if self.users.contains(mid) {
            return Vec::new();
        }
        let p = d.get("data").unwrap_or(&Value::Null);
        let base = |extra: Value| {
            let mut v = json!({ "sessionID": sid, "assistantMessageID": mid });
            if let (Some(o), Some(x)) = (v.as_object_mut(), extra.as_object()) {
                o.extend(x.clone());
            }
            v
        };
        match d.get("kind").and_then(Value::as_str) {
            Some("text") => vec![(
                "session.text.ended",
                base(json!({ "ordinal": 0, "text": p.get("text") })),
            )],
            Some("reasoning") => vec![(
                "session.reasoning.ended",
                base(json!({ "ordinal": 0, "text": p.get("text") })),
            )],
            Some("tool") => {
                let id = p.get("call_id").cloned().unwrap_or(Value::Null);
                let input = p.get("input").cloned().unwrap_or_else(|| json!({}));
                match p.get("status").and_then(Value::as_str) {
                    Some("completed") => {
                        self.output.remove(id.as_str().unwrap_or(""));
                        vec![(
                            "session.tool.success",
                            base(json!({
                                "id": id,
                                "content": [{ "type": "text", "text": p.get("output") }],
                                "metadata": view::tool_metadata(p),
                                "executed": true,
                            })),
                        )]
                    }
                    Some("error") => {
                        self.output.remove(id.as_str().unwrap_or(""));
                        vec![(
                            "session.tool.failed",
                            base(json!({
                                "id": id,
                                "error": view::error("tool", p.get("output")),
                                "executed": true,
                            })),
                        )]
                    }
                    _ => vec![
                        (
                            "session.tool.input.started",
                            base(json!({ "id": id, "name": p.get("name") })),
                        ),
                        (
                            "session.tool.input.ended",
                            base(json!({ "id": id, "text": input.to_string() })),
                        ),
                        (
                            "session.tool.called",
                            base(json!({ "id": id, "input": input, "executed": true })),
                        ),
                    ],
                }
            }
            _ => Vec::new(),
        }
    }

    fn live(&mut self, sid: &str, k: &str, d: &Value) -> Vec<Out> {
        if k == plasma_kernel::PROMPT_SUGGESTED {
            return vec![Out {
                seq: None,
                json: envelope(&unique("live"), k, now(), d.clone(), None),
            }];
        }
        if k == kind::HOOK_SKIPPED {
            let data = json!({
                "sessionID": sid,
                "method": d.get("method"),
                "actor": d.get("actor"),
                "reason": d.get("reason"),
            });
            return vec![Out {
                seq: None,
                json: envelope(&unique("live"), "session.hook.skipped", now(), data, None),
            }];
        }
        if k == kind::MCP_FAILED {
            let data = json!({
                "sessionID": sid,
                "server": d.get("server"),
                "error": d.get("error"),
            });
            return vec![Out {
                seq: None,
                json: envelope(&unique("live"), "session.mcp.failed", now(), data, None),
            }];
        }
        if k != kind::PART_DELTA {
            return Vec::new();
        }
        let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
        let delta = d.get("delta").and_then(Value::as_str).unwrap_or("");
        let pid = d.get("part_id").and_then(Value::as_str).unwrap_or("");
        let base = json!({ "sessionID": sid, "assistantMessageID": mid });
        let with = |extra: Value| {
            let mut v = base.clone();
            if let (Some(o), Some(x)) = (v.as_object_mut(), extra.as_object()) {
                o.extend(x.clone());
            }
            v
        };
        let mut out: Vec<(&str, Value)> = Vec::new();
        match pid {
            "text" | "reasoning" => {
                let (started, delta_kind) = if pid == "text" {
                    ("session.text.started", "session.text.delta")
                } else {
                    ("session.reasoning.started", "session.reasoning.delta")
                };
                if self.started.insert((mid.to_owned(), "any")) {
                    out.push(("session.step.streamed", base.clone()));
                }
                let key = (
                    mid.to_owned(),
                    if pid == "text" { "text" } else { "reasoning" },
                );
                if self.started.insert(key) {
                    out.push((started, with(json!({ "ordinal": 0 }))));
                }
                out.push((delta_kind, with(json!({ "ordinal": 0, "delta": delta }))));
            }
            _ => {
                let Some(call) = pid.strip_prefix("tool:") else {
                    return Vec::new();
                };
                let acc = self.output.entry(call.to_owned()).or_default();
                acc.push_str(delta);
                if acc.len() > OUTPUT_CAP {
                    let mut cut = acc.len() - OUTPUT_CAP;
                    while !acc.is_char_boundary(cut) {
                        cut += 1;
                    }
                    acc.drain(..cut);
                }
                out.push((
                    "session.tool.progress",
                    with(json!({ "id": call, "metadata": { "output": acc } })),
                ));
            }
        }
        out.into_iter()
            .map(|(t, data)| Out {
                seq: None,
                json: envelope(&unique("live"), t, now(), data, None),
            })
            .collect()
    }
}

/// An id no other live frame of this process carries.
pub fn unique(prefix: &str) -> String {
    format!("{prefix}:{}", LIVE.fetch_add(1, Ordering::Relaxed) + 1)
}

pub fn envelope(id: &str, t: &str, created: i64, data: Value, e: Option<&Event>) -> Value {
    let mut v = json!({ "id": id, "type": t, "created": created, "data": data });
    if let Some(e) = e {
        v["durable"] = json!({
            "aggregateID": e.aggregate_id,
            "seq": e.aggregate_seq,
            "version": e.version,
        });
    }
    v
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
