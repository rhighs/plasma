use std::collections::VecDeque;

use serde_json::{Map, Value, json};

use super::{emit, joined_text, json, num, obj, text};
use crate::error::Error;
use crate::sse::Frame;
use crate::types::{Delta, Finish, ModelRequest, Part, Role, Style, Usage};

fn claude(model: &str) -> bool {
    model
        .rsplit('/')
        .next()
        .is_some_and(|id| id.starts_with("claude-"))
}

pub(super) fn body(req: &ModelRequest, style: Style) -> Value {
    let mut msgs: Vec<Value> = req
        .system
        .iter()
        .map(|s| json!({ "role": "system", "content": s }))
        .collect();
    let turn = req
        .messages
        .iter()
        .rposition(|m| m.role == Role::User && !joined_text(&m.parts).is_empty());
    for (i, m) in req.messages.iter().enumerate() {
        let text = joined_text(&m.parts);
        match m.role {
            Role::User => {
                msgs.extend(m.parts.iter().filter_map(|p| match p {
                    Part::ToolResult { id, output, .. } => {
                        Some(json!({ "role": "tool", "tool_call_id": id, "content": output }))
                    }
                    _ => None,
                }));
                let images: Vec<Value> = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::Image { media_type, data } => Some(json!({
                            "type": "image_url",
                            "image_url": { "url": format!("data:{media_type};base64,{data}") },
                        })),
                        _ => None,
                    })
                    .collect();
                if !images.is_empty() {
                    let mut content = Vec::new();
                    if !text.is_empty() {
                        content.push(json!({ "type": "text", "text": text }));
                    }
                    content.extend(images);
                    msgs.push(json!({ "role": "user", "content": content }));
                } else if !text.is_empty() {
                    msgs.push(json!({ "role": "user", "content": text }));
                }
            }
            Role::Assistant => {
                let calls: Vec<Value> = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::ToolCall {
                            id,
                            name,
                            input,
                            extra,
                        } => {
                            let mut call = json!({
                                "id": id,
                                "type": "function",
                                "function": { "name": name, "arguments": input.to_string() },
                            });
                            if let Some(x) = extra {
                                call["extra_content"] = x.clone();
                            }
                            Some(call)
                        }
                        _ => None,
                    })
                    .collect();
                let content = if text.is_empty() {
                    Value::Null
                } else {
                    json!(text)
                };
                let mut msg = obj([("role", json!("assistant")), ("content", content)]);
                let thought: String = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::Reasoning { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                let signed: Vec<Value> = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::Reasoning {
                            text,
                            signature: Some(s),
                        } => Some(json!({ "type": "thinking", "thinking": text, "signature": s })),
                        Part::Redacted(d) => {
                            Some(json!({ "type": "redacted_thinking", "data": d }))
                        }
                        _ => None,
                    })
                    .collect();
                if style == Style::Openrouter {
                    let details: Vec<Value> = m
                        .parts
                        .iter()
                        .filter_map(|p| match p {
                            Part::ReasoningDetails(d) => Some(d),
                            _ => None,
                        })
                        .flatten()
                        .cloned()
                        .collect();
                    if !details.is_empty() {
                        msg.insert("reasoning_details".into(), Value::Array(details));
                    }
                } else if turn.is_none_or(|t| i > t) {
                    if !signed.is_empty() {
                        msg.insert("thinking_blocks".into(), Value::Array(signed));
                    } else if !thought.is_empty() {
                        msg.insert("reasoning_content".into(), json!(thought));
                    }
                }
                if !calls.is_empty() {
                    msg.insert("tool_calls".into(), Value::Array(calls));
                }
                if !text.is_empty()
                    || msg.contains_key("tool_calls")
                    || msg.contains_key("reasoning_content")
                    || msg.contains_key("thinking_blocks")
                    || msg.contains_key("reasoning_details")
                {
                    msgs.push(Value::Object(msg));
                }
            }
        }
    }
    let mut b = obj([
        ("model", json!(req.model)),
        ("messages", Value::Array(msgs)),
        ("stream", json!(true)),
        ("stream_options", json!({ "include_usage": true })),
    ]);
    if style == Style::Openai
        && let Some(key) = req.cache_key.as_deref().filter(|k| !k.is_empty())
    {
        b.insert("prompt_cache_key".into(), json!(key));
    }
    if style == Style::Openrouter && claude(&req.model) {
        b.insert("cache_control".into(), json!({ "type": "ephemeral" }));
    }
    if let Some(n) = req.max_tokens {
        let cap = if style == Style::Openai {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        b.insert(cap.into(), json!(n));
    }
    if !req.tools.is_empty() {
        let tools = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": { "name": t.name, "description": t.description, "parameters": super::portable(&t.schema) },
                })
            })
            .collect();
        b.insert("tools".into(), tools);
    }
    if let Some(e) = &req.effort {
        match style {
            Style::Default | Style::Openai => {
                b.insert("reasoning_effort".into(), json!(e.as_str()));
            }
            Style::Openrouter => {
                b.insert("reasoning".into(), json!({ "effort": e.as_str() }));
            }
            Style::Deepseek if e.is_none() => {
                b.insert("thinking".into(), json!({ "type": "disabled" }));
            }
            Style::Deepseek => {
                b.insert("thinking".into(), json!({ "type": "enabled" }));
                b.insert("reasoning_effort".into(), json!(e.as_str()));
            }
        }
    }
    Value::Object(b)
}

