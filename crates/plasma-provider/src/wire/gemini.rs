//! The native Gemini API: `models/<id>:streamGenerateContent?alt=sse`.
//! https://ai.google.dev/api/generate-content
//!
//! Gemini signs its thinking with an opaque `thoughtSignature` that must come
//! back on the same part: on a function call it rides in the call's `extra`,
//! on text it closes the reasoning block as a `Signature`. A function call
//! may arrive without an id, so one is minted per response.

use std::collections::{HashMap, VecDeque};

use serde_json::{Map, Value, json};

use super::{emit, json, num, obj, text};
use crate::error::Error;
use crate::sse::Frame;
use crate::types::{Delta, Finish, Message, ModelRequest, Part, Role, Usage};

pub(super) fn path(model: &str) -> String {
    let id = model.strip_prefix("models/").unwrap_or(model);
    format!("/models/{id}:streamGenerateContent?alt=sse")
}

pub(super) fn body(req: &ModelRequest) -> Value {
    // A function response names its function; plasma's results carry only
    // the call id, so the names come from the calls before them.
    let names: HashMap<&str, &str> = req
        .messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter_map(|p| match p {
            Part::ToolCall { id, name, .. } => Some((id.as_str(), name.as_str())),
            _ => None,
        })
        .collect();
    let contents: Vec<Value> = req
        .messages
        .iter()
        .filter_map(|m| content(m, &names))
        .collect();
    let mut b = obj([("contents", Value::Array(contents))]);
    if let Some(s) = req.system.as_ref().filter(|s| !s.is_empty()) {
        b.insert(
            "systemInstruction".into(),
            json!({ "parts": [{ "text": s }] }),
        );
    }
    if !req.tools.is_empty() {
        let decls: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "parametersJsonSchema": t.schema,
                })
            })
            .collect();
        b.insert(
            "tools".into(),
            json!([{ "functionDeclarations": decls }]),
        );
    }
    let mut config = Map::new();
    if let Some(n) = req.max_tokens {
        config.insert("maxOutputTokens".into(), json!(n));
    }
    if let Some(e) = &req.effort {
        config.insert("thinkingConfig".into(), thinking(&req.model, e.as_str()));
    }
    if !config.is_empty() {
        b.insert("generationConfig".into(), Value::Object(config));
    }
    Value::Object(b)
}

/// Gemini 3 takes a named level; 2.5 takes a token budget, where 0 switches
/// thinking off on the models that allow it.
fn thinking(model: &str, effort: &str) -> Value {
    let id = model.rsplit('/').next().unwrap_or(model);
    if effort == "none" {
        return json!({ "thinkingBudget": 0 });
    }
    if id.starts_with("gemini-2") {
        let budget = match effort {
            "minimal" => 512,
            "low" => 1024,
            "medium" => 8192,
            _ => 24_576,
        };
        return json!({ "thinkingBudget": budget, "includeThoughts": true });
    }
    json!({ "thinkingLevel": effort, "includeThoughts": true })
}

fn content(m: &Message, names: &HashMap<&str, &str>) -> Option<Value> {
    let role = match m.role {
        Role::User => "user",
        Role::Assistant => "model",
    };
    let parts: Vec<Value> = m.parts.iter().filter_map(|p| part(p, names)).collect();
    (!parts.is_empty()).then(|| json!({ "role": role, "parts": parts }))
}

fn part(p: &Part, names: &HashMap<&str, &str>) -> Option<Value> {
    Some(match p {
        Part::Text(t) if t.is_empty() => return None,
        Part::Text(t) => json!({ "text": t }),
        // Thought summaries need not come back; a signature must.
        Part::Reasoning { text, signature } => {
            let sig = signature.as_ref()?;
            json!({ "text": text, "thought": true, "thoughtSignature": sig })
        }
        Part::ToolCall {
            id,
            name,
            input,
            extra,
        } => {
            let mut call = json!({ "functionCall": { "name": name, "args": input } });
            if !minted(id) {
                call["functionCall"]["id"] = json!(id);
            }
            if let Some(sig) = extra.as_ref().and_then(|x| x.get("thoughtSignature")) {
                call["thoughtSignature"] = sig.clone();
            }
            call
        }
        Part::ToolResult {
            id,
            output,
            is_error,
        } => {
            let name = names.get(id.as_str()).copied().unwrap_or("tool");
            let key = if *is_error { "error" } else { "output" };
            let mut res = json!({
                "functionResponse": { "name": name, "response": { key: output } }
            });
            if !minted(id) {
                res["functionResponse"]["id"] = json!(id);
            }
            res
        }
        Part::Redacted(_) => return None,
    })
}

