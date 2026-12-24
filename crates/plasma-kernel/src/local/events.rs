use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::{Signal, kind};
use plasma_protocol::{DurableEvent, Event};
use plasma_store::{Event as StoredEvent, Reader, Tail};
use serde_json::{Value, json};

use tokio::sync::{broadcast, mpsc};

use super::{App, view};

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;

const BACKLOG_PAGE: usize = 512;
const OUTPUT_CAP: usize = 64 * 1024;

const PROGRESS_EVERY: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct Translator {
    users: HashSet<String>,
    started: HashSet<(String, &'static str, u64)>,
    tool_inputs: HashSet<(String, String)>,
    output: HashMap<String, Progress>,
}

#[derive(Default)]
struct Progress {
    sid: String,
    mid: String,
    out: String,
    queued: Option<bool>,
    queue_reason: Option<String>,
    sent: Option<Instant>,
    held: bool,
}

impl Progress {
    fn event(&self, call: &str) -> Out {
        let mut meta = serde_json::Map::new();
        meta.insert("output".into(), json!(self.out));
        if let Some(q) = self.queued {
            meta.insert("queued".into(), json!(q));
        }
        if let Some(reason) = &self.queue_reason {
            meta.insert("queue_reason".into(), json!(reason));
        }
        let data = json!({
            "sessionID": self.sid,
            "assistantMessageID": self.mid,
            "id": call,
            "metadata": Value::Object(meta),
        });
        Out {
            seq: None,
            event: envelope(&unique("live"), "session.tool.progress", now(), data, None),
        }
    }
}

static LIVE: AtomicU64 = AtomicU64::new(0);

pub struct Out {
    pub seq: Option<i64>,
    pub event: Event,
}

impl Translator {
    pub fn with_input(
        &mut self,
        reader: &plasma_store::Reader,
        e: &StoredEvent,
    ) -> plasma_store::Result<Vec<Out>> {
        let mut ordinal = e.data.pointer("/data/ordinal").and_then(Value::as_u64);
        if e.kind == kind::MESSAGE_PART_UPDATED
            && e.data["kind"] == "reasoning"
            && ordinal.is_none()
            && (view::visible_reasoning(&e.data["data"]).is_some()
                || legacy_reasoning_clear(&e.data["data"]))
            && let Some(mid) = e.data["message_id"].as_str()
            && let Some(id) = e.data["id"].as_str()
            && !self.users.contains(mid)
        {
            ordinal = reader.reasoning_ordinal(&e.aggregate_id, mid, id, e.stream_seq)?;
        }
        let mut out = self.durable_with_ordinal(e, ordinal);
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
                event: envelope(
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

    pub fn durable(&mut self, e: &StoredEvent) -> Vec<Out> {
        self.durable_with_ordinal(e, e.data.pointer("/data/ordinal").and_then(Value::as_u64))
    }

    fn durable_with_ordinal(&mut self, e: &StoredEvent, ordinal: Option<u64>) -> Vec<Out> {
        let sid = e.aggregate_id.as_str();
        let d = &e.data;
        let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
        if matches!(e.kind.as_str(), kind::STEP_FINISHED | kind::STEP_FAILED) {
            self.started.retain(|(m, _, _)| m != mid);
            self.tool_inputs.retain(|(m, _)| m != mid);
            self.output.retain(|_, p| p.mid != mid);
        }
        let compaction = d.get("compaction") == Some(&json!(true));
        let out: Vec<(&str, Value)> = match e.kind.as_str() {
            plasma_store::kind::MODEL_SELECTED => vec![("model.selected", json!({}))],
            kind::STEP_STARTED if compaction => {
                vec![compaction_updated(sid, mid, "running", e.created, None)]
            }
            kind::STEP_FAILED if compaction => {
                let mut out = vec![compaction_updated(sid, mid, "failed", e.created, None)];
                if view::Tokens::reported(d).is_some() {
                    out.push(("session.usage.updated", json!({ "sessionID": sid })));
                }
                out
            }
            kind::STEP_FINISHED if compaction => Vec::new(),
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
                self.started.retain(|(m, _, _)| m != mid);
                self.tool_inputs.retain(|(m, _)| m != mid);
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
                    "model": view::model_ref(d.get("model").and_then(Value::as_str).unwrap_or("")),
                    "started": e.created,
                }),
            )],
            kind::MESSAGE_PART_UPDATED => self.part(sid, d, ordinal),
            kind::STEP_FINISHED => vec![(
                "session.step.ended",
                json!({
                    "sessionID": sid,
                    "assistantMessageID": mid,
                    "finish": view::finish(d.get("finish").and_then(Value::as_str)),
                    "cost": d.get("cost").and_then(Value::as_f64).unwrap_or(0.0),
                    "tokens": view::Tokens::context(d).map(view::Tokens::json),
                    "billedTokens": d.get("context_usage").and_then(|_| view::Tokens::reported(d)).map(view::Tokens::json),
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
                if d.get("context_usage").is_some() {
                    body["billedTokens"] = json!(view::Tokens::reported(d).map(view::Tokens::json));
                }
                if let Some(tokens) = view::Tokens::context(d) {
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
                Some("question") => vec![(
                    "form.created",
                    json!({ "form": view::form(sid, d, e.created) }),
                )],
                _ => Vec::new(),
            },
            kind::REQUEST_DEFERRED => vec![(
                "form.deferred",
                json!({"sessionID":sid, "id":d["request_id"]}),
            )],
            kind::REQUEST_RESOLVED => {
                let rid = d.get("request_id");
                let cancelled = d.pointer("/reply/type").and_then(Value::as_str) == Some("cancel");
                vec![(
                    if cancelled {
                        "form.cancelled"
                    } else {
                        "form.replied"
                    },
                    json!({ "id": rid, "reason": d["reason"] }),
                )]
            }
            "skill.loading" | "skill.loaded" | "skill.failed" | "skill.canceled" => vec![(
                e.kind.as_str(),
                json!({ "sessionID": sid, "name": d["name"], "turnID": d["turn_id"] }),
            )],
            kind::SESSION_UPDATED if d["model"].is_string() => {
                vec![("session.model.updated", json!({ "sessionID": sid }))]
            }
            kind::SESSION_UPDATED if d.get("title").is_some() || d.get("metadata").is_some() => {
                let mut body = json!({ "sessionID": sid });
                for key in ["title", "metadata"] {
                    if let Some(val) = d.get(key) {
                        body[key] = val.clone();
                    }
                }
                vec![("session.updated", body)]
            }
            kind::TASK_UPDATED => d
                .get("task")
                .and_then(|t| serde_json::from_value::<crate::Task>(t.clone()).ok())
                .map(|t| vec![("task.updated", json!({ "task": view::task(&t, None) }))])
                .unwrap_or_default(),
            kind::SESSION_COMPACTED => vec![
                compaction_updated(
                    sid,
                    d.get("id").and_then(Value::as_str).unwrap_or(""),
                    "completed",
                    e.created,
                    d.get("summary"),
                ),
                ("session.model.updated", json!({ "sessionID": sid })),
            ],
            kind::TODO_UPDATED => vec![(
                "session.todo",
                json!({ "sessionID": sid, "todos": d.get("todos").cloned().unwrap_or_else(|| json!([])) }),
            )],
            _ => Vec::new(),
        };
        let n = out.len();
        out.into_iter()
            .enumerate()
            .map(|(i, (t, data))| Out {
                seq: (i + 1 == n).then_some(e.stream_seq),
                event: envelope(&format!("{}:{i}", e.id), t, e.created, data, Some(e)),
            })
            .collect()
    }

    fn part(&mut self, sid: &str, d: &Value, ordinal: Option<u64>) -> Vec<(&'static str, Value)> {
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
            Some("reasoning") => {
                let Some(ordinal) = ordinal else {
                    return Vec::new();
                };
                let Some(text) =
                    view::visible_reasoning(p).or_else(|| legacy_reasoning_clear(p).then_some(""))
                else {
                    return Vec::new();
                };
                vec![(
                    "session.reasoning.ended",
                    base(json!({ "ordinal": ordinal, "text": text })),
                )]
            }
            Some("tool") => {
                let id = p.get("call_id").cloned().unwrap_or(Value::Null);
                let call_id = id.as_str().unwrap_or("");
                let input = p.get("input").cloned().unwrap_or_else(|| json!({}));
                match p.get("status").and_then(Value::as_str) {
                    Some("completed") => {
                        self.output.remove(call_id);
                        vec![(
                            "session.tool.success",
                            base(json!({
                                "id": id,
                                "content": [{ "type": "text", "text": p.get("output") }],
                                "metadata": view::tool_metadata(p),
                                "executed": true,
                                "elapsed": p.get("elapsed_ms"),
                            })),
                        )]
                    }
                    Some("error") => {
                        self.output.remove(call_id);
                        let mut out = Vec::new();
                        if !call_id.is_empty()
                            && self
                                .tool_inputs
                                .insert((mid.to_owned(), call_id.to_owned()))
                        {
                            out.push((
                                "session.tool.input.started",
                                base(json!({ "id": id, "name": p.get("name") })),
                            ));
                        }
                        out.push((
                            "session.tool.failed",
                            base(json!({
                                "id": id,
                                "error": view::error("tool", p.get("output")),
                                "metadata": view::tool_metadata(p),
                                "executed": true,
                                "elapsed": p.get("elapsed_ms"),
                            })),
                        ));
                        out
                    }
                    _ => {
                        if !call_id.is_empty() {
                            self.tool_inputs
                                .insert((mid.to_owned(), call_id.to_owned()));
                        }
                        vec![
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
                        ]
                    }
                }
            }
            _ => Vec::new(),
        }
    }

    fn live(&mut self, sid: &str, k: &str, d: &Value) -> Vec<Out> {
        if matches!(
            k,
            crate::ACTIVITY | kind::RESOURCES_UPDATED | kind::MCP_CHANGED
        ) {
            return vec![Out {
                seq: None,
                event: envelope(&unique("live"), k, now(), d.clone(), None),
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
                event: envelope(&unique("live"), "session.mcp.failed", now(), data, None),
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
                let (part, started, delta_kind, ordinal) = if pid == "text" {
                    ("text", "session.text.started", "session.text.delta", 0)
                } else {
                    let Some(ordinal) = d["ordinal"].as_u64().filter(|_| !delta.is_empty()) else {
                        return Vec::new();
                    };
                    (
                        "reasoning",
                        "session.reasoning.started",
                        "session.reasoning.delta",
                        ordinal,
                    )
                };
                if self.started.insert((mid.to_owned(), "any", 0)) {
                    out.push(("session.step.streamed", base.clone()));
                }
                if self.started.insert((mid.to_owned(), part, ordinal)) {
                    out.push((started, with(json!({ "ordinal": ordinal }))));
                }
                out.push((
                    delta_kind,
                    with(json!({ "ordinal": ordinal, "delta": delta })),
                ));
            }
            _ => {
                if let Some(call) = pid.strip_prefix("tool_input:") {
                    let Some(name) = d.get("name").and_then(Value::as_str) else {
                        return Vec::new();
                    };
                    if self.started.insert((mid.to_owned(), "any", 0)) {
                        out.push(("session.step.streamed", base.clone()));
                    }
                    if self.tool_inputs.insert((mid.to_owned(), call.to_owned())) {
                        out.push((
                            "session.tool.input.started",
                            with(json!({ "id": call, "name": name })),
                        ));
                    }
                } else if let Some(call) = pid.strip_prefix("tool:") {
                    let p = self.output.entry(call.to_owned()).or_default();
                    sid.clone_into(&mut p.sid);
                    mid.clone_into(&mut p.mid);
                    let queued_changed = if let Some(q) = d.get("queued").and_then(Value::as_bool) {
                        p.queued = Some(q);
                        p.queue_reason = if q {
                            d.get("queue_reason")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        } else {
                            None
                        };
                        true
                    } else {
                        false
                    };
                    if !delta.is_empty() {
                        p.out.push_str(delta);
                        if p.out.len() > OUTPUT_CAP {
                            let mut cut = p.out.len() - OUTPUT_CAP;
                            while !p.out.is_char_boundary(cut) {
                                cut += 1;
                            }
                            p.out.drain(..cut);
                        }
                    }
                    let at = Instant::now();
                    if !queued_changed && p.sent.is_some_and(|t| at < t + PROGRESS_EVERY) {
                        p.held = true;
                    } else {
                        p.sent = Some(at);
                        p.held = false;
                        return vec![p.event(call)];
                    }
                } else {
                    return Vec::new();
                }
            }
        }
        out.into_iter()
            .map(|(t, data)| Out {
                seq: None,
                event: envelope(&unique("live"), t, now(), data, None),
            })
            .collect()
    }

    pub fn next_flush(&self) -> Option<Instant> {
        self.output
            .values()
            .filter(|p| p.held)
            .filter_map(|p| Some(p.sent? + PROGRESS_EVERY))
            .min()
    }

    pub fn flush(&mut self, at: Instant) -> Vec<Out> {
        let mut out = Vec::new();
        for (call, p) in &mut self.output {
            if p.held && p.sent.is_none_or(|t| at >= t + PROGRESS_EVERY) {
                p.held = false;
                p.sent = Some(at);
                out.push(p.event(call));
            }
        }
        out
    }
}

fn compaction_updated(
    sid: &str,
    id: &str,
    status: &str,
    created: i64,
    summary: Option<&Value>,
) -> (&'static str, Value) {
    (
        "session.compaction.updated",
        json!({
            "sessionID": sid,
            "message": {
                "type": "compaction",
                "id": id,
                "time": { "created": created },
                "status": status,
                "summary": summary,
            },
        }),
    )
}

fn legacy_reasoning_clear(part: &Value) -> bool {
    part.get("ordinal").is_none() && part.get("text").and_then(Value::as_str) == Some("")
}

pub fn unique(prefix: &str) -> String {
    format!("{prefix}:{}", LIVE.fetch_add(1, Ordering::Relaxed) + 1)
}

fn envelope(id: &str, t: &str, created: i64, data: Value, e: Option<&StoredEvent>) -> Event {
    Event {
        id: id.to_owned(),
        event_type: t.to_owned(),
        created: created as f64,
        data,
        durable: e.map(|e| DurableEvent {
            aggregate_id: e.aggregate_id.clone(),
            seq: u64::try_from(e.aggregate_seq).unwrap_or_default(),
            version: e.version,
        }),
        metadata: None,
        location: None,
    }
}

pub fn now() -> i64 {
    crate::now()
}

type Delivery = (Event, Option<i64>);

pub(crate) async fn subscribe(
    app: Arc<App>,
    after: Option<i64>,
) -> plasma_protocol::Result<mpsc::Receiver<Delivery>> {
    let rx = app.k.subscribe();
    let last = match after {
        Some(cursor) => cursor,
        None => app.blocking(|r| Ok(r.head()?)).await?,
    };
    let (tx, out) = mpsc::channel(256);
    tokio::spawn(async move {
        tokio::select! {
            () = tx.closed() => {}
            () = follow(&app, rx, &tx, last, after.is_some()) => {}
        }
    });
    Ok(out)
}

async fn follow(
    app: &App,
    mut rx: broadcast::Receiver<Signal>,
    tx: &mpsc::Sender<Delivery>,
    last: i64,
    replay: bool,
) {
    let mut stream = Stream {
        last,
        floor: last,
        ..Stream::default()
    };
    let connected = envelope("connected", "kernel.ready", 0, json!({}), None);
    if tx.send((connected, None)).await.is_err() {
        return;
    }
    if replay && !stream.catch_up(app, tx).await {
        return;
    }
    loop {
        let due = stream.tr.next_flush();
        let out = tokio::select! {
            signal = rx.recv() => match signal {
                Ok(Signal::Durable(e)) => {
                    if e.stream_seq <= stream.last {
                        continue;
                    }
                    stream.last = e.stream_seq;
                    match stream.read(app, move |st, r| st.tr.with_input(r, &e)).await {
                        Some(Ok(out)) => out,
                        Some(Err(_)) => {
                            send(tx, [reset(stream.last, stream.last)]).await;
                            return;
                        }
                        None => return,
                    }
                }
                Ok(live) => {
                    if let Signal::Live { after, .. } = &live
                        && *after < stream.floor
                    {
                        continue;
                    }
                    stream.tr.signal(&live)
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let last = stream.last;
                    if !stream.catch_up(app, tx).await {
                        return;
                    }
                    vec![reset(last, stream.last)]
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            () = async {
                match due {
                    Some(at) => tokio::time::sleep_until(at.into()).await,
                    None => std::future::pending().await,
                }
            } => stream.tr.flush(Instant::now()),
        };
        if !send(tx, out).await {
            return;
        }
    }
}

async fn send(tx: &mpsc::Sender<Delivery>, events: impl IntoIterator<Item = Out>) -> bool {
    for out in events {
        if tx.send((out.event, out.seq)).await.is_err() {
            return false;
        }
    }
    true
}

fn reset(floor: i64, head: i64) -> Out {
    Out {
        seq: Some(head),
        event: envelope(
            &unique("reset"),
            "stream.reset",
            now(),
            json!({ "floor": floor, "head": head }),
            None,
        ),
    }
}

#[derive(Default)]
struct Stream {
    tr: Translator,
    last: i64,
    floor: i64,
}

impl Stream {
    async fn read<T: Send + 'static>(
        &mut self,
        app: &App,
        f: impl FnOnce(&mut Self, &Reader) -> T + Send + 'static,
    ) -> Option<T> {
        let mut st = std::mem::take(self);
        let (st, out) = app
            .blocking(move |r| {
                let out = f(&mut st, r);
                Ok((st, out))
            })
            .await
            .ok()?;
        *self = st;
        Some(out)
    }

    async fn catch_up(&mut self, app: &App, tx: &mpsc::Sender<Delivery>) -> bool {
        loop {
            let Some((out, more)) = self.read(app, Self::pull).await else {
                return false;
            };
            if !send(tx, out).await {
                return false;
            }
            if !more {
                self.floor = self.last;
                return true;
            }
        }
    }

    fn pull(&mut self, r: &Reader) -> (Vec<Out>, bool) {
        let events = match r.events_after(self.last, BACKLOG_PAGE) {
            Ok(Tail::Events(events)) => events,
            Ok(Tail::Reset { floor, head }) => {
                self.last = head;
                return (vec![reset(floor, head)], false);
            }
            Err(_) => {
                let last = self.last;
                self.last = r.head().unwrap_or(last).max(last);
                return (vec![reset(last, self.last)], false);
            }
        };
        let mut out = Vec::new();
        for e in &events {
            self.last = e.stream_seq;
            match self.tr.with_input(r, e) {
                Ok(projected) => out.extend(projected),
                Err(_) => {
                    out.push(reset(self.last, self.last));
                    return (out, false);
                }
            }
        }
        (out, !events.is_empty())
    }
}
