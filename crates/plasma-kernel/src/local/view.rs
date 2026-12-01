//! Store projections rendered in the shapes `plasma-protocol` decodes.

use std::collections::HashMap;

use crate::{Message, Part, Session, Task, kind};
use plasma_store::Event;
use serde_json::{Value, json};

/// `<provider>/<model>#<effort>`; the effort is the TUI's variant.
pub fn model_ref(model: &str) -> Value {
    let (model, variant) = model
        .split_once('#')
        .map_or((model, None), |(m, v)| (m, Some(v)));
    let (provider, id) = model.split_once('/').unwrap_or(("", model));
    let mut v = json!({ "id": id, "providerID": provider });
    if let Some(e) = variant {
        v["variant"] = json!(e);
    }
    v
}

/// A stable id for a directory, so sessions in one checkout share a project.
pub fn project_id(dir: &str) -> String {
    let h = dir.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("prj_{h:016x}")
}

pub fn location(dir: &str) -> Value {
    json!({
        "directory": dir,
        "project": { "id": project_id(dir), "directory": dir, "canonical": dir },
    })
}

#[derive(Default)]
pub struct Totals {
    cost: f64,
    tokens: Tokens,
    last_step: Option<(i64, Option<Tokens>)>,
    outcome: Option<&'static str>,
    idle: Option<i64>,
}

#[derive(Default, Clone, Copy)]
pub struct Tokens {
    input: f64,
    output: f64,
    reasoning: f64,
    read: f64,
    write: f64,
}

impl Tokens {
    pub fn reported(data: &Value) -> Option<Self> {
        let usage = data.get("usage")?;
        ["input", "output", "cache_read", "cache_write", "reasoning"]
            .iter()
            .any(|key| usage.get(key).and_then(Value::as_u64).is_some())
            .then(|| Self::from_usage(usage))
    }

    pub fn from_usage(u: &Value) -> Self {
        let f = |k: &str| u.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        Self {
            input: f("input"),
            output: f("output"),
            reasoning: f("reasoning"),
            read: f("cache_read"),
            write: f("cache_write"),
        }
    }

    pub fn json(self) -> Value {
        json!({
            "input": self.input,
            "output": self.output,
            "reasoning": self.reasoning,
            "cache": { "read": self.read, "write": self.write },
        })
    }

    fn add(&mut self, o: Self) {
        self.input += o.input;
        self.output += o.output;
        self.reasoning += o.reasoning;
        self.read += o.read;
        self.write += o.write;
    }
}

/// Usage and the last outcome, folded from the session's events.
pub fn totals(evs: &[Event]) -> Totals {
    let mut t = Totals::default();
    for e in evs {
        match e.kind.as_str() {
            kind::STEP_FINISHED | kind::STEP_FAILED => {
                t.cost += e.data.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
                let tokens = Tokens::reported(&e.data);
                if let Some(tokens) = tokens {
                    t.tokens.add(tokens);
                }
                if e.data["message_id"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty())
                    && e.data.get("warming") != Some(&json!(true))
                    && e.data.get("compaction") != Some(&json!(true))
                    && t.last_step.is_none_or(|(seq, _)| e.aggregate_seq > seq)
                {
                    t.last_step = Some((e.aggregate_seq, tokens));
                }
            }
            kind::TURN_FINISHED => {
                t.outcome = Some(outcome(e.data.get("reason").and_then(Value::as_str)));
                t.idle = Some(e.created);
            }
            _ => {}
        }
    }
    t
}

pub fn outcome(reason: Option<&str>) -> &'static str {
    match reason {
        Some("failed") => "failed",
        Some("interrupted") => "interrupted",
        _ => "succeeded",
    }
}

pub fn session(s: &Session, t: &Totals) -> Value {
    let mut v = json!({
        "id": s.id,
        "parentID": s.parent_id,
        "projectID": project_id(&s.directory),
        "agent": s.agent,
        "model": s.model.as_deref().map(model_ref),
        "cost": t.cost,
        "tokens": t.tokens.json(),
        "outcome": t.outcome,
        "time": { "created": s.created, "updated": s.updated, "idle": t.idle },
        "title": (!s.title.is_empty()).then_some(&s.title),
        "location": { "directory": s.directory },
        "metadata": s.metadata,
    });
    if !std::path::Path::new(&s.directory).is_dir() {
        v["missing"] = json!(true);
    }
    v
}