struct OpenTool {
    provider_idx: u64,
    idx: Option<u32>,
    id: String,
    name: String,
    pending_extra: Vec<Value>,
}

#[derive(Default)]
pub(crate) struct State {
    open: Vec<OpenTool>,
    next_tool: u32,
    finish: Option<Finish>,
    past: bool,
    inside: bool,
    trim: bool,
    hold: String,
    refused: bool,
    style: Style,
    details: Vec<Value>,
}

fn start_tool(
    tool: &mut OpenTool,
    next_tool: &mut u32,
    out: &mut VecDeque<Delta>,
) -> Result<u32, Error> {
    if let Some(idx) = tool.idx {
        return Ok(idx);
    }
    let idx = *next_tool;
    *next_tool = next_tool
        .checked_add(1)
        .ok_or_else(|| Error::Provider("too many tool calls".into()))?;
    tool.idx = Some(idx);
    out.push_back(Delta::ToolStart {
        idx,
        id: tool.id.clone(),
        name: tool.name.clone(),
    });
    for extra in tool.pending_extra.drain(..) {
        out.push_back(Delta::ToolExtra { idx, extra });
    }
    Ok(idx)
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

fn partial(s: &str, tag: &str) -> usize {
    (1..tag.len().min(s.len() + 1))
        .rev()
        .find(|n| s.is_char_boundary(s.len() - n) && s.ends_with(&tag[..*n]))
        .unwrap_or(0)
}

fn reasoning(choice: &Value) -> String {
    let delta = &choice["delta"];
    for key in ["reasoning_content", "reasoning_text", "reasoning"] {
        if let Some(s) = delta[key].as_str().filter(|s| !s.is_empty()) {
            return s.to_owned();
        }
    }
    let r = &delta["reasoning"];
    if matches!(
        r["type"].as_str(),
        None | Some("text" | "summary" | "reasoning.text" | "reasoning.summary")
    ) && let Some(s) = ["text", "content", "summary"]
        .into_iter()
        .filter_map(|k| r.get(k)?.as_str())
        .find(|s| !s.is_empty())
    {
        return s.to_owned();
    }
    details(choice)
}

fn details(choice: &Value) -> String {
    choice
        .pointer("/delta/reasoning_details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| match d.get("type").and_then(Value::as_str) {
            Some("reasoning.text") => Some(text(d, "/text")),
            Some("reasoning.summary") => Some(text(d, "/summary")),
            _ => None,
        })
        .fold(String::new(), |mut acc, t| {
            acc.push_str(t);
            acc
        })
}