const MINTED: &str = "gemini_call_";

fn minted(id: &str) -> bool {
    id.starts_with(MINTED)
}

#[derive(Default)]
pub(crate) struct State {
    next: u32,
    called: bool,
    /// Reasoning was streamed and its signature has not arrived yet.
    thinking: bool,
    usage: Option<Usage>,
}

impl State {
    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        let v = json(&f.data)?;
        if v.get("error").is_some() {
            return Err(super::openai_chat::stream_error(&v["error"]));
        }
        if let Some(u) = v.get("usageMetadata").filter(|u| u.is_object()) {
            let prompt = num(u, "/promptTokenCount");
            let cached = num(u, "/cachedContentTokenCount");
            let thoughts = num(u, "/thoughtsTokenCount");
            self.usage = Some(Usage {
                input: prompt.saturating_sub(cached),
                output: num(u, "/candidatesTokenCount") + thoughts,
                cache_read: cached,
                cache_write: 0,
                reasoning: thoughts,
            });
        }
        let candidate = &v["candidates"][0];
        for p in candidate["content"]["parts"].as_array().into_iter().flatten() {
            self.part(p, out);
        }
        if let Some(reason) = candidate["finishReason"].as_str() {
            if let Some(u) = self.usage.take() {
                out.push_back(Delta::Usage(u));
            }
            out.push_back(Delta::Finish(match reason {
                "STOP" if self.called => Finish::ToolUse,
                "STOP" => Finish::Stop,
                "MAX_TOKENS" => Finish::Length,
                r => Finish::Other(r.to_lowercase()),
            }));
            return Ok(true);
        }
        if let Some(r) = v.pointer("/promptFeedback/blockReason").and_then(Value::as_str) {
            out.push_back(Delta::Finish(Finish::Other(r.to_lowercase())));
            return Ok(true);
        }
        Ok(false)
    }

    fn part(&mut self, p: &Value, out: &mut VecDeque<Delta>) {
        let signature = text(p, "/thoughtSignature");
        if let Some(call) = p.get("functionCall") {
            let idx = self.next;
            self.next += 1;
            self.called = true;
            let id = call["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("{MINTED}{idx}"), str::to_owned);
            out.push_back(Delta::ToolStart {
                idx,
                id,
                name: text(call, "/name").to_owned(),
            });
            let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
            out.push_back(Delta::ToolArgs {
                idx,
                fragment: args.to_string(),
            });
            if !signature.is_empty() {
                out.push_back(Delta::ToolExtra {
                    idx,
                    extra: json!({ "thoughtSignature": signature }),
                });
            }
            out.push_back(Delta::ToolEnd { idx });
            return;
        }
        let body = text(p, "/text");
        if p["thought"].as_bool() == Some(true) {
            emit(out, body, Delta::Reasoning);
            self.thinking |= !body.is_empty();
            if !signature.is_empty() {
                out.push_back(Delta::Signature(signature.to_owned()));
                self.thinking = false;
            }
            return;
        }
        if !signature.is_empty() && self.thinking {
            out.push_back(Delta::Signature(signature.to_owned()));
            self.thinking = false;
        }
        emit(out, body, Delta::Text);
    }

    pub fn eof(&mut self, _out: &mut VecDeque<Delta>) -> Result<(), Error> {
        Err(Error::Truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Effort, Tool};

    fn frame(data: Value) -> Frame {
        Frame {
            event: None,
            data: data.to_string(),
        }
    }

    fn req(messages: Vec<Message>) -> ModelRequest {
        ModelRequest {
            model: "gemini-3-pro-preview".into(),
            system: Some("be brief".into()),
            messages,
            tools: vec![Tool {
                name: "read".into(),
                description: "Read a file".into(),
                schema: json!({ "type": "object" }),
            }],
            max_tokens: Some(1000),
            effort: Some(Effort::HIGH),
            budget: None,
            clear: None,
        }
    }

    #[test]
    fn the_body_maps_roles_tools_results_and_signatures() {
        let b = body(&req(vec![
            Message {
                role: Role::User,
                parts: vec![Part::Text("hi".into())],
            },
            Message {
                role: Role::Assistant,
                parts: vec![Part::ToolCall {
                    id: "gemini_call_0".into(),
                    name: "read".into(),
                    input: json!({ "path": "a.rs" }),
                    extra: Some(json!({ "thoughtSignature": "sig" })),
                }],
            },
            Message {
                role: Role::User,
                parts: vec![Part::ToolResult {
                    id: "gemini_call_0".into(),
                    output: "fn main() {}".into(),
                    is_error: false,
                }],
            },
        ]));
        assert_eq!(b["systemInstruction"]["parts"][0]["text"], "be brief");
        assert_eq!(b["contents"][1]["role"], "model");
        let call = &b["contents"][1]["parts"][0];
        assert_eq!(call["functionCall"]["name"], "read");
        assert_eq!(call["thoughtSignature"], "sig");
        assert!(call["functionCall"].get("id").is_none());
        let res = &b["contents"][2]["parts"][0]["functionResponse"];
        assert_eq!(res["name"], "read");
        assert_eq!(res["response"]["output"], "fn main() {}");
        assert_eq!(
            b["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"]["type"],
            "object"
        );
        assert_eq!(b["generationConfig"]["maxOutputTokens"], 1000);
        assert_eq!(
            b["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            "high"
        );
    }

    #[test]
    fn gemini_2_5_thinks_on_a_budget() {
        assert_eq!(
            thinking("gemini-2.5-flash", "low"),
            json!({ "thinkingBudget": 1024, "includeThoughts": true })
        );
        assert_eq!(thinking("gemini-2.5-flash", "none")["thinkingBudget"], 0);
    }

    #[test]
    fn a_stream_yields_thoughts_text_calls_usage_and_finish() -> Result<(), Error> {
        let mut s = State::default();
        let mut out = VecDeque::new();
        assert!(!s.frame(
            &frame(json!({ "candidates": [{ "content": { "parts": [
                { "text": "planning", "thought": true },
            ]}}]})),
            &mut out,
        )?);
        assert!(!s.frame(
            &frame(json!({ "candidates": [{ "content": { "parts": [
                { "text": "Reading.", "thoughtSignature": "t1" },
                { "functionCall": { "name": "read", "args": { "path": "a" } }, "thoughtSignature": "c1" },
            ]}}]})),
            &mut out,
        )?);
        assert!(s.frame(
            &frame(json!({
                "candidates": [{ "content": { "parts": [] }, "finishReason": "STOP" }],
                "usageMetadata": {
                    "promptTokenCount": 100, "cachedContentTokenCount": 40,
                    "candidatesTokenCount": 10, "thoughtsTokenCount": 5
                }
            })),
            &mut out,
        )?);
        let got: Vec<Delta> = out.into_iter().collect();
        assert_eq!(
            got,
            vec![
                Delta::Reasoning("planning".into()),
                Delta::Signature("t1".into()),
                Delta::Text("Reading.".into()),
                Delta::ToolStart {
                    idx: 0,
                    id: "gemini_call_0".into(),
                    name: "read".into()
                },
                Delta::ToolArgs {
                    idx: 0,
                    fragment: r#"{"path":"a"}"#.into()
                },
                Delta::ToolExtra {
                    idx: 0,
                    extra: json!({ "thoughtSignature": "c1" })
                },
                Delta::ToolEnd { idx: 0 },
                Delta::Usage(Usage {
                    input: 60,
                    output: 15,
                    cache_read: 40,
                    cache_write: 0,
                    reasoning: 5
                }),
                Delta::Finish(Finish::ToolUse),
            ]
        );
        Ok(())
    }

    #[test]
    fn a_stream_cut_before_its_finish_is_truncated() {
        assert!(matches!(
            State::default().eof(&mut VecDeque::new()),
            Err(Error::Truncated)
        ));
    }
}