/// Messages newest first, with step results joined from the event log.
pub fn messages(msgs: &[Message], evs: &[Event]) -> Vec<Value> {
    let steps: HashMap<&str, &Event> = evs
        .iter()
        .filter(|e| e.kind == kind::STEP_FINISHED || e.kind == kind::STEP_FAILED)
        .filter_map(|e| Some((e.data.get("message_id")?.as_str()?, e)))
        .collect();
    let msg_seq: HashMap<&str, i64> = evs
        .iter()
        .filter(|e| e.kind == kind::MESSAGE_CREATED || e.kind == kind::SESSION_COMPACTED)
        .filter_map(|e| Some((e.data.get("id")?.as_str()?, e.stream_seq)))
        .collect();
    let mut all: Vec<(i64, i64, usize, Value)> = msgs
        .iter()
        .enumerate()
        .rev()
        .map(|(idx, m)| {
            let v = match m.role.as_str() {
                "user" => user(m),
                "compaction" => compaction(m, steps.get(m.id.as_str()).copied()),
                _ => assistant(m, steps.get(m.id.as_str()).copied()),
            };
            let seq = msg_seq.get(m.id.as_str()).copied().unwrap_or(0);
            (m.created, seq, idx, v)
        })
        .collect();
    all.extend(
        evs.iter()
            .rev()
            .filter(|e| e.kind == kind::STEP_FAILED)
            .filter(|e| e.data.get("message_id").and_then(Value::as_str).is_none())
            .map(|e| (e.created, e.stream_seq, usize::MAX, turn_failure(e))),
    );
    all.sort_by(|a, b| (b.0, b.1, b.2).cmp(&(a.0, a.1, a.2)));
    all.into_iter().map(|(_, _, _, v)| v).collect()
}

/// A turn that failed before its first message, as a durable row the client
/// renders in the failed tone; the transcript would otherwise end without
/// saying why no answer arrived.
fn turn_failure(e: &Event) -> Value {
    json!({
        "type": "synthetic",
        "id": format!("msg_err_{}", e.id),
        "time": { "created": e.created },
        "text": e.data.get("error").and_then(Value::as_str).unwrap_or("the turn failed"),
        "description": "turn failed",
        "metadata": { "source": "turn-failed" },
    })
}

pub fn message_id(m: &Message) -> &str {
    m.data
        .get("request_id")
        .and_then(Value::as_str)
        .unwrap_or(&m.id)
}

/// What the kernel added on its own, from the ids of a message's parts, and a
/// one-line summary of it.
fn injection(parts: &[&plasma_store::Part]) -> (&'static str, String) {
    let n = parts.len();
    match parts.first().map(|p| p.id.split(':').next().unwrap_or("")) {
        Some("reminder") => (
            "reminder",
            format!("{n} file{} changed on disk", if n == 1 { "" } else { "s" }),
        ),
        Some("mcp") => ("mcp", "the MCP tools changed".to_owned()),
        Some("memory") => ("memory", "checkout memory loaded".to_owned()),
        _ => ("continue", "continue after the output limit".to_owned()),
    }
}

fn text_of(p: &plasma_store::Part) -> Option<&str> {
    (p.kind == "text")
        .then(|| p.data.get("text").and_then(Value::as_str))
        .flatten()
}

fn user(m: &Message) -> Value {
    let marked = m.data.get("synthetic") == Some(&json!(true));
    let (added, own): (Vec<&plasma_store::Part>, Vec<&plasma_store::Part>) = m
        .parts
        .iter()
        .filter(|p| text_of(p).is_some())
        .partition(|p| p.data.get("synthetic") == Some(&json!(true)));
    if !marked && own.is_empty() && !added.is_empty() {
        let (kind, summary) = injection(&added);
        let text: Vec<&str> = added.iter().copied().filter_map(text_of).collect();
        return json!({
            "type": "synthetic",
            "id": message_id(m),
            "time": { "created": m.created },
            "text": text.join("\n"),
            "description": summary,
            "metadata": { "source": "plasma", "kind": kind },
        });
    }
    let text: String = if marked {
        m.parts.iter().filter_map(text_of).collect()
    } else {
        own.iter().copied().filter_map(text_of).collect()
    };
    if marked {
        return json!({
            "type": "synthetic",
            "id": message_id(m),
            "time": { "created": m.created },
            "text": text,
            "description": m.data.get("description"),
            "metadata": m.data.get("metadata"),
        });
    }
    json!({
        "type": "user",
        "id": message_id(m),
        "time": { "created": m.created },
        "text": text,
    })
}

