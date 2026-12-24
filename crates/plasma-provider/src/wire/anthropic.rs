use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};

use super::{emit, json, num, obj, text};
use crate::error::Error;
use crate::provider::DEFAULT_OUTPUT;
use crate::sse::Frame;
use crate::types::{Delta, Finish, Message, ModelRequest, Part, Role, Usage};

pub(super) fn body(req: &ModelRequest) -> Value {
    let max = req
        .max_tokens
        .unwrap_or(DEFAULT_OUTPUT)
        .max(req.budget.map_or(0, |b| b + 1024));
    let mut messages: Vec<Value> = req.messages.iter().filter_map(message).collect();
    let users = messages
        .iter_mut()
        .rev()
        .filter(|m| m["role"] == "user")
        .take(2);
    for m in users {
        if let Some(last) = m["content"].as_array_mut().and_then(|c| c.last_mut()) {
            last["cache_control"] = json!({ "type": "ephemeral" });
        }
    }
    let mut b = obj([
        ("model", json!(req.model)),
        ("max_tokens", json!(max)),
        ("stream", json!(true)),
        ("messages", Value::Array(messages)),
    ]);
    if let Some(s) = req.system.as_ref().filter(|s| !s.is_empty()) {
        b.insert(
            "system".into(),
            json!([{ "type": "text", "text": s, "cache_control": { "type": "ephemeral" } }]),
        );
    }
    if !req.tools.is_empty() {
        let mut tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema }))
            .collect();
        if let Some(last) = tools.last_mut() {
            last["cache_control"] = json!({ "type": "ephemeral" });
        }
        b.insert("tools".into(), Value::Array(tools));
    }
    match (req.budget, &req.effort) {
        (Some(n), _) => {
            b.insert(
                "thinking".into(),
                json!({ "type": "enabled", "budget_tokens": n }),
            );
        }
        (None, Some(_)) => {
            b.insert(
                "thinking".into(),
                json!({ "type": "adaptive", "display": "summarized" }),
            );
        }
        (None, None) => {}
    }
    if let Some(e) = &req.effort {
        b.insert("output_config".into(), json!({ "effort": e.as_str() }));
    }
    if let Some(c) = &req.clear {
        let mut edits = Vec::new();
        if b.contains_key("thinking") {
            edits.push(json!({ "type": "clear_thinking_20251015", "keep": "all" }));
        }
        edits.push(json!({
            "type": "clear_tool_uses_20250919",
            "trigger": { "type": "tool_uses", "value": c.keep + c.batch },
            "keep": { "type": "tool_uses", "value": c.keep },
            "exclude_tools": c.exclude,
        }));
        b.insert("context_management".into(), json!({ "edits": edits }));
    }
    Value::Object(b)
}

fn message(m: &Message) -> Option<Value> {
    let role = match m.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let mut content: Vec<Value> = Vec::new();
    for p in &m.parts {
        let Some(v) = part(p) else { continue };
        match content.last_mut() {
            Some(last) if v["type"] == "image" && last["type"] == "tool_result" => {
                if let Some(t) = last["content"].as_str() {
                    last["content"] = if t.is_empty() {
                        json!([])
                    } else {
                        json!([{ "type": "text", "text": t }])
                    };
                }
                if let Some(c) = last["content"].as_array_mut() {
                    c.push(v);
                }
            }
            _ => content.push(v),
        }
    }
    (!content.is_empty()).then(|| json!({ "role": role, "content": content }))
}

fn part(p: &Part) -> Option<Value> {
    Some(match p {
        Part::Text(t) if !t.is_empty() => json!({ "type": "text", "text": t }),
        Part::Text(_) | Part::Phase(_) | Part::ReasoningDetails(_) => return None,
        Part::Reasoning { text, signature } => {
            json!({ "type": "thinking", "thinking": text, "signature": signature.as_ref()? })
        }
        Part::Redacted(data) => json!({ "type": "redacted_thinking", "data": data }),
        Part::ToolCall {
            id, name, input, ..
        } => {
            json!({ "type": "tool_use", "id": id, "name": name, "input": input })
        }
        Part::ToolResult {
            id,
            output,
            is_error: true,
        } => {
            json!({ "type": "tool_result", "tool_use_id": id, "content": output, "is_error": true })
        }
        Part::ToolResult { id, output, .. } => {
            json!({ "type": "tool_result", "tool_use_id": id, "content": output })
        }
        Part::Image { media_type, data } => json!({
            "type": "image",
            "source": { "type": "base64", "media_type": media_type, "data": data },
        }),
    })
}

