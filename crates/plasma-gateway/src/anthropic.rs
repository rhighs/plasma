use std::collections::VecDeque;

use plasma_provider::{Delta, Finish, Part, Role, Tool, Usage};
use serde_json::{Value, json};

use crate::common::{
    Block, Inbound, ModelEntry, Reply, error_type, has_tool_history, image_of, join_system,
    model_of, new_id, opt_str, parse_args_object, push, push_result, req_str, schema_or_empty,
    settle, sse, stops, str_of, stream_of, system_parts, tokens,
};

pub(crate) const ROUTE: &str = "/v1/messages";

pub(crate) fn decode(b: &Value) -> Result<Inbound, String> {
    if !b.is_object() {
        return Err("request body must be a JSON object".into());
    }
    let max_tokens =
        tokens(b.get("max_tokens"), "max_tokens")?.ok_or("`max_tokens` is required")?;
    if b.pointer("/output_config/format")
        .is_some_and(|v| !v.is_null())
    {
        return Err("structured output format is not supported".into());
    }
    let mut system = Vec::new();
    if let Some(v) = b.get("system") {
        system_parts(v, &mut system)?;
    }
    let mut messages = Vec::new();
    let list = b
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("`messages` must be an array")?;
    if list.is_empty() {
        return Err("`messages` must not be empty".into());
    }
    for m in list {
        let role = match str_of(m, "role") {
            "system" => {
                let mut texts = Vec::new();
                system_parts(m.get("content").unwrap_or(&Value::Null), &mut texts)?;
                for t in texts.into_iter().filter(|t| !t.is_empty()) {
                    push(&mut messages, Role::User, Part::Text(t));
                }
                continue;
            }
            "user" => Role::User,
            "assistant" => Role::Assistant,
            other => return Err(format!("unsupported message role `{other}`")),
        };
        match m.get("content").unwrap_or(&Value::Null) {
            Value::String(s) => push(&mut messages, role, Part::Text(s.clone())),
            Value::Array(blocks) => {
                for blk in blocks {
                    match str_of(blk, "type") {
                        "text" => push(
                            &mut messages,
                            role,
                            Part::Text(str_of(blk, "text").to_owned()),
                        ),
                        "tool_use" => {
                            if role != Role::Assistant {
                                return Err(
                                    "`tool_use` blocks are only allowed in assistant messages"
                                        .into(),
                                );
                            }
                            let input = match blk.get("input") {
                                None | Some(Value::Null) => json!({}),
                                Some(v @ Value::Object(_)) => v.clone(),
                                Some(_) => {
                                    return Err("`tool_use.input` must be a JSON object".into());
                                }
                            };
                            push(
                                &mut messages,
                                role,
                                Part::ToolCall {
                                    id: req_str(blk, "id", "tool_use block")?.to_owned(),
                                    name: req_str(blk, "name", "tool_use block")?.to_owned(),
                                    input,
                                    extra: None,
                                },
                            );
                        }
                        "tool_result" => {
                            if role != Role::User {
                                return Err(
                                    "`tool_result` blocks are only allowed in user messages".into(),
                                );
                            }
                            push_result(
                                &mut messages,
                                req_str(blk, "tool_use_id", "tool_result block")?.to_owned(),
                                blk.get("content"),
                                blk.get("is_error")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            )?;
                        }
                        "image" if role == Role::User => push(&mut messages, role, image_of(blk)?),
                        "thinking" => {
                            let signature = str_of(blk, "signature");
                            if role == Role::Assistant && !signature.is_empty() {
                                push(
                                    &mut messages,
                                    role,
                                    Part::Reasoning {
                                        text: str_of(blk, "thinking").to_owned(),
                                        signature: Some(signature.to_owned()),
                                    },
                                );
                            }
                        }
                        "redacted_thinking" => {
                            let data = str_of(blk, "data");
                            if role == Role::Assistant && !data.is_empty() {
                                push(&mut messages, role, Part::Redacted(data.to_owned()));
                            }
                        }
                        other => return Err(format!("unsupported content block `{other}`")),
                    }
                }
            }
            _ => return Err("content must be a string or an array of blocks".into()),
        }
    }
    let mut tools = Vec::new();
    if let Some(raw_tools) = b.get("tools").filter(|v| !v.is_null()) {
        let list = raw_tools.as_array().ok_or("`tools` must be an array")?;
        for t in list {
            if let Some(kind) = t.get("type").filter(|v| !v.is_null())
                && kind.as_str() != Some("custom")
            {
                return Err(format!(
                    "unsupported tool type `{}`",
                    kind.as_str().unwrap_or("unknown")
                ));
            }
            tools.push(Tool {
                name: req_str(t, "name", "tool")?.to_owned(),
                description: str_of(t, "description").to_owned(),
                schema: schema_or_empty(t.get("input_schema"))?,
            });
        }
    }
    if let Some(choice) = b.get("tool_choice").filter(|v| !v.is_null()) {
        match choice.get("type").and_then(Value::as_str) {
            Some("auto") => {}
            Some("none") => {
                if has_tool_history(&messages) {
                    return Err("`tool_choice: none` is not supported with tool history".into());
                }
                tools.clear();
            }
            _ => return Err("forced `tool_choice` is not supported".into()),
        }
    }
    let effort = decode_effort(b)?;
    Ok(Inbound {
        model: model_of(b)?,
        system: join_system(system),
        messages,
        tools,
        max_tokens: Some(max_tokens),
        stop: stops(b.get("stop_sequences"), "stop_sequences")?,
        effort,
        stream: stream_of(b)?,
        include_usage: true,
    })
}