fn compaction(m: &Message, step: Option<&Event>) -> Value {
    let d = step.map(|e| &e.data);
    json!({
        "type": "compaction",
        "id": m.id,
        "time": { "created": m.created, "completed": step.map(|e| e.created) },
        "status": "completed",
        "reason": m.data.get("reason"),
        "summary": m.parts.iter().find_map(|p| p.data.get("text")),
        "model": d.and_then(|d| d.get("model")?.as_str()).map(model_ref),
        "cost": d.and_then(|d| d.get("cost")?.as_f64()),
        "tokens": d.and_then(Tokens::reported).map(Tokens::json),
    })
}

pub(crate) fn hydrate_reasoning_ordinals(
    reader: &plasma_store::Reader,
    messages: &mut [Message],
    at: i64,
) -> plasma_store::Result<()> {
    let needs_rank = |part: &Part| {
        part.kind == "reasoning"
            && (visible_reasoning(&part.data).is_none()
                || part.data.get("ordinal").and_then(Value::as_u64).is_none())
    };
    for message in messages {
        if matches!(message.role.as_str(), "user" | "compaction")
            || !message.parts.iter().any(needs_rank)
        {
            continue;
        }
        let ranks = reader.reasoning_ordinals(&message.session_id, &message.id, at)?;
        for part in message.parts.iter_mut().filter(|part| needs_rank(part)) {
            let Some(rank) = ranks.get(&part.id) else {
                continue;
            };
            if visible_reasoning(&part.data).is_none() {
                part.data["hidden"] = json!(true);
            }
            if part.data.get("ordinal").and_then(Value::as_u64).is_none() {
                part.data["ordinal"] = json!(rank);
            }
        }
    }
    Ok(())
}

fn assistant(m: &Message, step: Option<&Event>) -> Value {
    let model = m.data.get("model").and_then(Value::as_str).unwrap_or("");
    let mut reasoning_index = 0u64;
    let content: Vec<_> = m
        .parts
        .iter()
        .filter_map(|p| {
            let mut rendered = part(p, m.created)?;
            if p.kind == "reasoning" {
                if rendered.get("hidden").is_some() {
                    rendered["ordinal"] = p.data["ordinal"].clone();
                    return Some(rendered);
                }
                if let Some(ordinal) = p.data.get("ordinal").and_then(Value::as_u64)
                    && ordinal != reasoning_index
                {
                    rendered["ordinal"] = json!(ordinal);
                }
                reasoning_index += 1;
            }
            Some(rendered)
        })
        .collect();
    let mut v = json!({
        "type": "assistant",
        "id": m.id,
        "time": { "created": m.created, "completed": step.map(|e| e.created) },
        "model": model_ref(model),
        "content": content,
    });
    let Some(e) = step else {
        return v;
    };
    if let Some(tokens) = Tokens::reported(&e.data) {
        v["tokens"] = tokens.json();
    }
    if e.kind == kind::STEP_FAILED {
        v["finish"] = json!("error");
        let kind = if e.data.get("aborted") == Some(&json!(true)) {
            "aborted"
        } else {
            "provider"
        };
        v["error"] = error(kind, e.data.get("error"));
        return v;
    }
    v["finish"] = json!(finish(e.data.get("finish").and_then(Value::as_str)));
    v["cost"] = json!(e.data.get("cost").and_then(Value::as_f64).unwrap_or(0.0));
    v
}

// Keep this visibility predicate in sync with Reader::reasoning_ordinal.
pub(crate) fn visible_reasoning(data: &Value) -> Option<&str> {
    if data.get("redacted").is_some() {
        return None;
    }
    data.get("text")?.as_str().filter(|text| !text.is_empty())
}

fn part(p: &Part, created: i64) -> Option<Value> {
    let d = &p.data;
    match p.kind.as_str() {
        "text" => Some(json!({ "type": "text", "text": d.get("text")? })),
        "reasoning" => match visible_reasoning(d) {
            Some(text) => Some(json!({ "type": "reasoning", "text": text })),
            None if d.get("hidden") == Some(&json!(true)) => {
                Some(json!({ "type": "reasoning", "text": "", "hidden": true }))
            }
            None => None,
        },
        "tool" => Some(json!({
            "type": "tool",
            "id": d.get("call_id")?,
            "name": d.get("name")?,
            "executed": true,
            "state": tool_state(d),
            "time": { "created": created },
        })),
        _ => None,
    }
}

