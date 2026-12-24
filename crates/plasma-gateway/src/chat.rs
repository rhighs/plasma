use plasma_provider::{Delta, Finish, Part, Role, Tool, Usage};
use serde_json::{Value, json};

use crate::common::{
    Block, Inbound, Reply, content_of, has_tool_history, join_system, model_of, new_id,
    normalized_args, now, nullable_text_of, openai_error, opt_str, parse_args, push, push_result,
    req_str, schema_or_empty, settle, sse, stops, str_of, stream_of, system_parts, tokens,
    total_input,
};

pub(crate) const ROUTE: &str = "/v1/chat/completions";

pub(crate) fn decode(b: &Value) -> Result<Inbound, String> {
    if !b.is_object() {
        return Err("request body must be a JSON object".into());
    }
    if b.get("functions").is_some_and(|v| !v.is_null())
        || b.get("function_call").is_some_and(|v| !v.is_null())
    {
        return Err("legacy `functions`/`function_call` are not supported; use `tools`".into());
    }
    if let Some(n) = b.get("n").filter(|v| !v.is_null())
        && n.as_u64() != Some(1)
    {
        return Err("only `n = 1` is supported".into());
    }
    if let Some(rf) = b.get("response_format").filter(|v| !v.is_null())
        && rf.get("type").and_then(Value::as_str) != Some("text")
    {
        return Err("`response_format` is not supported".into());
    }
    let mut system = Vec::new();
    let mut messages = Vec::new();
    let list = b
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("`messages` must be an array")?;
    if list.is_empty() {
        return Err("`messages` must not be empty".into());
    }
    for m in list {
        let content = m.get("content").unwrap_or(&Value::Null);
        match str_of(m, "role") {
            "system" | "developer" => system_parts(content, &mut system)?,
            "user" => {
                for part in content_of(content)? {
                    push(&mut messages, Role::User, part);
                }
            }
            "assistant" => {
                let mut text = nullable_text_of(content)?;
                if text.is_empty()
                    && let Some(refusal) = m.get("refusal").and_then(Value::as_str)
                {
                    text = refusal.to_owned();
                }
                if !text.is_empty() {
                    push(&mut messages, Role::Assistant, Part::Text(text));
                }
                if let Some(tc) = m.get("tool_calls").filter(|v| !v.is_null()) {
                    let calls = tc
                        .as_array()
                        .ok_or("assistant `tool_calls` must be an array")?;
                    for c in calls {
                        let id = req_str(c, "id", "tool call")?.to_owned();
                        let f = c
                            .get("function")
                            .filter(|v| v.is_object())
                            .ok_or("tool call requires a `function` object")?;
                        let name = req_str(f, "name", "tool call function")?.to_owned();
                        push(
                            &mut messages,
                            Role::Assistant,
                            Part::ToolCall {
                                id,
                                name,
                                input: parse_args(str_of(f, "arguments")),
                                extra: None,
                            },
                        );
                    }
                }
            }
            "tool" => {
                let id = req_str(m, "tool_call_id", "tool message")?.to_owned();
                push_result(&mut messages, id, Some(content), false)?;
            }
            other => return Err(format!("unsupported message role `{other}`")),
        }
    }
    let mut tools = Vec::new();
    if let Some(raw_tools) = b.get("tools").filter(|v| !v.is_null()) {
        let list = raw_tools.as_array().ok_or("`tools` must be an array")?;
        for t in list {
            let kind = str_of(t, "type");
            if kind != "function" {
                return Err(format!("unsupported tool type `{kind}`"));
            }
            let f = t
                .get("function")
                .filter(|v| v.is_object())
                .ok_or("function tool requires a `function` object")?;
            tools.push(Tool {
                name: req_str(f, "name", "function tool")?.to_owned(),
                description: str_of(f, "description").to_owned(),
                schema: schema_or_empty(f.get("parameters"))?,
            });
        }
    }
    if let Some(choice) = b.get("tool_choice").filter(|v| !v.is_null()) {
        match choice.as_str() {
            Some("auto") => {}
            Some("none") => {
                if has_tool_history(&messages) {
                    return Err("`tool_choice: \"none\"` is not supported with tool history".into());
                }
                tools.clear();
            }
            _ => return Err("forced `tool_choice` is not supported".into()),
        }
    }
    let max_tokens = match b.get("max_completion_tokens").filter(|v| !v.is_null()) {
        Some(v) => tokens(Some(v), "max_completion_tokens")?,
        None => tokens(b.get("max_tokens"), "max_tokens")?,
    };
    let include_usage = match b.pointer("/stream_options/include_usage") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err("`stream_options.include_usage` must be a boolean".into()),
    };
    Ok(Inbound {
        model: model_of(b)?,
        system: join_system(system),
        messages,
        tools,
        max_tokens,
        stop: stops(b.get("stop"), "stop")?,
        effort: opt_str(b.get("reasoning_effort"), "reasoning_effort")?.map(str::to_owned),
        stream: stream_of(b)?,
        include_usage,
    })
}

pub(crate) fn reply(model: &str, r: &Reply) -> Value {
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls = Vec::new();
    for b in &r.blocks {
        match b {
            Block::Text(t) => text.push_str(t),
            Block::Thinking { text: t, .. } => reasoning.push_str(t),
            Block::Redacted(_) => {}
            Block::Call(c) => calls.push(json!({
                "id": c.id,
                "type": "function",
                "function": { "name": c.name, "arguments": normalized_args(&c.args) },
            })),
        }
    }
    let mut message = json!({
        "role": "assistant",
        "content": if text.is_empty() && !calls.is_empty() { Value::Null } else { json!(text) },
    });
    if !reasoning.is_empty() {
        message["reasoning_content"] = json!(reasoning);
    }
    if !calls.is_empty() {
        message["tool_calls"] = Value::Array(calls);
    }
    json!({
        "id": new_id("chatcmpl"),
        "object": "chat.completion",
        "created": now(),
        "model": model,
        "choices": [{
            "index": 0,
            "message": message,
            "logprobs": null,
            "finish_reason": reason(&r.finish()),
        }],
        "usage": usage(&r.usage),
    })
}