#[derive(Default)]
pub(crate) struct State {
    tools: HashMap<u64, u32>,
    next: u32,
    usage: Option<Usage>,
    finish: Option<Finish>,
    signature: String,
}

impl State {
    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        let v = json(&f.data)?;
        let block = num(&v, "/index");
        match text(&v, "/type") {
            "message_start" => {
                if let Some(u) = v.pointer("/message/usage").filter(|u| u.is_object())
                    && [
                        "input_tokens",
                        "output_tokens",
                        "cache_read_input_tokens",
                        "cache_creation_input_tokens",
                    ]
                    .iter()
                    .any(|key| u.get(key).and_then(Value::as_u64).is_some())
                {
                    let usage = Usage {
                        input: num(u, "/input_tokens"),
                        output: num(u, "/output_tokens"),
                        cache_read: num(u, "/cache_read_input_tokens"),
                        cache_write: num(u, "/cache_creation_input_tokens"),
                        reasoning: 0,
                        charge: None,
                    };
                    self.usage = Some(usage);
                    out.push_back(Delta::Usage(usage));
                }
            }
            "content_block_start" if text(&v, "/content_block/type") == "tool_use" => {
                let idx = self.next;
                self.next += 1;
                self.tools.insert(block, idx);
                out.push_back(Delta::ToolStart {
                    idx,
                    id: text(&v, "/content_block/id").to_owned(),
                    name: text(&v, "/content_block/name").to_owned(),
                });
            }
            "content_block_start" if text(&v, "/content_block/type") == "redacted_thinking" => {
                emit(out, text(&v, "/content_block/data"), Delta::Redacted)
            }
            "content_block_delta" => match text(&v, "/delta/type") {
                "text_delta" => emit(out, text(&v, "/delta/text"), Delta::Text),
                "thinking_delta" => emit(out, text(&v, "/delta/thinking"), Delta::Reasoning),
                "signature_delta" => self.signature.push_str(text(&v, "/delta/signature")),
                "input_json_delta" => {
                    let frag = text(&v, "/delta/partial_json");
                    if let Some(&idx) = self.tools.get(&block)
                        && !frag.is_empty()
                    {
                        out.push_back(Delta::ToolArgs {
                            idx,
                            fragment: frag.to_owned(),
                        });
                    }
                }
                _ => {}
            },
            "content_block_stop" => {
                let signature = std::mem::take(&mut self.signature);
                emit(out, &signature, Delta::Signature);
                if let Some(&idx) = self.tools.get(&block) {
                    out.push_back(Delta::ToolEnd { idx });
                }
            }
            "message_delta" => {
                if let Some(r) = v.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.finish = Some(match r {
                        "end_turn" | "stop_sequence" => Finish::Stop,
                        "max_tokens" => Finish::Length,
                        "tool_use" => Finish::ToolUse,
                        r => Finish::Other(r.to_owned()),
                    });
                }
                if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
                    let slot = self.usage.get_or_insert_with(Usage::default);
                    if let Some(n) = u.get("input_tokens").and_then(Value::as_u64) {
                        slot.input = n;
                    }
                    if let Some(n) = u.get("output_tokens").and_then(Value::as_u64) {
                        slot.output = n;
                    }
                    if let Some(n) = u.get("cache_read_input_tokens").and_then(Value::as_u64) {
                        slot.cache_read = n;
                    }
                    if let Some(n) = u.get("cache_creation_input_tokens").and_then(Value::as_u64) {
                        slot.cache_write = n;
                    }
                    if let Some(n) = u
                        .pointer("/output_tokens_details/thinking_tokens")
                        .and_then(Value::as_u64)
                    {
                        slot.reasoning = n;
                    }
                }
            }
            "message_stop" => {
                if let Some(usage) = self.usage.take() {
                    out.push_back(Delta::Usage(usage));
                }
                out.push_back(Delta::Finish(self.finish.take().unwrap_or(Finish::Stop)));
                return Ok(true);
            }
            "error" => return Err(super::stream_error(&v["error"])),
            _ => {}
        }
        Ok(false)
    }
}