pub fn tool_state(d: &Value) -> Value {
    let input = d.get("input").cloned().unwrap_or_else(|| json!({}));
    let output = d.get("output").and_then(Value::as_str).unwrap_or("");
    match d.get("status").and_then(Value::as_str) {
        Some("completed") => json!({
            "status": "completed",
            "input": input,
            "content": [{ "type": "text", "text": output }],
            "metadata": tool_metadata(d),
        }),
        Some("error") => json!({
            "status": "error",
            "input": input,
            "error": { "type": "tool", "message": output },
            "metadata": tool_metadata(d),
        }),
        _ => json!({ "status": "running", "input": input, "metadata": tool_metadata(d) }),
    }
}

pub fn tool_metadata(d: &Value) -> Value {
    let mut metadata = d
        .get("metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in ["exit", "patch"] {
        if let Some(value) = d.get(key) {
            metadata.insert(key.into(), value.clone());
        }
    }
    Value::Object(metadata)
}

pub fn finish(f: Option<&str>) -> &'static str {
    match f {
        Some("stop") => "stop",
        Some("length") => "length",
        Some("tool_use") => "tool-calls",
        _ => "unknown",
    }
}

pub fn error(kind: &str, msg: Option<&Value>) -> Value {
    json!({
        "type": kind,
        "message": msg.and_then(Value::as_str).unwrap_or("unknown error"),
    })
}

pub const USAGE_KINDS: [&str; 3] = [kind::STEP_FINISHED, kind::STEP_FAILED, kind::TURN_FINISHED];

pub const REQUEST_KINDS: [&str; 3] = [
    kind::REQUEST_OPENED,
    kind::REQUEST_RESOLVED,
    kind::TURN_FINISHED,
];

pub fn open_requests(evs: &[Event]) -> Vec<&Event> {
    let mut open: Vec<&Event> = Vec::new();
    for e in evs {
        match e.kind.as_str() {
            kind::REQUEST_OPENED => open.push(e),
            kind::REQUEST_RESOLVED => {
                let rid = e.data.get("request_id");
                open.retain(|o| o.data.get("request_id") != rid);
            }
            kind::TURN_FINISHED => open.retain(|o| {
                o.data.get("type").and_then(Value::as_str) == Some("question")
                    && o.data.get("blocking") == Some(&json!(false))
            }),
            _ => {}
        }
    }
    open
}

pub fn permission(sid: &str, d: &Value) -> Value {
    json!({
        "id": d.get("request_id"),
        "sessionID": sid,
        "action": d.get("tool"),
        "resources": [d.get("subject")],
        "metadata": { "outside": d.get("outside"), "callID": d.get("call_id") },
    })
}