fn reason(f: &Finish) -> &'static str {
    match f {
        Finish::Length => "length",
        Finish::ToolUse => "tool_calls",
        f if f.refused() => "content_filter",
        Finish::Stop | Finish::Other(_) => "stop",
    }
}

fn usage(u: &Usage) -> Value {
    let prompt = total_input(u);
    json!({
        "prompt_tokens": prompt,
        "completion_tokens": u.output,
        "total_tokens": prompt.saturating_add(u.output),
        "prompt_tokens_details": { "cached_tokens": u.cache_read },
        "completion_tokens_details": { "reasoning_tokens": u.reasoning },
    })
}

pub(crate) struct Enc {
    id: String,
    model: String,
    created: u64,
    include_usage: bool,
    started: bool,
    calls: Vec<(u32, bool)>,
    usage: Usage,
    finish: Finish,
}

impl Enc {
    pub fn new(model: &str, include_usage: bool) -> Self {
        Self {
            id: new_id("chatcmpl"),
            model: model.to_owned(),
            created: now(),
            include_usage,
            started: false,
            calls: Vec::new(),
            usage: Usage::default(),
            finish: Finish::Stop,
        }
    }

    fn chunk(&self, delta: &Value, finish: Option<&str>) -> String {
        sse(
            None,
            &json!({
                "id": self.id,
                "object": "chat.completion.chunk",
                "created": self.created,
                "model": self.model,
                "choices": [{ "index": 0, "delta": delta, "logprobs": null, "finish_reason": finish }],
            }),
        )
    }

    fn open(&mut self) -> String {
        if self.started {
            return String::new();
        }
        self.started = true;
        self.chunk(&json!({ "role": "assistant" }), None)
    }

    fn emit_empty_args(&mut self, n: usize) -> String {
        let mut out = self.open();
        out.push_str(&self.chunk(
            &json!({ "tool_calls": [{ "index": n, "function": { "arguments": "{}" } }] }),
            None,
        ));
        out
    }

    pub fn delta(&mut self, d: Delta) -> String {
        match d {
            Delta::Text(t) => {
                let mut out = self.open();
                out.push_str(&self.chunk(&json!({ "content": t }), None));
                out
            }
            Delta::Reasoning(t) => {
                let mut out = self.open();
                out.push_str(&self.chunk(&json!({ "reasoning_content": t }), None));
                out
            }
            Delta::ToolStart { idx, id, name } => {
                let mut out = self.open();
                self.calls.push((idx, false));
                let n = self.calls.len() - 1;
                out.push_str(&self.chunk(
                    &json!({ "tool_calls": [{ "index": n, "id": id, "type": "function", "function": { "name": name, "arguments": "" } }] }),
                    None,
                ));
                out
            }
            Delta::ToolArgs { idx, fragment } => {
                if let Some((n, (_, has_args))) = self
                    .calls
                    .iter_mut()
                    .enumerate()
                    .rev()
                    .find(|(_, (c, _))| *c == idx)
                {
                    if !fragment.is_empty() {
                        *has_args = true;
                    }
                    let mut out = self.open();
                    out.push_str(&self.chunk(
                        &json!({ "tool_calls": [{ "index": n, "function": { "arguments": fragment } }] }),
                        None,
                    ));
                    out
                } else {
                    String::new()
                }
            }
            Delta::ToolEnd { idx } => {
                if let Some((n, (_, has_args))) = self
                    .calls
                    .iter_mut()
                    .enumerate()
                    .rev()
                    .find(|(_, (c, _))| *c == idx)
                    && !*has_args
                {
                    *has_args = true;
                    return self.emit_empty_args(n);
                }
                String::new()
            }
            Delta::Usage(u) => {
                self.usage = u;
                String::new()
            }
            Delta::Finish(f) => {
                self.finish = f;
                String::new()
            }
            Delta::Signature(_)
            | Delta::Redacted(_)
            | Delta::ReasoningDetails(_)
            | Delta::Phase(_)
            | Delta::ToolExtra { .. } => String::new(),
        }
    }

    pub fn end(&mut self) -> String {
        let mut out = self.open();
        let missing: Vec<usize> = self
            .calls
            .iter_mut()
            .enumerate()
            .filter_map(|(n, (_, has_args))| {
                if *has_args {
                    None
                } else {
                    *has_args = true;
                    Some(n)
                }
            })
            .collect();
        for n in missing {
            out.push_str(&self.emit_empty_args(n));
        }
        let finish = settle(&self.finish, !self.calls.is_empty());
        out.push_str(&self.chunk(&json!({}), Some(reason(&finish))));
        if self.include_usage {
            out.push_str(&sse(
                None,
                &json!({
                    "id": self.id,
                    "object": "chat.completion.chunk",
                    "created": self.created,
                    "model": self.model,
                    "choices": [],
                    "usage": usage(&self.usage),
                }),
            ));
        }
        out.push_str("data: [DONE]\n\n");
        out
    }

    pub fn fail(&mut self, status: u16, msg: &str) -> String {
        let mut out = sse(None, &openai_error(status, msg));
        out.push_str("data: [DONE]\n\n");
        out
    }
}
