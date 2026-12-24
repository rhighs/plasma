use plasma_provider::{Delta, Finish, Part, Role, Tool, Usage};
use serde_json::{Value, json};

use crate::common::{
    Block, Inbound, KEEPALIVE_COMMENT, Reply, content_of, has_tool_history, join_system, model_of,
    new_id, normalized_args, now, nullable_text_of, opt_str, parse_args, push, push_result,
    req_str, schema_or_empty, sse, str_of, stream_of, system_parts, tokens, total_input,
};

pub(crate) const ROUTE: &str = "/v1/responses";

pub(crate) fn decode(b: &Value) -> Result<Inbound, String> {
    if !b.is_object() {
        return Err("request body must be a JSON object".into());
    }
    if b.get("previous_response_id").is_some_and(|v| !v.is_null()) {
        return Err("previous_response_id is not supported: this gateway keeps no state".into());
    }
    if b.get("conversation").is_some_and(|v| !v.is_null()) {
        return Err("conversation is not supported: this gateway keeps no state".into());
    }
    if b.get("background")
        .is_some_and(|v| !v.is_null() && *v != false)
    {
        return Err("background is not supported: this gateway keeps no state".into());
    }
    if let Some(fmt) = b.pointer("/text/format").filter(|v| !v.is_null())
        && fmt.get("type").and_then(Value::as_str) != Some("text")
    {
        return Err("structured output format is not supported".into());
    }
    let mut system = Vec::new();
    if let Some(inst) = opt_str(b.get("instructions"), "instructions")? {
        system.push(inst.to_owned());
    }
    let mut messages = Vec::new();
    match b.get("input") {
        Some(Value::String(s)) => push(&mut messages, Role::User, Part::Text(s.clone())),
        Some(Value::Array(items)) => {
            if items.is_empty() {
                return Err("`input` must not be empty".into());
            }
            for it in items {
                let kind = str_of(it, "type");
                match kind {
                    "function_call" => push(
                        &mut messages,
                        Role::Assistant,
                        Part::ToolCall {
                            id: call_id(it)?,
                            name: req_str(it, "name", "function_call")?.to_owned(),
                            input: parse_args(str_of(it, "arguments")),
                            extra: None,
                        },
                    ),
                    "function_call_output" => {
                        push_result(&mut messages, call_id(it)?, it.get("output"), false)?;
                    }
                    "reasoning" => {
                        let encrypted = str_of(it, "encrypted_content");
                        if !encrypted.is_empty() {
                            let summary: Vec<&str> = it
                                .get("summary")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .map(|s| str_of(s, "text"))
                                .collect();
                            push(
                                &mut messages,
                                Role::Assistant,
                                Part::Reasoning {
                                    text: summary.join("\n\n"),
                                    signature: Some(encrypted.to_owned()),
                                },
                            );
                        }
                    }
                    "message" | "" => {
                        let content = it.get("content").unwrap_or(&Value::Null);
                        match str_of(it, "role") {
                            "system" | "developer" => system_parts(content, &mut system)?,
                            "user" => {
                                for part in content_of(content)? {
                                    push(&mut messages, Role::User, part);
                                }
                            }
                            "assistant" => {
                                let text = nullable_text_of(content)?;
                                if !text.is_empty() {
                                    push(&mut messages, Role::Assistant, Part::Text(text));
                                }
                            }
                            other => return Err(format!("unsupported message role `{other}`")),
                        }
                    }
                    other => return Err(format!("unsupported input item `{other}`")),
                }
            }
        }
        _ => return Err("`input` must be a string or an array".into()),
    }
    let mut tools = Vec::new();
    if let Some(raw_tools) = b.get("tools").filter(|v| !v.is_null()) {
        let list = raw_tools.as_array().ok_or("`tools` must be an array")?;
        for t in list {
            if str_of(t, "type") != "function" {
                return Err(format!("unsupported tool type `{}`", str_of(t, "type")));
            }
            tools.push(Tool {
                name: req_str(t, "name", "function tool")?.to_owned(),
                description: str_of(t, "description").to_owned(),
                schema: schema_or_empty(t.get("parameters"))?,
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
    Ok(Inbound {
        model: model_of(b)?,
        system: join_system(system),
        messages,
        tools,
        max_tokens: tokens(b.get("max_output_tokens"), "max_output_tokens")?,
        stop: Vec::new(),
        effort: opt_str(b.pointer("/reasoning/effort"), "reasoning.effort")?.map(str::to_owned),
        stream: stream_of(b)?,
        include_usage: true,
    })
}

pub(crate) fn reply(model: &str, r: &Reply) -> Value {
    let output = r
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Text(t) => Some(message_item(&new_id("msg"), t)),
            Block::Thinking { text, signature } => {
                Some(reasoning_item(&new_id("rs"), text, signature.as_deref()))
            }
            Block::Redacted(_) => None,
            Block::Call(c) => Some(call_item(
                &new_id("fc"),
                &c.id,
                &c.name,
                normalized_args(&c.args),
                "completed",
            )),
        })
        .collect();
    response(&new_id("resp"), model, now(), &r.finish, output, &r.usage)
}

fn call_id(it: &Value) -> Result<String, String> {
    let c = str_of(it, "call_id");
    let id = if c.is_empty() { str_of(it, "id") } else { c };
    if id.is_empty() {
        Err("function call item requires `call_id`".into())
    } else {
        Ok(id.to_owned())
    }
}

fn incomplete_reason(finish: &Finish) -> Option<&'static str> {
    match finish {
        Finish::Length => Some("max_output_tokens"),
        f if f.refused() => Some("content_filter"),
        _ => None,
    }
}

fn error_code(status: u16) -> &'static str {
    match status {
        429 => "rate_limit_exceeded",
        400 | 404 | 405 | 408 | 413 | 415 => "invalid_request_error",
        401 | 403 => "authentication_error",
        _ => "server_error",
    }
}

