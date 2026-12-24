use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};

use super::{emit, joined_text, json, num, obj, text};
use crate::error::Error;
use crate::sse::Frame;
use crate::types::{Delta, Finish, ModelRequest, Part, Role, Usage};

pub(super) fn body(req: &ModelRequest) -> Value {
    let mut input = Vec::new();
    if let Some(s) = req.system.as_ref().filter(|s| !s.is_empty()) {
        input.push(json!({ "role": "developer", "content": s }));
    }
    for m in &req.messages {
        let text = joined_text(&m.parts);
        let mut items: Vec<Value> = Vec::new();
        let mut loose: Vec<Value> = Vec::new();
        for p in &m.parts {
            match p {
                Part::ToolCall {
                    id, name, input, ..
                } => items.push(json!({
                    "type": "function_call",
                    "call_id": id,
                    "name": name,
                    "arguments": input.to_string(),
                })),
                Part::ToolResult { id, output, .. } => items.push(
                    json!({ "type": "function_call_output", "call_id": id, "output": output }),
                ),
                Part::Image { media_type, data } => {
                    let url = format!("data:{media_type};base64,{data}");
                    let Some(last) = items
                        .last_mut()
                        .filter(|l| l["type"] == "function_call_output")
                    else {
                        loose.push(json!({ "type": "input_image", "image_url": url }));
                        continue;
                    };
                    if let Some(t) = last["output"].as_str() {
                        last["output"] = if t.is_empty() {
                            json!([])
                        } else {
                            json!([{ "type": "input_text", "text": t }])
                        };
                    }
                    if let Some(out) = last["output"].as_array_mut() {
                        out.push(json!({ "type": "input_image", "image_url": url }));
                    }
                }
                _ => {}
            }
        }
        let role = match m.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        let thoughts = m.parts.iter().filter_map(|p| match p {
            Part::Reasoning {
                text,
                signature: Some(enc),
            } => Some(json!({
                "type": "reasoning",
                "summary": if text.is_empty() {
                    json!([])
                } else {
                    json!([{ "type": "summary_text", "text": text }])
                },
                "encrypted_content": enc,
            })),
            _ => None,
        });
        let mut msg = if loose.is_empty() {
            (!text.is_empty()).then(|| json!({ "role": role, "content": text }))
        } else {
            let mut content = Vec::new();
            if !text.is_empty() {
                content.push(json!({ "type": "input_text", "text": text }));
            }
            content.extend(loose);
            Some(json!({ "role": role, "content": content }))
        };
        match m.role {
            Role::User => {
                input.extend(items);
                input.extend(msg);
            }
            Role::Assistant => {
                let phase = m.parts.iter().find_map(|p| match p {
                    Part::Phase(p) => Some(p),
                    _ => None,
                });
                if let Some((msg, phase)) = msg.as_mut().zip(phase) {
                    msg["phase"] = json!(phase);
                }
                if msg.is_some() || !items.is_empty() {
                    input.extend(thoughts);
                }
                input.extend(msg);
                input.extend(items);
            }
        }
    }
    let mut b = obj([
        ("model", json!(req.model)),
        ("input", Value::Array(input)),
        ("stream", json!(true)),
        ("store", json!(false)),
    ]);
    if let Some(key) = req.cache_key.as_deref().filter(|k| !k.is_empty()) {
        b.insert("prompt_cache_key".into(), json!(key));
    }
    if let Some(n) = req.max_tokens {
        b.insert("max_output_tokens".into(), json!(n));
    }
    if !req.tools.is_empty() {
        let tools = req
            .tools
            .iter()
            .map(|t| json!({ "type": "function", "name": t.name, "description": t.description, "parameters": super::portable(&t.schema), "strict": false }))
            .collect();
        b.insert("tools".into(), tools);
    }
    if let Some(e) = &req.effort {
        b.insert(
            "reasoning".into(),
            json!({ "effort": e.as_str(), "summary": "auto" }),
        );
        b.insert("include".into(), json!(["reasoning.encrypted_content"]));
    }
    Value::Object(b)
}

#[derive(Default)]
pub(crate) struct State {
    tools: HashMap<u64, (u32, bool)>,
    next: u32,
    refused: bool,
}