fn decode_effort(b: &Value) -> Result<Option<String>, String> {
    if let Some(thinking) = b.get("thinking").filter(|v| !v.is_null()) {
        match thinking.get("type").and_then(Value::as_str) {
            Some("disabled") => return Ok(Some("none".to_owned())),
            Some("enabled" | "adaptive") => {}
            Some(other) => return Err(format!("unsupported `thinking.type` `{other}`")),
            None => return Err("`thinking.type` must be a string".into()),
        }
    }
    if let Some(effort) = opt_str(b.pointer("/output_config/effort"), "output_config.effort")? {
        return Ok(Some(effort.to_owned()));
    }
    if b.pointer("/thinking/type").and_then(Value::as_str) == Some("enabled")
        && let Some(budget) = b.pointer("/thinking/budget_tokens").and_then(Value::as_u64)
    {
        let label = match budget {
            0..=2_048 => "low",
            2_049..=8_192 => "medium",
            8_193..=24_576 => "high",
            _ => "max",
        };
        return Ok(Some(label.to_owned()));
    }
    Ok(None)
}

pub(crate) fn error(status: u16, msg: &str) -> Value {
    let kind = match status {
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        529 => "overloaded_error",
        s => error_type(s),
    };
    json!({ "type": "error", "error": { "type": kind, "message": msg } })
}

pub(crate) fn models(list: &[ModelEntry]) -> Value {
    let data: Vec<Value> = list
        .iter()
        .map(|m| json!({ "type": "model", "id": m.id, "display_name": m.id, "created_at": "1970-01-01T00:00:00Z" }))
        .collect();
    json!({
        "data": data,
        "has_more": false,
        "first_id": list.first().map(|m| m.id.as_str()),
        "last_id": list.last().map(|m| m.id.as_str()),
    })
}

pub(crate) fn reply(model: &str, r: &Reply) -> Value {
    let content: Vec<Value> = r
        .blocks
        .iter()
        .map(|b| match b {
            Block::Text(t) => json!({ "type": "text", "text": t }),
            Block::Thinking { text, signature } => json!({
                "type": "thinking",
                "thinking": text,
                "signature": signature.as_deref().unwrap_or(""),
            }),
            Block::Redacted(data) => json!({ "type": "redacted_thinking", "data": data }),
            Block::Call(c) => json!({
                "type": "tool_use",
                "id": c.id,
                "name": c.name,
                "input": parse_args_object(&c.args),
            }),
        })
        .collect();
    json!({
        "id": new_id("msg"),
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content,
        "stop_reason": stop_reason(&r.finish(), r.stopped.as_deref()),
        "stop_sequence": r.stopped,
        "usage": usage(&r.usage),
    })
}

fn reason(f: &Finish) -> &'static str {
    match f {
        Finish::Length => "max_tokens",
        Finish::ToolUse => "tool_use",
        f if f.refused() => "refusal",
        Finish::Stop | Finish::Other(_) => "end_turn",
    }
}

fn stop_reason(f: &Finish, stopped: Option<&str>) -> &'static str {
    stopped.map_or_else(|| reason(f), |_| "stop_sequence")
}