fn message_item(id: &str, text: &str) -> Value {
    json!({
        "type": "message",
        "id": id,
        "status": "completed",
        "role": "assistant",
        "content": [{ "type": "output_text", "text": text, "annotations": [] }],
    })
}

fn reasoning_item(id: &str, text: &str, encrypted: Option<&str>) -> Value {
    let summary = if text.is_empty() {
        json!([])
    } else {
        json!([{ "type": "summary_text", "text": text }])
    };
    let mut item = json!({ "type": "reasoning", "id": id, "summary": summary });
    if let Some(e) = encrypted {
        item["encrypted_content"] = json!(e);
    }
    item
}

fn call_item(id: &str, call_id: &str, name: &str, args: &str, status: &str) -> Value {
    json!({
        "type": "function_call",
        "id": id,
        "call_id": call_id,
        "name": name,
        "arguments": args,
        "status": status,
    })
}

fn response(
    id: &str,
    model: &str,
    created: u64,
    finish: &Finish,
    output: Vec<Value>,
    u: &Usage,
) -> Value {
    let reason = incomplete_reason(finish);
    let input = total_input(u);
    json!({
        "id": id,
        "object": "response",
        "created_at": created,
        "status": if reason.is_some() { "incomplete" } else { "completed" },
        "error": null,
        "incomplete_details": reason.map(|r| json!({ "reason": r })),
        "model": model,
        "output": output,
        "usage": {
            "input_tokens": input,
            "output_tokens": u.output,
            "total_tokens": input.saturating_add(u.output),
            "input_tokens_details": { "cached_tokens": u.cache_read },
            "output_tokens_details": { "reasoning_tokens": u.reasoning },
        },
    })
}

struct OpenItem {
    output_index: u32,
    id: String,
    text: String,
}

struct OpenCall {
    idx: u32,
    output_index: u32,
    id: String,
    call_id: String,
    name: String,
    args: String,
}

pub(crate) struct Enc {
    id: String,
    model: String,
    created: u64,
    seq: u64,
    started: bool,
    next_index: u32,
    open_msg: Option<OpenItem>,
    open_reasoning: Option<OpenItem>,
    open_calls: Vec<OpenCall>,
    done: Vec<(u32, Value)>,
    usage: Usage,
    finish: Finish,
}

impl Enc {
    pub fn new(model: &str) -> Self {
        Self {
            id: new_id("resp"),
            model: model.to_owned(),
            created: now(),
            seq: 0,
            started: false,
            next_index: 0,
            open_msg: None,
            open_reasoning: None,
            open_calls: Vec::new(),
            done: Vec::new(),
            usage: Usage::default(),
            finish: Finish::Stop,
        }
    }

    fn alloc_index(&mut self) -> u32 {
        let i = self.next_index;
        self.next_index += 1;
        i
    }

    fn ev(&mut self, name: &str, mut v: Value) -> String {
        v["type"] = json!(name);
        v["sequence_number"] = json!(self.seq);
        self.seq += 1;
        sse(Some(name), &v)
    }