impl State {
    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        let v = json(&f.data)?;
        let item = num(&v, "/output_index");
        match text(&v, "/type") {
            "response.output_item.added" if text(&v, "/item/type") == "function_call" => {
                let idx = self.next;
                self.next += 1;
                self.tools.insert(item, (idx, false));
                out.push_back(Delta::ToolStart {
                    idx,
                    id: text(&v, "/item/call_id").to_owned(),
                    name: text(&v, "/item/name").to_owned(),
                });
            }
            "response.function_call_arguments.delta" => {
                let frag = text(&v, "/delta");
                if let Some((idx, seen)) = self.tools.get_mut(&item)
                    && !frag.is_empty()
                {
                    *seen = true;
                    out.push_back(Delta::ToolArgs {
                        idx: *idx,
                        fragment: frag.to_owned(),
                    });
                }
            }
            "response.output_item.done" if text(&v, "/item/type") == "reasoning" => {
                let enc = text(&v, "/item/encrypted_content");
                if !enc.is_empty() {
                    out.push_back(Delta::Signature(enc.to_owned()));
                }
            }
            "response.output_item.done" if text(&v, "/item/type") == "message" => {
                emit(out, text(&v, "/item/phase"), Delta::Phase);
            }
            "response.output_item.done" => {
                if let Some((idx, seen)) = self.tools.remove(&item) {
                    let args = text(&v, "/item/arguments");
                    if !seen && !args.is_empty() {
                        out.push_back(Delta::ToolArgs {
                            idx,
                            fragment: args.to_owned(),
                        });
                    }
                    out.push_back(Delta::ToolEnd { idx });
                } else if text(&v, "/item/type") == "function_call" {
                    let idx = self.next;
                    self.next += 1;
                    out.push_back(Delta::ToolStart {
                        idx,
                        id: text(&v, "/item/call_id").to_owned(),
                        name: text(&v, "/item/name").to_owned(),
                    });
                    let args = text(&v, "/item/arguments");
                    if !args.is_empty() {
                        out.push_back(Delta::ToolArgs {
                            idx,
                            fragment: args.to_owned(),
                        });
                    }
                    out.push_back(Delta::ToolEnd { idx });
                }
            }
            "response.output_text.delta" => {
                emit(out, text(&v, "/delta"), Delta::Text);
            }
            "response.refusal.delta" => {
                self.refused = true;
                emit(out, text(&v, "/delta"), Delta::Text);
            }
            "response.reasoning_summary_part.added" if num(&v, "/summary_index") > 0 => {
                out.push_back(Delta::Reasoning("\n\n".to_owned()));
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                emit(out, text(&v, "/delta"), Delta::Reasoning)
            }
            kind @ ("response.completed" | "response.incomplete" | "response.cancelled") => {
                if !self.tools.is_empty() {
                    let mut open: Vec<u32> = self.tools.drain().map(|(_, (idx, _))| idx).collect();
                    open.sort_unstable();
                    for idx in open {
                        out.push_back(Delta::ToolEnd { idx });
                    }
                }
                if let Some(u) = v.pointer("/response/usage")
                    && let (Some(input), Some(output)) = (
                        u.get("input_tokens").and_then(Value::as_u64),
                        u.get("output_tokens").and_then(Value::as_u64),
                    )
                {
                    let cached = num(u, "/input_tokens_details/cached_tokens").min(input);
                    let written =
                        num(u, "/input_tokens_details/cache_write_tokens").min(input - cached);
                    out.push_back(Delta::Usage(Usage {
                        input: input - cached - written,
                        output,
                        cache_read: cached,
                        cache_write: written,
                        reasoning: num(u, "/output_tokens_details/reasoning_tokens"),
                        charge: None,
                    }));
                }
                let finish = match (kind, text(&v, "/response/incomplete_details/reason")) {
                    ("response.incomplete", "max_output_tokens") => Finish::Length,
                    ("response.incomplete", r) => Finish::Other(r.to_owned()),
                    ("response.cancelled", _) => Finish::Other("cancelled".to_owned()),
                    _ if self.refused => Finish::Other("refusal".to_owned()),
                    _ if self.next > 0 => Finish::ToolUse,
                    _ => Finish::Stop,
                };
                out.push_back(Delta::Finish(finish));
                return Ok(true);
            }
            "response.failed" => {
                let e = &v["response"]["error"];
                return Err(super::stream_error(if e.is_null() { &v } else { e }));
            }
            "error" => {
                let e = &v["error"];
                return Err(super::stream_error(if e.is_object() { e } else { &v }));
            }
            _ => {}
        }
        Ok(false)
    }
}