/// A question tool call as a form: one field per question.
pub fn form(sid: &str, d: &Value, asked: i64) -> Value {
    let fields: Vec<Value> = d
        .get("questions")
        .and_then(Value::as_array)
        .map(|qs| {
            qs.iter()
                .enumerate()
                .map(|(i, q)| {
                    let options: Vec<Value> = q
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|o| {
                            o.iter()
                                .filter_map(Value::as_str)
                                .map(|s| json!({ "value": s, "label": s }))
                                .collect()
                        })
                        .unwrap_or_default();
                    let multiple = q.get("multiple").and_then(Value::as_bool) == Some(true);
                    json!({
                        "type": if multiple { "multiselect" } else { "string" },
                        "key": format!("q{i}"),
                        "title": q.get("question"),
                        "required": true,
                        "options": options,
                        "custom": !multiple,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "id": d.get("request_id"),
        "sessionID": sid,
        "title": "Question",
        "metadata": {
            "kind": "question",
            "blocking": d.get("blocking").and_then(Value::as_bool) != Some(false),
            "asked": asked,
        },
        "fields": fields,
    })
}

pub fn question(a: &crate::Asked) -> Value {
    let q = &a.question;
    let mut f = form(
        &q.session_id,
        &json!({ "request_id": q.id, "questions": q.questions, "blocking": q.blocking }),
        q.asked,
    );
    f["metadata"]["status"] = json!(q.status.as_str());
    f["metadata"]["sessionTitle"] = json!(a.title);
    f["metadata"]["agent"] = json!(a.agent);
    f["metadata"]["subagent"] = json!(a.parent_id.is_some());
    f
}

/// A task as `TaskInfo`; `usage` is the child session's spend when known.
pub fn task(t: &Task, usage: Option<&Totals>) -> Value {
    json!({
        "id": t.id,
        "title": t.title,
        "description": t.prompt,
        "parentID": t.parent_id,
        "sessionID": (!t.session_id.is_empty()).then_some(&t.session_id),
        "status": t.status,
        "dependencies": [],
        "agent": t.agent,
        "slug": t.slug,
        "model": t.model,
        "background": t.background,
        "kind": t.kind,
        "callID": t.call_id,
        "attempt": t.attempt,
        "result": t.result,
        "error": t.error,
        "log": t.log,
        "usage": usage.map(|u| json!({
            "cost": u.cost,
            "tokens": u.tokens.json(),
            "lastStepTokens": u.last_step.and_then(|(_, tokens)| tokens).map(Tokens::json),
            "lastStepSeq": u.last_step.map(|(seq, _)| seq),
        })),
        "time": {
            "created": t.created,
            "updated": t.updated,
            "started": t.started,
            "completed": t.completed,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_form_is_marked_so_the_client_adds_no_answer_notice() {
        let f = form(
            "ses_1",
            &json!({ "request_id": "r", "questions": [{ "question": "Which?" }] }),
            1,
        );
        assert_eq!(f["metadata"]["kind"], "question");
    }

    #[test]
    fn the_latest_step_distinguishes_missing_usage_from_zero() {
        let event = |seq, kind: &str, mut data: Value| {
            data["message_id"] = json!(format!("msg_{seq}"));
            Event {
                id: format!("evt_{seq}"),
                aggregate_id: "child".into(),
                aggregate_seq: seq,
                stream_seq: seq,
                version: 1,
                kind: kind.into(),
                created: 1,
                data,
            }
        };
        let first = event(
            2,
            kind::STEP_FINISHED,
            json!({"usage":{"input":2,"cache_read":10,"cache_write":3,"output":7,"reasoning":4}}),
        );
        let newer = event(
            4,
            kind::STEP_FINISHED,
            json!({"usage":{"input":4,"output":1}}),
        );
        let warming = event(
            5,
            kind::STEP_FINISHED,
            json!({"warming":true,"usage":{"input":1000,"output":8}}),
        );
        let missing = event(6, kind::STEP_FINISHED, json!({"usage":null}));
        let zero = event(
            7,
            kind::STEP_FAILED,
            json!({"aborted":true,"usage":{"input":0,"output":0}}),
        );
        let steps = [newer, first, warming, missing, zero];
        let usage = totals(&steps[..3]);
        assert_eq!(usage.tokens.input, 1006.0);
        assert_eq!(usage.tokens.output, 16.0);
        assert_eq!(
            usage.last_step.map(|(seq, t)| (seq, t.map(|t| t.output))),
            Some((4, Some(1.0)))
        );
        assert!(matches!(totals(&steps[..4]).last_step, Some((6, None))));
        assert_eq!(
            totals(&steps)
                .last_step
                .and_then(|(_, t)| t)
                .map(|t| t.output),
            Some(0.0)
        );
    }

    fn msg(parts: &[(&str, &str, bool)]) -> Message {
        Message {
            id: "m".into(),
            session_id: "s".into(),
            role: "user".into(),
            data: json!({ "id": "m", "role": "user" }),
            created: 1,
            parts: parts
                .iter()
                .map(|(id, text, syn)| plasma_store::Part {
                    id: (*id).into(),
                    kind: "text".into(),
                    data: if *syn {
                        json!({ "text": text, "synthetic": true })
                    } else {
                        json!({ "text": text })
                    },
                })
                .collect(),
        }
    }

    #[test]
    fn kernel_text_reads_as_a_plasma_injection_and_a_prompt_keeps_only_its_own_text() {
        let v = user(&msg(&[
            ("reminder:0", "a.rs changed", true),
            ("reminder:1", "b.rs changed", true),
        ]));
        assert_eq!(v["type"], "synthetic");
        assert_eq!(v["text"], "a.rs changed\nb.rs changed");
        assert_eq!(v["description"], "2 files changed on disk");
        assert_eq!(
            v["metadata"],
            json!({ "source": "plasma", "kind": "reminder" })
        );

        assert_eq!(
            user(&msg(&[("mcp:0", "x", true)]))["metadata"]["kind"],
            "mcp"
        );
        assert_eq!(
            user(&msg(&[("text", "go on", true)]))["metadata"]["kind"],
            "continue"
        );

        let v = user(&msg(&[
            ("text", "hello", false),
            ("context:0", "use tabs", true),
        ]));
        assert_eq!(v["type"], "user");
        assert_eq!(v["text"], "hello");
    }

    fn fail(id: &str, data: Value) -> Event {
        Event {
            stream_seq: 1,
            id: id.into(),
            aggregate_id: "s".into(),
            aggregate_seq: 1,
            kind: kind::STEP_FAILED.into(),
            version: 1,
            data,
            created: 7,
        }
    }

    #[test]
    fn a_turn_failure_without_a_message_is_a_durable_error_row() {
        let rows = messages(
            &[],
            &[fail(
                "e1",
                json!({"turn_id":"t","step":1,"message_id":null,"error":"provider login failed","retryable":true}),
            )],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["type"], "synthetic");
        assert_eq!(rows[0]["id"], "msg_err_e1");
        assert_eq!(rows[0]["text"], "provider login failed");
        assert_eq!(rows[0]["description"], "turn failed");
        assert_eq!(rows[0]["metadata"]["source"], "turn-failed");

        let with_message = fail(
            "e2",
            json!({"turn_id":"t","step":1,"message_id":"m","error":"x"}),
        );
        assert!(messages(&[], &[with_message]).is_empty());
    }

    #[test]
    fn memory_injection_and_non_text_parts_in_user_messages() {
        let mem = user(&msg(&[("memory:0", "notes", true)]));
        assert_eq!(mem["type"], "synthetic");
        assert_eq!(mem["description"], "checkout memory loaded");
        assert_eq!(
            mem["metadata"],
            json!({ "source": "plasma", "kind": "memory" })
        );

        let attached = Message {
            id: "m_att".into(),
            session_id: "s".into(),
            role: "user".into(),
            data: json!({ "id": "m_att", "role": "user" }),
            created: 1,
            parts: vec![
                plasma_store::Part {
                    id: "text".into(),
                    kind: "text".into(),
                    data: json!({ "text": "fix bug" }),
                },
                plasma_store::Part {
                    id: "file:0".into(),
                    kind: "file".into(),
                    data: json!({ "path": "a.rs", "text": "RAW FILE BODY" }),
                },
            ],
        };
        let rendered = user(&attached);
        assert_eq!(rendered["type"], "user");
        assert_eq!(rendered["text"], "fix bug");
    }

    #[test]
    fn turn_failure_tie_breaks_with_messages_by_stream_seq() {
        let mk_msg = |id: &str| Message {
            id: id.into(),
            session_id: "s".into(),
            role: "user".into(),
            data: json!({ "id": id, "role": "user" }),
            created: 100,
            parts: vec![plasma_store::Part {
                id: "text".into(),
                kind: "text".into(),
                data: json!({ "text": id }),
            }],
        };
        let mk_ev = |seq: i64, id: &str, kind: &str, data: Value| Event {
            stream_seq: seq,
            id: id.into(),
            aggregate_id: "s".into(),
            aggregate_seq: seq,
            kind: kind.into(),
            version: 1,
            data,
            created: 100,
        };
        let rows = messages(
            &[mk_msg("m1"), mk_msg("m2")],
            &[
                mk_ev(
                    1,
                    "e1",
                    kind::MESSAGE_CREATED,
                    json!({ "id": "m1", "role": "user" }),
                ),
                mk_ev(
                    2,
                    "f1",
                    kind::STEP_FAILED,
                    json!({ "turn_id": "t1", "step": 1, "message_id": null, "error": "boom" }),
                ),
                mk_ev(
                    3,
                    "e3",
                    kind::MESSAGE_CREATED,
                    json!({ "id": "m2", "role": "user" }),
                ),
            ],
        );
        let ids: Vec<&str> = rows.iter().filter_map(|v| v["id"].as_str()).collect();
        assert_eq!(ids, ["m2", "msg_err_f1", "m1"]);
    }
}