    fn begin(&mut self) -> String {
        if self.started {
            return String::new();
        }
        self.started = true;
        let r = json!({
            "id": self.id,
            "object": "response",
            "created_at": self.created,
            "status": "in_progress",
            "error": null,
            "incomplete_details": null,
            "model": self.model,
            "output": [],
        });
        let mut out = self.ev("response.created", json!({ "response": r }));
        out.push_str(&self.ev("response.in_progress", json!({ "response": r })));
        out
    }

    fn close_msg(&mut self) -> String {
        let Some(msg) = self.open_msg.take() else {
            return String::new();
        };
        let mut out = self.ev(
            "response.output_text.done",
            json!({
                "item_id": msg.id,
                "output_index": msg.output_index,
                "content_index": 0,
                "text": msg.text,
                "logprobs": [],
            }),
        );
        out.push_str(&self.ev(
            "response.content_part.done",
            json!({
                "item_id": msg.id,
                "output_index": msg.output_index,
                "content_index": 0,
                "part": { "type": "output_text", "text": msg.text, "annotations": [] },
            }),
        ));
        let item = message_item(&msg.id, &msg.text);
        out.push_str(&self.ev(
            "response.output_item.done",
            json!({ "output_index": msg.output_index, "item": item }),
        ));
        self.done.push((msg.output_index, item));
        out
    }

    fn begin_reasoning(&mut self) -> String {
        if self.open_reasoning.is_some() {
            return String::new();
        }
        let mut out = self.close_msg();
        let id = new_id("rs");
        let i = self.alloc_index();
        out.push_str(&self.ev(
            "response.output_item.added",
            json!({ "output_index": i, "item": reasoning_item(&id, "", None) }),
        ));
        self.open_reasoning = Some(OpenItem {
            output_index: i,
            id,
            text: String::new(),
        });
        out
    }

    fn close_reasoning(&mut self, encrypted: Option<&str>) -> String {
        let Some(item) = self.open_reasoning.take() else {
            return String::new();
        };
        let mut out = String::new();
        if !item.text.is_empty() {
            out.push_str(&self.ev(
                "response.reasoning_summary_text.done",
                json!({
                    "item_id": item.id,
                    "output_index": item.output_index,
                    "summary_index": 0,
                    "text": item.text,
                }),
            ));
            out.push_str(&self.ev(
                "response.reasoning_summary_part.done",
                json!({
                    "item_id": item.id,
                    "output_index": item.output_index,
                    "summary_index": 0,
                    "part": { "type": "summary_text", "text": item.text },
                }),
            ));
        }
        let done = reasoning_item(&item.id, &item.text, encrypted);
        out.push_str(&self.ev(
            "response.output_item.done",
            json!({ "output_index": item.output_index, "item": done }),
        ));
        self.done.push((item.output_index, done));
        out
    }

    fn close_call(&mut self, call: OpenCall) -> String {
        let mut out = String::new();
        if call.args.is_empty() {
            out.push_str(&self.ev(
                "response.function_call_arguments.delta",
                json!({ "item_id": call.id, "output_index": call.output_index, "delta": "{}" }),
            ));
        }
        let args = normalized_args(&call.args);
        out.push_str(&self.ev(
            "response.function_call_arguments.done",
            json!({ "item_id": call.id, "output_index": call.output_index, "arguments": args }),
        ));
        let item = call_item(&call.id, &call.call_id, &call.name, args, "completed");
        out.push_str(&self.ev(
            "response.output_item.done",
            json!({ "output_index": call.output_index, "item": item }),
        ));
        self.done.push((call.output_index, item));
        out
    }

    fn close_all(&mut self) -> String {
        let mut out = self.close_msg();
        out.push_str(&self.close_reasoning(None));
        let remaining: Vec<OpenCall> = self.open_calls.drain(..).collect();
        for call in remaining {
            out.push_str(&self.close_call(call));
        }
        out
    }

