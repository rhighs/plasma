use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use plasma_provider::{Delta, Finish, Message, Part, Role, Tool, Usage};
use serde_json::{Value, json};

use crate::stop::Item;

pub(crate) struct Inbound {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub max_tokens: Option<u32>,
    pub stop: Vec<String>,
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

pub(crate) enum Block {
    Text(String),
    Thinking {
        text: String,
        signature: Option<String>,
    },
    Redacted(String),
    Call(Call),
}

pub(crate) struct Reply {
    pub blocks: Vec<Block>,
    pub usage: Usage,
    pub finish: Finish,
    pub stopped: Option<String>,
}

impl Reply {
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            usage: Usage::default(),
            finish: Finish::Stop,
            stopped: None,
        }
    }

    pub fn push(&mut self, item: Item) {
        let d = match item {
            Item::Delta(d) => d,
            Item::Stopped(seq) => {
                self.stopped = Some(seq);
                return;
            }
        };
        match d {
            Delta::Text(t) => match self.blocks.last_mut() {
                Some(Block::Text(text)) => text.push_str(&t),
                _ => self.blocks.push(Block::Text(t)),
            },
            Delta::Reasoning(t) => match self.blocks.last_mut() {
                Some(Block::Thinking {
                    text,
                    signature: None,
                }) => text.push_str(&t),
                _ => self.blocks.push(Block::Thinking {
                    text: t,
                    signature: None,
                }),
            },
            Delta::Signature(s) => match self.blocks.last_mut() {
                Some(Block::Thinking {
                    signature: signature @ None,
                    ..
                }) => *signature = Some(s),
                _ => self.blocks.push(Block::Thinking {
                    text: String::new(),
                    signature: Some(s),
                }),
            },
            Delta::Redacted(data) => self.blocks.push(Block::Redacted(data)),
            Delta::ToolStart { idx, id, name } => self.blocks.push(Block::Call(Call {
                idx,
                id,
                name,
                args: String::new(),
            })),
            Delta::ToolArgs { idx, fragment } => {
                let call = self.blocks.iter_mut().rev().find_map(|b| match b {
                    Block::Call(c) if c.idx == idx => Some(c),
                    _ => None,
                });
                if let Some(c) = call {
                    c.args.push_str(&fragment);
                }
            }
            Delta::Usage(u) => self.usage = u,
            Delta::Finish(f) => self.finish = f,
            Delta::ReasoningDetails(_)
            | Delta::Phase(_)
            | Delta::ToolExtra { .. }
            | Delta::ToolEnd { .. } => {}
        }
    }

    pub fn finish(&self) -> Finish {
        let has_calls = self.blocks.iter().any(|b| matches!(b, Block::Call(_)));
        settle(&self.finish, has_calls)
    }
}

pub(crate) const KEEPALIVE_COMMENT: &str = ": keepalive\n\n";

pub(crate) enum Encoder {
    Chat(crate::chat::Enc),
    Anthropic(crate::anthropic::Enc),
    Responses(crate::responses::Enc),
}

impl Encoder {
    pub fn delta(&mut self, item: Item) -> String {
        match (self, item) {
            (Self::Chat(e), Item::Delta(d)) => e.delta(d),
            (Self::Anthropic(e), Item::Delta(d)) => e.delta(d),
            (Self::Responses(e), Item::Delta(d)) => e.delta(d),
            (Self::Anthropic(e), Item::Stopped(seq)) => e.stopped(seq),
            (Self::Chat(_) | Self::Responses(_), Item::Stopped(_)) => String::new(),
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

fn part_text(p: &Value) -> Result<&str, String> {
    match p.get("type").and_then(Value::as_str) {
        Some("text" | "input_text" | "output_text") => Ok(str_of(p, "text")),
        Some("refusal") => Ok(str_of(p, "refusal")),
        other => Err(format!(
            "unsupported content type `{}`",
            other.unwrap_or("unknown")
        )),
    }
}

pub(crate) fn text_of(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Array(parts) => parts.iter().map(part_text).collect(),
        _ => Err("content must be a string or an array of parts".into()),
    }
}

pub(crate) fn image_of(p: &Value) -> Result<Part, String> {
    let inline = match p.get("source") {
        Some(src) => (str_of(src, "type") == "base64")
            .then(|| (str_of(src, "media_type"), str_of(src, "data"))),
        None => p
            .pointer("/image_url/url")
            .or_else(|| p.get("image_url"))
            .and_then(Value::as_str)
            .and_then(|url| url.strip_prefix("data:")?.split_once(";base64,")),
    };
    let (media_type, data) = inline.ok_or(
        "remote image URLs and file ids are not supported: send the image inline as base64 data",
    )?;
    if data.is_empty() || !media_type.starts_with("image/") {
        return Err("images need base64 data and an image/* media type".into());
    }
    Ok(Part::Image {
        media_type: media_type.to_owned(),
        data: data.to_owned(),
    })
}

pub(crate) fn content_of(v: &Value) -> Result<Vec<Part>, String> {
    let Value::Array(items) = v else {
        return Ok(vec![Part::Text(text_of(v)?)]);
    };
    let mut parts = Vec::new();
    for p in items {
        if matches!(str_of(p, "type"), "image_url" | "input_image" | "image") {
            parts.push(image_of(p)?);
            continue;
        }
        let text = part_text(p)?;
        match parts.last_mut() {
            Some(Part::Text(t)) => t.push_str(text),
            _ => parts.push(Part::Text(text.to_owned())),
        }
    }
    Ok(parts)
}

pub(crate) fn push_result(
    msgs: &mut Vec<Message>,
    id: String,
    content: Option<&Value>,
    is_error: bool,
) -> Result<(), String> {
    let parts = match content {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => content_of(v)?,
    };
    let mut output = String::new();
    let mut images = Vec::new();
    for p in parts {
        match p {
            Part::Text(t) => output.push_str(&t),
            p => images.push(p),
        }
    }
    push(
        msgs,
        Role::User,
        Part::ToolResult {
            id,
            output,
            is_error,
        },
    );
    for image in images {
        push(msgs, Role::User, image);
    }
    Ok(())
}

pub(crate) fn drop_reasoning(msgs: Vec<Message>) -> Vec<Message> {
    let mut out = Vec::new();
    for m in msgs {
        for p in m.parts {
            if !matches!(p, Part::Reasoning { .. } | Part::Redacted(_)) {
                push(&mut out, m.role, p);
            }
        }
    }
    out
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

pub(crate) fn stops(v: Option<&Value>, field: &str) -> Result<Vec<String>, String> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list.as_slice(),
        Some(one) => std::slice::from_ref(one),
    };
    list.iter()
        .map(|s| s.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
        .collect::<Option<_>>()
        .ok_or_else(|| format!("`{field}` must hold non-empty strings"))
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