fn usage(u: &Usage) -> Value {
    json!({
        "input_tokens": u.input,
        "output_tokens": u.output,
        "cache_read_input_tokens": u.cache_read,
        "cache_creation_input_tokens": u.cache_write,
    })
}

#[derive(PartialEq, Eq)]
enum Open {
    None,
    Text,
    Thinking,
    Tool(u32),
}

struct PendingTool {
    idx: u32,
    id: String,
    name: String,
    args: String,
    ended: bool,
}

pub(crate) struct Enc {
    id: String,
    model: String,
    started: bool,
    index: u32,
    open: Open,
    pending: VecDeque<PendingTool>,
    held: VecDeque<Delta>,
    usage: Usage,
    finish: Finish,
    stopped: Option<String>,
    has_calls: bool,
}

impl Enc {
    pub fn new(model: &str) -> Self {
        Self {
            id: new_id("msg"),
            model: model.to_owned(),
            started: false,
            index: 0,
            open: Open::None,
            pending: VecDeque::new(),
            held: VecDeque::new(),
            usage: Usage::default(),
            finish: Finish::Stop,
            stopped: None,
            has_calls: false,
        }
    }

    fn begin(&mut self) -> String {
        if self.started {
            return String::new();
        }
        self.started = true;
        sse(
            Some("message_start"),
            &json!({
                "type": "message_start",
                "message": {
                    "id": self.id,
                    "type": "message",
                    "role": "assistant",
                    "model": self.model,
                    "content": [],
                    "stop_reason": null,
                    "stop_sequence": null,
                    "usage": usage(&self.usage),
                },
            }),
        )
    }

    fn close(&mut self) -> String {
        if self.open == Open::None {
            return String::new();
        }
        let s = sse(
            Some("content_block_stop"),
            &json!({ "type": "content_block_stop", "index": self.index }),
        );
        self.index += 1;
        self.open = Open::None;
        s
    }

    fn start_block(&mut self, kind: Open, block: &Value) -> String {
        let s = sse(
            Some("content_block_start"),
            &json!({ "type": "content_block_start", "index": self.index, "content_block": block }),
        );
        self.open = kind;
        s
    }

    fn block_delta(&self, delta: &Value) -> String {
        sse(
            Some("content_block_delta"),
            &json!({ "type": "content_block_delta", "index": self.index, "delta": delta }),
        )
    }

    fn promote_pending(&mut self) -> String {
        let mut out = String::new();
        while let Some(next) = self.pending.pop_front() {
            out.push_str(&self.start_block(
                Open::Tool(next.idx),
                &json!({ "type": "tool_use", "id": next.id, "name": next.name, "input": {} }),
            ));
            if !next.args.is_empty() {
                out.push_str(&self.block_delta(
                    &json!({ "type": "input_json_delta", "partial_json": next.args }),
                ));
            }
            if next.ended {
                out.push_str(&self.close());
            } else {
                break;
            }
        }
        out
    }

    fn flush_all(&mut self) -> String {
        let mut out = self.close();
        while let Some(next) = self.pending.pop_front() {
            out.push_str(&self.start_block(
                Open::Tool(next.idx),
                &json!({ "type": "tool_use", "id": next.id, "name": next.name, "input": {} }),
            ));
            if !next.args.is_empty() {
                out.push_str(&self.block_delta(
                    &json!({ "type": "input_json_delta", "partial_json": next.args }),
                ));
            }
            out.push_str(&self.close());
        }
        out
    }

    fn tool_streaming(&self) -> bool {
        matches!(self.open, Open::Tool(_)) || !self.pending.is_empty()
    }

    fn replay(&mut self) -> String {
        if self.tool_streaming() {
            return String::new();
        }
        let mut out = String::new();
        for d in std::mem::take(&mut self.held) {
            out.push_str(&self.delta(d));
        }
        out
    }

    fn switch(&mut self, kind: Open, block: &Value) -> String {
        let mut out = self.flush_all();
        out.push_str(&self.start_block(kind, block));
        out
    }

