use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use plasma_provider::{Delta, Finish, Message, Part, Role, Tool, Usage};
use serde_json::{Value, json};

pub(crate) struct Inbound {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub max_tokens: Option<u32>,
    pub effort: Option<String>,
    pub stream: bool,
    pub include_usage: bool,
}

pub(crate) struct ModelEntry {
    pub id: String,
    pub owner: String,
}

pub(crate) struct Call {
    pub idx: u32,
    pub id: String,
    pub name: String,
    pub args: String,
}

pub(crate) struct Reply {
    pub text: String,
    pub reasoning: String,
    pub signature: Option<String>,
    pub redacted: Vec<String>,
    pub calls: Vec<Call>,
    pub usage: Usage,
    pub finish: Finish,
}

impl Reply {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            reasoning: String::new(),
            signature: None,
            redacted: Vec::new(),
            calls: Vec::new(),
            usage: Usage::default(),
            finish: Finish::Stop,
        }
    }

    pub fn push(&mut self, d: Delta) {
        match d {
            Delta::Text(t) => self.text.push_str(&t),
            Delta::Reasoning(t) => self.reasoning.push_str(&t),
            Delta::Signature(s) if !s.is_empty() => {
                self.signature.get_or_insert_with(String::new).push_str(&s);
            }
            Delta::Redacted(data) if !data.is_empty() => self.redacted.push(data),
            Delta::ToolStart { idx, id, name } => self.calls.push(Call {
                idx,
                id,
                name,
                args: String::new(),
            }),
            Delta::ToolArgs { idx, fragment } => {
                if let Some(c) = self.calls.iter_mut().rev().find(|c| c.idx == idx) {
                    c.args.push_str(&fragment);
                }
            }
            Delta::Usage(u) => self.usage = u,
            Delta::Finish(f) => self.finish = f,
            Delta::Signature(_)
            | Delta::Redacted(_)
            | Delta::ReasoningDetails(_)
            | Delta::Phase(_)
            | Delta::ToolExtra { .. }
            | Delta::ToolEnd { .. } => {}
        }
    }

    pub fn finish(&self) -> Finish {
        settle(&self.finish, !self.calls.is_empty())
    }
}

pub(crate) const KEEPALIVE_COMMENT: &str = ": keepalive\n\n";

pub(crate) enum Encoder {
    Chat(crate::chat::Enc),
    Anthropic(crate::anthropic::Enc),
    Responses(crate::responses::Enc),
}

impl Encoder {
    pub fn delta(&mut self, d: Delta) -> String {
        match self {
            Self::Chat(e) => e.delta(d),
            Self::Anthropic(e) => e.delta(d),
            Self::Responses(e) => e.delta(d),
        }
    }

    pub fn end(&mut self) -> String {
        match self {
            Self::Chat(e) => e.end(),
            Self::Anthropic(e) => e.end(),
            Self::Responses(e) => e.end(),
        }
    }

    pub fn keepalive(&mut self) -> String {
        match self {
            Self::Chat(_) => KEEPALIVE_COMMENT.to_owned(),
            Self::Anthropic(e) => e.keepalive(),
            Self::Responses(e) => e.keepalive(),
        }
    }

    pub fn fail(&mut self, status: u16, msg: &str) -> String {
        match self {
            Self::Chat(e) => e.fail(status, msg),
            Self::Anthropic(e) => e.fail(status, msg),
            Self::Responses(e) => e.fail(status, msg),
        }
    }
}

pub(crate) fn settle(finish: &Finish, has_calls: bool) -> Finish {
    match finish {
        Finish::Stop if has_calls => Finish::ToolUse,
        other => other.clone(),
    }
}

pub(crate) fn push(msgs: &mut Vec<Message>, role: Role, part: Part) {
    match msgs.last_mut() {
        Some(m) if m.role == role => m.parts.push(part),
        _ => msgs.push(Message {
            role,
            parts: vec![part],
        }),
    }
}

pub(crate) fn has_tool_history(msgs: &[Message]) -> bool {
    msgs.iter().any(|m| {
        m.parts
            .iter()
            .any(|p| matches!(p, Part::ToolCall { .. } | Part::ToolResult { .. }))
    })
}