fn merge_detail(details: &mut Vec<Value>, new: &Map<String, Value>) {
    let field = match new.get("type").and_then(Value::as_str) {
        Some("reasoning.text") => Some("text"),
        Some("reasoning.summary") => Some("summary"),
        _ => None,
    };
    let last = details
        .last_mut()
        .and_then(Value::as_object_mut)
        .filter(|last| {
            ["type", "index"]
                .iter()
                .all(|k| last.get(*k) == new.get(*k))
                && last.get("signature").is_none_or(Value::is_null)
        });
    let (Some(field), Some(last)) = (field, last) else {
        details.push(Value::Object(new.clone()));
        return;
    };
    for (k, v) in new.iter().filter(|(_, v)| !v.is_null()) {
        match (last.get_mut(k), v) {
            (Some(Value::String(all)), Value::String(s)) if k == field => all.push_str(s),
            _ => {
                last.insert(k.clone(), v.clone());
            }
        }
    }
}

fn charge(style: Style, u: &Value) -> Option<f64> {
    u["cost"]
        .as_f64()
        .filter(|c| style == Style::Openrouter && *c >= 0.0 && u["is_byok"] != true)
}

impl State {
    pub fn new(style: Style) -> Self {
        Self {
            style,
            ..Self::default()
        }
    }

    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        if f.data == "[DONE]" {
            self.eof(out)?;
            return Ok(true);
        }
        let v = json(&f.data)?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            return Err(super::stream_error(e));
        }
        if let Some(u) = v.get("usage")
            && let (Some(input), Some(output)) = (
                u.get("prompt_tokens").and_then(Value::as_u64),
                u.get("completion_tokens").and_then(Value::as_u64),
            )
        {
            let cached = u
                .pointer("/prompt_tokens_details/cached_tokens")
                .and_then(Value::as_u64)
                .or_else(|| u.get("prompt_cache_hit_tokens").and_then(Value::as_u64))
                .unwrap_or(0)
                .min(input);
            let written = u
                .pointer("/prompt_tokens_details/cache_write_tokens")
                .or_else(|| u.get("cache_creation_input_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(input - cached);
            out.push_back(Delta::Usage(Usage {
                input: input - cached - written,
                output,
                cache_read: cached,
                cache_write: written,
                reasoning: num(u, "/completion_tokens_details/reasoning_tokens"),
                charge: charge(self.style, u),
            }));
        }
        let Some(choice) = v.pointer("/choices/0") else {
            return Ok(false);
        };
        let reasoning = reasoning(choice);
        if !reasoning.is_empty() {
            self.past = true;
        }
        emit(out, &reasoning, Delta::Reasoning);
        if self.style == Style::Openrouter {
            for d in choice
                .pointer("/delta/reasoning_details")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
            {
                merge_detail(&mut self.details, d);
            }
        }
        for b in choice
            .pointer("/delta/thinking_blocks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match b["type"].as_str() {
                Some("thinking") => emit(out, text(b, "/signature"), Delta::Signature),
                Some("redacted_thinking") => emit(out, text(b, "/data"), Delta::Redacted),
                _ => {}
            }
        }
        self.content(text(choice, "/delta/content"), out);
        let refusal = text(choice, "/delta/refusal");
        if !refusal.is_empty() {
            self.refused = true;
            self.flush(out);
            emit(out, refusal, Delta::Text);
        }
        for tc in choice
            .pointer("/delta/tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let provider_idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0);
            let id = text(tc, "/id");
            let name = text(tc, "/function/name");
            let frag = text(tc, "/function/arguments");
            let extra = tc.get("extra_content").filter(|x| x.is_object());

            let pos = if !id.is_empty() {
                if let Some(pos) = self.open.iter().position(|c| c.id == id) {
                    pos
                } else {
                    self.open.push(OpenTool {
                        provider_idx,
                        idx: None,
                        id: id.to_owned(),
                        name: String::new(),
                        pending_extra: Vec::new(),
                    });
                    self.open.len() - 1
                }
            } else if let Some(pos) = self
                .open
                .iter()
                .rposition(|c| c.provider_idx == provider_idx)
                .filter(|&p| name.is_empty() || self.open[p].idx.is_none())
            {
                pos
            } else if !name.is_empty() || !frag.is_empty() {
                let synth_id = loop {
                    let candidate = super::next_synthetic_call_id();
                    if !self.open.iter().any(|c| c.id == candidate) {
                        break candidate;
                    }
                };
                self.open.push(OpenTool {
                    provider_idx,
                    idx: None,
                    id: synth_id,
                    name: String::new(),
                    pending_extra: Vec::new(),
                });
                self.open.len() - 1
            } else {
                continue;
            };

            let tool = &mut self.open[pos];
            if tool.idx.is_none() && !name.is_empty() {
                tool.name.push_str(name);
            }
            if let Some(extra) = extra {
                if let Some(idx) = tool.idx {
                    out.push_back(Delta::ToolExtra {
                        idx,
                        extra: extra.clone(),
                    });
                } else {
                    tool.pending_extra.push(extra.clone());
                }
            }
            if !frag.is_empty() {
                let idx = start_tool(tool, &mut self.next_tool, out)?;
                out.push_back(Delta::ToolArgs {
                    idx,
                    fragment: frag.to_owned(),
                });
            }
        }
        if let Some(r) = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
        {
            self.flush(out);
            self.close(out)?;
            self.finish = Some(match r {
                "stop" if self.refused => Finish::Other("refusal".to_owned()),
                "stop" => Finish::Stop,
                "length" => Finish::Length,
                "tool_calls" | "function_call" => Finish::ToolUse,
                r => Finish::Other(r.to_owned()),
            });
        }
        Ok(false)
    }

    pub fn eof(&mut self, out: &mut VecDeque<Delta>) -> Result<(), Error> {
        if self.finish.is_none() {
            return Err(Error::Truncated);
        }
        self.end(out)
    }

    fn content(&mut self, s: &str, out: &mut VecDeque<Delta>) {
        let mut buf = std::mem::take(&mut self.hold);
        buf.push_str(s);
        let mut cur = buf.as_str();
        loop {
            if self.inside {
                if let Some(i) = cur.find(CLOSE) {
                    emit(out, &cur[..i], Delta::Reasoning);
                    cur = &cur[i + CLOSE.len()..];
                    self.inside = false;
                    self.trim = true;
                    continue;
                }
                let keep = partial(cur, CLOSE);
                let (head, tail) = cur.split_at(cur.len() - keep);
                emit(out, head, Delta::Reasoning);
                self.hold = tail.to_owned();
                return;
            }
            if self.trim {
                cur = cur.trim_start();
                if cur.is_empty() {
                    return;
                }
                self.trim = false;
            }
            if !self.past {
                let t = cur.trim_start();
                if let Some(rest) = t.strip_prefix(OPEN) {
                    cur = rest;
                    self.inside = true;
                    self.past = true;
                    continue;
                }
                if t.is_empty() || OPEN.starts_with(t) {
                    self.hold = cur.to_owned();
                    return;
                }
                self.past = true;
            }
            emit(out, cur, Delta::Text);
            return;
        }
    }

    fn flush(&mut self, out: &mut VecDeque<Delta>) {
        let hold = std::mem::take(&mut self.hold);
        emit(
            out,
            &hold,
            if self.inside {
                Delta::Reasoning
            } else {
                Delta::Text
            },
        );
    }

    fn close(&mut self, out: &mut VecDeque<Delta>) -> Result<(), Error> {
        for mut tool in self.open.drain(..) {
            let idx = start_tool(&mut tool, &mut self.next_tool, out)?;
            out.push_back(Delta::ToolEnd { idx });
        }
        Ok(())
    }

    fn end(&mut self, out: &mut VecDeque<Delta>) -> Result<(), Error> {
        self.flush(out);
        self.close(out)?;
        if !self.details.is_empty() {
            out.push_back(Delta::ReasoningDetails(std::mem::take(&mut self.details)));
        }
        out.push_back(Delta::Finish(self.finish.take().unwrap_or(Finish::Stop)));
        Ok(())
    }
}