    pub fn delta(&mut self, d: Delta) -> String {
        match d {
            Delta::Usage(u) => {
                self.usage = u;
                return String::new();
            }
            Delta::Finish(f) => {
                self.finish = f;
                return String::new();
            }
            Delta::ReasoningDetails(_) | Delta::Phase(_) | Delta::ToolExtra { .. } => {
                return String::new();
            }
            Delta::Text(_) | Delta::Reasoning(_) | Delta::Signature(_) | Delta::Redacted(_)
                if self.tool_streaming() =>
            {
                self.held.push_back(d);
                return String::new();
            }
            _ => {}
        }
        let mut out = self.begin();
        match d {
            Delta::Text(t) => {
                if self.open != Open::Text {
                    out.push_str(&self.switch(Open::Text, &json!({ "type": "text", "text": "" })));
                }
                out.push_str(&self.block_delta(&json!({ "type": "text_delta", "text": t })));
            }
            Delta::Reasoning(t) => {
                if self.open != Open::Thinking {
                    out.push_str(&self.switch(
                        Open::Thinking,
                        &json!({ "type": "thinking", "thinking": "", "signature": "" }),
                    ));
                }
                out.push_str(
                    &self.block_delta(&json!({ "type": "thinking_delta", "thinking": t })),
                );
            }
            Delta::Signature(s) => {
                if self.open != Open::Thinking {
                    out.push_str(&self.switch(
                        Open::Thinking,
                        &json!({ "type": "thinking", "thinking": "", "signature": "" }),
                    ));
                }
                out.push_str(
                    &self.block_delta(&json!({ "type": "signature_delta", "signature": s })),
                );
                out.push_str(&self.close());
            }
            Delta::Redacted(data) => {
                if !data.is_empty() {
                    out.push_str(&self.flush_all());
                    out.push_str(&sse(
                        Some("content_block_start"),
                        &json!({
                            "type": "content_block_start",
                            "index": self.index,
                            "content_block": { "type": "redacted_thinking", "data": data },
                        }),
                    ));
                    out.push_str(&sse(
                        Some("content_block_stop"),
                        &json!({ "type": "content_block_stop", "index": self.index }),
                    ));
                    self.index += 1;
                }
            }
            Delta::ToolStart { idx, id, name } => {
                self.has_calls = true;
                if matches!(self.open, Open::Tool(_)) {
                    self.pending.push_back(PendingTool {
                        idx,
                        id,
                        name,
                        args: String::new(),
                        ended: false,
                    });
                } else {
                    out.push_str(&self.switch(
                        Open::Tool(idx),
                        &json!({ "type": "tool_use", "id": id, "name": name, "input": {} }),
                    ));
                }
            }
            Delta::ToolArgs { idx, fragment } => {
                if self.open == Open::Tool(idx) {
                    out.push_str(&self.block_delta(
                        &json!({ "type": "input_json_delta", "partial_json": fragment }),
                    ));
                } else if let Some(p) = self.pending.iter_mut().rev().find(|p| p.idx == idx) {
                    p.args.push_str(&fragment);
                }
            }
            Delta::ToolEnd { idx } => {
                if self.open == Open::Tool(idx) {
                    out.push_str(&self.close());
                    out.push_str(&self.promote_pending());
                    out.push_str(&self.replay());
                } else if let Some(p) = self.pending.iter_mut().rev().find(|p| p.idx == idx) {
                    p.ended = true;
                }
            }
            Delta::Usage(_)
            | Delta::Finish(_)
            | Delta::ReasoningDetails(_)
            | Delta::Phase(_)
            | Delta::ToolExtra { .. } => {}
        }
        out
    }

    pub fn stopped(&mut self, seq: String) -> String {
        self.stopped = Some(seq);
        String::new()
    }

    pub fn end(&mut self) -> String {
        let mut out = self.begin();
        out.push_str(&self.flush_all());
        out.push_str(&self.replay());
        out.push_str(&self.close());
        let finish = settle(&self.finish, self.has_calls);
        out.push_str(&sse(
            Some("message_delta"),
            &json!({
                "type": "message_delta",
                "delta": {
                    "stop_reason": stop_reason(&finish, self.stopped.as_deref()),
                    "stop_sequence": self.stopped,
                },
                "usage": usage(&self.usage),
            }),
        ));
        out.push_str(&sse(
            Some("message_stop"),
            &json!({ "type": "message_stop" }),
        ));
        out
    }

    pub fn keepalive(&mut self) -> String {
        let mut out = self.begin();
        out.push_str(&sse(Some("ping"), &json!({ "type": "ping" })));
        out
    }

    pub fn fail(&mut self, status: u16, msg: &str) -> String {
        sse(Some("error"), &error(status, msg))
    }
}