pub(crate) fn text_of(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Array(parts) => {
            let mut out = Vec::new();
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("text" | "input_text" | "output_text") => {
                        out.push(p.get("text").and_then(Value::as_str).unwrap_or(""));
                    }
                    Some("refusal") => {
                        out.push(p.get("refusal").and_then(Value::as_str).unwrap_or(""));
                    }
                    other => {
                        return Err(format!(
                            "unsupported content type `{}`",
                            other.unwrap_or("unknown")
                        ));
                    }
                }
            }
            Ok(out.join(""))
        }
        _ => Err("content must be a string or an array of parts".into()),
    }
}

pub(crate) fn nullable_text_of(v: &Value) -> Result<String, String> {
    if v.is_null() {
        Ok(String::new())
    } else {
        text_of(v)
    }
}

pub(crate) fn system_parts(v: &Value, out: &mut Vec<String>) -> Result<(), String> {
    match v {
        Value::Null => Ok(()),
        Value::String(s) => {
            out.push(s.clone());
            Ok(())
        }
        Value::Array(parts) => {
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("text" | "input_text" | "output_text") => {
                        out.push(
                            p.get("text")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                        );
                    }
                    other => {
                        return Err(format!(
                            "unsupported content type `{}`",
                            other.unwrap_or("unknown")
                        ));
                    }
                }
            }
            Ok(())
        }
        _ => Err("system content must be a string or an array of parts".into()),
    }
}

pub(crate) fn parse_args(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| json!({}))
}

pub(crate) fn parse_args_object(s: &str) -> Value {
    match serde_json::from_str::<Value>(s) {
        Ok(v @ Value::Object(_)) => v,
        _ => json!({}),
    }
}

pub(crate) fn normalized_args(s: &str) -> &str {
    if s.is_empty() { "{}" } else { s }
}

pub(crate) fn model_of(v: &Value) -> Result<String, String> {
    match v.get("model") {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err("`model` must be a string".into()),
    }
}

pub(crate) fn stream_of(v: &Value) -> Result<bool, String> {
    match v.get("stream") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err("`stream` must be a boolean".into()),
    }
}

pub(crate) fn opt_str<'a>(v: Option<&'a Value>, field: &str) -> Result<Option<&'a str>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("`{field}` must be a string")),
    }
}

pub(crate) fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn req_str<'a>(v: &'a Value, key: &str, ctx: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{ctx} requires a non-empty `{key}`"))
}

pub(crate) fn tokens(v: Option<&Value>, field: &str) -> Result<Option<u32>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(val) => val
            .as_u64()
            .filter(|&n| n >= 1)
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("`{field}` must be a positive integer")),
    }
}

pub(crate) fn schema_or_empty(v: Option<&Value>) -> Result<Value, String> {
    match v {
        None | Some(Value::Null) => Ok(json!({ "type": "object", "properties": {} })),
        Some(val @ Value::Object(_)) => Ok(val.clone()),
        Some(_) => Err("tool schema must be a JSON object".into()),
    }
}

pub(crate) fn join_system(parts: Vec<String>) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

pub(crate) fn total_input(u: &Usage) -> u64 {
    u.input
        .saturating_add(u.cache_read)
        .saturating_add(u.cache_write)
}

pub(crate) fn openai_models(list: &[ModelEntry]) -> Value {
    json!({
        "object": "list",
        "data": list
            .iter()
            .map(|m| json!({ "id": m.id, "object": "model", "created": 0, "owned_by": m.owner }))
            .collect::<Vec<_>>(),
    })
}

pub(crate) fn openai_error(status: u16, msg: &str) -> Value {
    json!({ "error": { "message": msg, "type": error_type(status), "param": null, "code": null } })
}

pub(crate) fn sse(event: Option<&str>, data: &Value) -> String {
    match event {
        Some(e) => format!("event: {e}\ndata: {data}\n\n"),
        None => format!("data: {data}\n\n"),
    }
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn new_id(prefix: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{nanos:x}{n:x}")
}

pub(crate) fn error_type(status: u16) -> &'static str {
    match status {
        400 | 404 | 405 | 408 | 413 | 415 => "invalid_request_error",
        401 | 403 => "authentication_error",
        429 => "rate_limit_error",
        _ => "api_error",
    }
}