    fn sorted_done(&mut self) -> Vec<Value> {
        let mut items = std::mem::take(&mut self.done);
        items.sort_by_key(|(idx, _)| *idx);
        items.into_iter().map(|(_, v)| v).collect()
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
            Delta::Redacted(_)
            | Delta::ReasoningDetails(_)
            | Delta::Phase(_)
            | Delta::ToolExtra { .. } => {
                return String::new();
            }
            _ => {}
        }
        let mut out = self.begin();
        match d {
            Delta::Reasoning(t) => {
                out.push_str(&self.begin_reasoning());
                if let Some(item) = &mut self.open_reasoning {
                    let first = item.text.is_empty();
                    item.text.push_str(&t);
                    let id = item.id.clone();
                    let i = item.output_index;
                    if first {
                        out.push_str(&self.ev(
                            "response.reasoning_summary_part.added",
                            json!({
                                "item_id": id,
                                "output_index": i,
                                "summary_index": 0,
                                "part": { "type": "summary_text", "text": "" },
                            }),
                        ));
                    }
                    out.push_str(&self.ev(
                        "response.reasoning_summary_text.delta",
                        json!({ "item_id": id, "output_index": i, "summary_index": 0, "delta": t }),
                    ));
                }
            }
            Delta::Signature(s) => {
                out.push_str(&self.begin_reasoning());
                out.push_str(&self.close_reasoning(Some(&s)));
            }
            Delta::Text(t) => {
                out.push_str(&self.close_reasoning(None));
                if self.open_msg.is_none() {
                    let id = new_id("msg");
                    let i = self.alloc_index();
                    out.push_str(&self.ev(
                        "response.output_item.added",
                        json!({
                            "output_index": i,
                            "item": { "type": "message", "id": id, "status": "in_progress", "role": "assistant", "content": [] },
                        }),
                    ));
                    out.push_str(&self.ev(
                        "response.content_part.added",
                        json!({
                            "item_id": id,
                            "output_index": i,
                            "content_index": 0,
                            "part": { "type": "output_text", "text": "", "annotations": [] },
                        }),
                    ));
                    self.open_msg = Some(OpenItem {
                        output_index: i,
                        id,
                        text: String::new(),
                    });
                }
                if let Some(msg) = &mut self.open_msg {
                    msg.text.push_str(&t);
                    let id = msg.id.clone();
                    let i = msg.output_index;
                    out.push_str(&self.ev(
                        "response.output_text.delta",
                        json!({ "item_id": id, "output_index": i, "content_index": 0, "delta": t, "logprobs": [] }),
                    ));
                }
            }
            Delta::ToolStart {
                idx,
                id: call_id,
                name,
            } => {
                out.push_str(&self.close_msg());
                out.push_str(&self.close_reasoning(None));
                let id = new_id("fc");
                let i = self.alloc_index();
                out.push_str(&self.ev(
                    "response.output_item.added",
                    json!({ "output_index": i, "item": call_item(&id, &call_id, &name, "", "in_progress") }),
                ));
                self.open_calls.push(OpenCall {
                    idx,
                    output_index: i,
                    id,
                    call_id,
                    name,
                    args: String::new(),
                });
            }
            Delta::ToolArgs { idx, fragment } => {
                let target = self
                    .open_calls
                    .iter_mut()
                    .rev()
                    .find(|c| c.idx == idx)
                    .map(|c| {
                        c.args.push_str(&fragment);
                        (c.id.clone(), c.output_index)
                    });
                if let Some((item_id, i)) = target {
                    out.push_str(&self.ev(
                        "response.function_call_arguments.delta",
                        json!({ "item_id": item_id, "output_index": i, "delta": fragment }),
                    ));
                }
            }
            Delta::ToolEnd { idx } => {
                if let Some(pos) = self.open_calls.iter().rposition(|c| c.idx == idx) {
                    let call = self.open_calls.remove(pos);
                    out.push_str(&self.close_call(call));
                }
            }
            Delta::Usage(_)
            | Delta::Finish(_)
            | Delta::Redacted(_)
            | Delta::ReasoningDetails(_)
            | Delta::Phase(_)
            | Delta::ToolExtra { .. } => {}
        }
        out
    }

    pub fn keepalive(&mut self) -> String {
        let out = self.begin();
        if out.is_empty() {
            return KEEPALIVE_COMMENT.to_owned();
        }
        out
    }

    pub fn end(&mut self) -> String {
        let mut out = self.begin();
        out.push_str(&self.close_all());
        let output = self.sorted_done();
        let r = response(
            &self.id,
            &self.model,
            self.created,
            &self.finish,
            output,
            &self.usage,
        );
        let name = if incomplete_reason(&self.finish).is_some() {
            "response.incomplete"
        } else {
            "response.completed"
        };
        out.push_str(&self.ev(name, json!({ "response": r })));
        out
    }

    pub fn fail(&mut self, status: u16, msg: &str) -> String {
        let mut out = self.begin();
        let output = self.sorted_done();
        let r = json!({
            "id": self.id,
            "object": "response",
            "created_at": self.created,
            "status": "failed",
            "error": { "code": error_code(status), "message": msg },
            "incomplete_details": null,
            "model": self.model,
            "output": output,
            "usage": null,
        });
        out.push_str(&self.ev("response.failed", json!({ "response": r })));
        out
    }
}
