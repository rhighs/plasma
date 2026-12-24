use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::{emit, json, obj, text};
use crate::error::Error;
use crate::sse::Frame;
use crate::types::{Delta, Finish, ModelRequest, Part, Role, Usage};

const SKIP_THOUGHT_SIGNATURE: &str = "skip_thought_signature_validator";

fn model_slug(model: &str) -> String {
    model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase()
}

fn major_gemini_version(slug: &str) -> Option<u32> {
    let rest = slug
        .strip_prefix("gemini-live-")
        .or_else(|| slug.strip_prefix("gemini-"))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn omits_call_ids(model: &str) -> bool {
    let slug = model_slug(model);
    matches!(slug.as_str(), "gemini-pro" | "gemini-pro-vision")
        || major_gemini_version(&slug).is_some_and(|v| v < 3)
}

fn needs_thought_signature_fallback(model: &str) -> bool {
    let slug = model_slug(model);
    if !slug.starts_with("gemini-") {
        return false;
    }
    if matches!(slug.as_str(), "gemini-pro" | "gemini-pro-vision")
        || slug.starts_with("gemini-robotics-er-1.5")
        || major_gemini_version(&slug).is_some_and(|v| v < 3)
    {
        return false;
    }
    true
}

pub(super) fn extract_thought_signature(extra: Option<&Value>) -> Option<&str> {
    let extra = extra?;
    extra
        .pointer("/google/thought_signature")
        .or_else(|| extra.pointer("/google/thoughtSignature"))
        .or_else(|| extra.get("thoughtSignature"))
        .or_else(|| extra.get("thought_signature"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

pub(super) fn body(req: &ModelRequest) -> Value {
    let omit_ids = omits_call_ids(&req.model);
    let sig_fallback = needs_thought_signature_fallback(&req.model);
    let mut contents: Vec<Value> = Vec::new();
    let mut call_names: HashMap<&str, &str> = HashMap::new();

    for m in &req.messages {
        match m.role {
            Role::User => {
                let mut responses: Vec<Value> = Vec::new();
                let mut texts: Vec<Value> = Vec::new();
                for p in &m.parts {
                    match p {
                        Part::ToolResult {
                            id,
                            output,
                            is_error,
                        } => {
                            let name = call_names
                                .get(id.as_str())
                                .copied()
                                .filter(|n| !n.is_empty())
                                .unwrap_or(if id.is_empty() { "tool" } else { id.as_str() });
                            let response = if *is_error {
                                json!({ "error": output })
                            } else {
                                json!({ "output": output })
                            };
                            let mut fr = obj([("name", json!(name)), ("response", response)]);
                            if !omit_ids && !id.is_empty() {
                                fr.insert("id".into(), json!(id));
                            }
                            responses.push(json!({ "functionResponse": Value::Object(fr) }));
                        }
                        Part::Text(t) if !t.is_empty() => {
                            texts.push(json!({ "text": t }));
                        }
                        Part::Image { media_type, data } => {
                            responses.push(
                                json!({ "inlineData": { "mimeType": media_type, "data": data } }),
                            );
                        }
                        _ => {}
                    }
                }
                if !responses.is_empty() {
                    push_user_parts(&mut contents, responses, true);
                }
                if !texts.is_empty() {
                    push_user_parts(&mut contents, texts, false);
                }
            }
            Role::Assistant => {
                let mut parts: Vec<Value> = Vec::new();
                let mut has_signed_call = false;
                let mut text_signature: Option<&str> = None;
                for p in &m.parts {
                    match p {
                        Part::Reasoning { text, signature } => {
                            let sig = signature.as_deref().filter(|s| !s.is_empty());
                            if !text.is_empty() {
                                let mut part =
                                    obj([("text", json!(text)), ("thought", json!(true))]);
                                if let Some(s) = sig {
                                    part.insert("thoughtSignature".into(), json!(s));
                                }
                                parts.push(Value::Object(part));
                            } else if let Some(s) = sig {
                                text_signature = Some(s);
                            }
                        }
                        Part::Text(t) if !t.is_empty() => {
                            let mut part = obj([("text", json!(t))]);
                            if let Some(s) = text_signature.take() {
                                part.insert("thoughtSignature".into(), json!(s));
                            }
                            parts.push(Value::Object(part));
                        }
                        Part::ToolCall {
                            id,
                            name,
                            input,
                            extra,
                        } => {
                            call_names.insert(id.as_str(), name.as_str());
                            let mut fc = obj([
                                ("name", json!(name)),
                                (
                                    "args",
                                    if input.is_object() {
                                        input.clone()
                                    } else {
                                        json!({})
                                    },
                                ),
                            ]);
                            if !omit_ids && !id.is_empty() {
                                fc.insert("id".into(), json!(id));
                            }
                            let mut part = obj([("functionCall", Value::Object(fc))]);
                            if let Some(s) = extract_thought_signature(extra.as_ref()) {
                                part.insert("thoughtSignature".into(), json!(s));
                                has_signed_call = true;
                            } else if sig_fallback && !has_signed_call {
                                part.insert(
                                    "thoughtSignature".into(),
                                    json!(SKIP_THOUGHT_SIGNATURE),
                                );
                                has_signed_call = true;
                            }
                            parts.push(Value::Object(part));
                        }
                        _ => {}
                    }
                }
                if let Some(sig) = text_signature
                    && let Some(last_text) = parts.iter_mut().rev().find(|p| {
                        p.get("text").is_some()
                            && p.get("thought").and_then(Value::as_bool) != Some(true)
                            && p.get("thoughtSignature").is_none()
                    })
                {
                    last_text["thoughtSignature"] = json!(sig);
                }
                if !parts.is_empty() {
                    contents.push(json!({ "role": "model", "parts": parts }));
                }
            }
        }
    }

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
                    "parametersJsonSchema": normalize_schema(&t.schema),
                })
            })
            .collect();
        b.insert("tools".into(), json!([{ "functionDeclarations": decls }]));
    }

    let mut generation = Map::new();
    if let Some(n) = req.max_tokens {
        generation.insert("maxOutputTokens".into(), json!(n));
    }
    if let Some(n) = req.budget {
        if n == 0 {
            generation.insert(
                "thinkingConfig".into(),
                json!({ "thinkingBudget": 0, "includeThoughts": false }),
            );
        } else {
            generation.insert(
                "thinkingConfig".into(),
                json!({ "thinkingBudget": n, "includeThoughts": true }),
            );
        }
    } else if let Some(e) = req.effort.as_ref().filter(|e| !e.is_none()) {
        generation.insert(
            "thinkingConfig".into(),
            json!({
                "thinkingLevel": e.as_str().to_ascii_uppercase(),
                "includeThoughts": true,
            }),
        );
    }
    if !generation.is_empty() {
        b.insert("generationConfig".into(), Value::Object(generation));
    }
    Value::Object(b)
}

fn push_user_parts(contents: &mut Vec<Value>, parts: Vec<Value>, is_function_response: bool) {
    if let Some(last) = contents.last_mut()
        && last.get("role").and_then(Value::as_str) == Some("user")
    {
        let last_is_fr = last
            .get("parts")
            .and_then(Value::as_array)
            .is_some_and(|ps| ps.iter().any(|p| p.get("functionResponse").is_some()));
        if last_is_fr == is_function_response
            && let Some(arr) = last.get_mut("parts").and_then(Value::as_array_mut)
        {
            arr.extend(parts);
            return;
        }
    }
    contents.push(json!({ "role": "user", "parts": parts }));
}

const SCHEMA_MAPS: &[&str] = &[
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
    "dependencies",
];

const SCHEMA_VALUES: &[&str] = &["const", "default", "enum", "examples", "dependentRequired"];

pub(super) fn normalize_schema(schema: &Value) -> Value {
    let normalized = normalize_node(&super::portable(schema));
    let Value::Object(mut map) = normalized else {
        return json!({});
    };
    for key in ["$defs", "definitions"] {
        if let Some(Value::Object(defs)) = map.get_mut(key) {
            let rewritten: Map<String, Value> = defs
                .iter()
                .map(|(name, def)| {
                    (
                        name.clone(),
                        cut_loops(def, &format!("#/{key}/{name}"), false),
                    )
                })
                .collect();
            *defs = rewritten;
        }
    }
    match cut_loops(&Value::Object(map), "#", false) {
        Value::Object(out) => Value::Object(out),
        _ => json!({}),
    }
}

fn normalize_node(schema: &Value) -> Value {
    match schema {
        Value::Array(items) => Value::Array(items.iter().map(normalize_node).collect()),
        Value::Object(map) => {
            let properties = map.get("properties").and_then(Value::as_object);
            let mut out = Map::new();
            for (key, value) in map {
                if SCHEMA_VALUES.contains(&key.as_str()) {
                    out.insert(key.clone(), value.clone());
                    continue;
                }
                if SCHEMA_MAPS.contains(&key.as_str())
                    && let Value::Object(entries) = value
                {
                    let mapped = entries
                        .iter()
                        .map(|(k, v)| (k.clone(), normalize_node(v)))
                        .collect();
                    out.insert(key.clone(), Value::Object(mapped));
                    continue;
                }
                if key == "required"
                    && let Some(props) = properties
                    && let Value::Array(req) = value
                {
                    let filtered: Vec<Value> = req
                        .iter()
                        .filter(|v| v.as_str().is_some_and(|name| props.contains_key(name)))
                        .cloned()
                        .collect();
                    out.insert(key.clone(), Value::Array(filtered));
                    continue;
                }
                if key == "exclusiveMinimum"
                    && let Value::Bool(b) = value
                {
                    if *b && let Some(min) = map.get("minimum").filter(|v| v.is_number()) {
                        out.insert(key.clone(), min.clone());
                    }
                    continue;
                }
                if key == "exclusiveMaximum"
                    && let Value::Bool(b) = value
                {
                    if *b && let Some(max) = map.get("maximum").filter(|v| v.is_number()) {
                        out.insert(key.clone(), max.clone());
                    }
                    continue;
                }
                if key == "minimum" && map.get("exclusiveMinimum") == Some(&Value::Bool(true)) {
                    continue;
                }
                if key == "maximum" && map.get("exclusiveMaximum") == Some(&Value::Bool(true)) {
                    continue;
                }
                if key == "items"
                    && let Value::Array(tuple) = value
                {
                    out.insert(
                        "prefixItems".into(),
                        Value::Array(tuple.iter().map(normalize_node).collect()),
                    );
                    continue;
                }
                if key == "additionalItems" && map.get("items").is_some_and(Value::is_array) {
                    out.insert("items".into(), normalize_node(value));
                    continue;
                }
                out.insert(key.clone(), normalize_node(value));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn cut_loops(schema: &Value, target: &str, safe: bool) -> Value {
    match schema {
        Value::Array(items) => {
            Value::Array(items.iter().map(|i| cut_loops(i, target, safe)).collect())
        }
        Value::Object(map) => {
            if map.get("$ref").and_then(Value::as_str) == Some(target) && !safe {
                return json!({});
            }
            let required: HashSet<&str> = map
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let positive_min_items = map
                .get("minItems")
                .and_then(Value::as_f64)
                .is_some_and(|n| n > 0.0);
            let mut out = Map::new();
            for (key, value) in map {
                if SCHEMA_VALUES.contains(&key.as_str()) {
                    out.insert(key.clone(), value.clone());
                } else if key == "items" {
                    out.insert(
                        key.clone(),
                        cut_loops(value, target, safe || !positive_min_items),
                    );
                } else if key == "properties"
                    && let Value::Object(props) = value
                {
                    let mapped = props
                        .iter()
                        .map(|(name, child)| {
                            (
                                name.clone(),
                                cut_loops(child, target, safe || !required.contains(name.as_str())),
                            )
                        })
                        .collect();
                    out.insert(key.clone(), Value::Object(mapped));
                } else if SCHEMA_MAPS.contains(&key.as_str())
                    && let Value::Object(entries) = value
                {
                    let mapped = entries
                        .iter()
                        .map(|(k, child)| (k.clone(), cut_loops(child, target, safe)))
                        .collect();
                    out.insert(key.clone(), Value::Object(mapped));
                } else {
                    out.insert(key.clone(), cut_loops(value, target, safe));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

#[derive(Default)]
pub(crate) struct State {
    next_tool: u32,
    has_tool_calls: bool,
    seen_call_ids: HashSet<String>,
    usage: Option<Usage>,
    finish_reason: Option<String>,
    block_reason: Option<String>,
    reasoning_signature: Option<String>,
    text_signature: Option<String>,
    in_reasoning: bool,
}

fn stream_error(e: &Value) -> Error {
    super::stream_error_with(
        e,
        "status",
        &[],
        &[
            "RESOURCE_EXHAUSTED",
            "UNAVAILABLE",
            "INTERNAL",
            "DEADLINE_EXCEEDED",
            "ABORTED",
        ],
    )
}

#[derive(Default)]
struct ParsedError {
    message: String,
    quota_id: Option<String>,
    quota_allowance: bool,
    quota_limit: Option<i64>,
    retry_delay: Option<Duration>,
}

fn parse_retry_delay(s: &str) -> Option<Duration> {
    let secs = s.trim().strip_suffix('s')?.parse::<f64>().ok()?;
    Duration::try_from_secs_f64(secs).ok()
}

fn parse_error_body(body: &str) -> ParsedError {
    let trimmed = body.trim();
    let plain = |msg: &str| ParsedError {
        message: msg.to_owned(),
        ..ParsedError::default()
    };
    let candidate = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        Some(trimmed)
    } else {
        trimmed
            .lines()
            .find_map(|line| line.strip_prefix("data:"))
            .map(str::trim)
    };
    let Some(parsed) = candidate.and_then(|s| serde_json::from_str::<Value>(s).ok()) else {
        return plain(trimmed);
    };
    let first = match &parsed {
        Value::Array(arr) => arr.first().unwrap_or(&Value::Null),
        other => other,
    };
    let err_obj = &first["error"];
    if let Some(msg) = err_obj.as_str() {
        return plain(msg);
    }
    let Some(msg) = err_obj.get("message").and_then(Value::as_str) else {
        return plain(trimmed);
    };
    let details = err_obj
        .get("details")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let violations = details
        .iter()
        .find_map(|d| {
            d.get("@type")
                .and_then(Value::as_str)
                .filter(|t| t.ends_with("google.rpc.QuotaFailure"))
                .and_then(|_| d.get("violations").and_then(Value::as_array))
        })
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let is_allowance_id = |id: &str| {
        ["Month", "Per30Days", "Week", "PerDay"]
            .iter()
            .any(|k| id.contains(k))
    };
    let chosen = violations
        .iter()
        .find(|v| {
            v.get("quotaId")
                .and_then(Value::as_str)
                .is_some_and(is_allowance_id)
        })
        .or_else(|| violations.first());
    let quota_id = chosen
        .and_then(|v| v.get("quotaId").and_then(Value::as_str))
        .map(str::to_owned);
    let quota_allowance = quota_id.as_deref().is_some_and(is_allowance_id);
    let quota_limit = chosen.and_then(|v| match v.get("quotaValue") {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    });
    let retry_delay = details.iter().find_map(|d| {
        d.get("@type")
            .and_then(Value::as_str)
            .filter(|t| t.ends_with("google.rpc.RetryInfo"))
            .and_then(|_| d.get("retryDelay").and_then(Value::as_str))
            .and_then(parse_retry_delay)
    });
    ParsedError {
        message: msg.to_owned(),
        quota_id,
        quota_allowance,
        quota_limit,
        retry_delay,
    }
}

pub(crate) fn http_error(status: u16, retry_after: Option<Duration>, body: String) -> Error {
    let parsed = parse_error_body(&body);
    if status == 429 && (parsed.quota_allowance || parsed.quota_limit == Some(0)) {
        let id = parsed
            .quota_id
            .map(|id| format!(" ({id})"))
            .unwrap_or_default();
        return Error::PlanLimit(format!(
            "Gemini API key quota exhausted{id}. Wait for it to reset or upgrade the key's plan. {}",
            parsed.message
        ));
    }
    Error::Http {
        status,
        body,
        retry_after: retry_after.or(parsed.retry_delay),
    }
}

fn is_error_finish_reason(reason: &str) -> bool {
    matches!(
        reason,
        "MALFORMED_FUNCTION_CALL"
            | "UNEXPECTED_TOOL_CALL"
            | "TOO_MANY_TOOL_CALLS"
            | "MISSING_THOUGHT_SIGNATURE"
            | "MALFORMED_RESPONSE"
    )
}

impl State {
    fn flush_reasoning_signature(&mut self, out: &mut VecDeque<Delta>) {
        if let Some(sig) = self.reasoning_signature.take() {
            emit(out, &sig, Delta::Signature);
        }
        self.in_reasoning = false;
    }

    fn flush_text_signature(&mut self, out: &mut VecDeque<Delta>) {
        if let Some(sig) = self.text_signature.take() {
            emit(out, &sig, Delta::Signature);
        }
    }

    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        let v = json(&f.data)?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            return Err(stream_error(e));
        }
        if let Some(reason) = v
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
        {
            self.block_reason = Some(reason.to_owned());
        }
        if let Some(u) = v.get("usageMetadata").filter(|u| u.is_object())
            && let Some(prompt) = u.get("promptTokenCount").and_then(Value::as_u64)
        {
            let candidates = u.get("candidatesTokenCount").and_then(Value::as_u64);
            let thoughts = u.get("thoughtsTokenCount").and_then(Value::as_u64);
            let total = u.get("totalTokenCount").and_then(Value::as_u64);
            let output = if candidates.is_some() || thoughts.is_some() {
                Some(
                    candidates
                        .unwrap_or(0)
                        .saturating_add(thoughts.unwrap_or(0)),
                )
            } else {
                total.map(|t| t.saturating_sub(prompt))
            };
            if let Some(output) = output {
                let cached = u
                    .get("cachedContentTokenCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .min(prompt);
                self.usage = Some(Usage {
                    input: prompt - cached,
                    output,
                    cache_read: cached,
                    cache_write: 0,
                    reasoning: thoughts.unwrap_or(0),
                    charge: None,
                });
            }
        }
        let Some(candidate) = v.pointer("/candidates/0") else {
            return Ok(false);
        };
        if let Some(parts) = candidate
            .pointer("/content/parts")
            .and_then(Value::as_array)
        {
            for part in parts {
                let sig = part
                    .get("thoughtSignature")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                if let Some(fc) = part.get("functionCall").filter(|v| v.is_object()) {
                    self.flush_reasoning_signature(out);
                    self.flush_text_signature(out);
                    let name = text(fc, "/name").to_owned();
                    let supplied = fc
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let id = match supplied {
                        Some(id) if self.seen_call_ids.insert(id.to_owned()) => id.to_owned(),
                        _ => loop {
                            let candidate_id = super::next_synthetic_call_id();
                            if self.seen_call_ids.insert(candidate_id.clone()) {
                                break candidate_id;
                            }
                        },
                    };
                    let idx = self.next_tool;
                    self.next_tool = self
                        .next_tool
                        .checked_add(1)
                        .ok_or_else(|| Error::Provider("too many tool calls".into()))?;
                    out.push_back(Delta::ToolStart { idx, id, name });
                    if let Some(sig) = sig {
                        out.push_back(Delta::ToolExtra {
                            idx,
                            extra: json!({ "google": { "thought_signature": sig } }),
                        });
                    }
                    let args = fc
                        .get("args")
                        .filter(|a| !a.is_null())
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    let serialized = args.to_string();
                    if !serialized.is_empty() {
                        out.push_back(Delta::ToolArgs {
                            idx,
                            fragment: serialized,
                        });
                    }
                    out.push_back(Delta::ToolEnd { idx });
                    self.has_tool_calls = true;
                    continue;
                }
                let thought = part.get("thought").and_then(Value::as_bool) == Some(true);
                if let Some(s) = part.get("text").and_then(Value::as_str) {
                    if thought {
                        if let Some(sig) = sig {
                            self.reasoning_signature = Some(sig.to_owned());
                        }
                        if !s.is_empty() {
                            self.flush_text_signature(out);
                            self.in_reasoning = true;
                            emit(out, s, Delta::Reasoning);
                        }
                    } else {
                        if self.in_reasoning {
                            self.flush_reasoning_signature(out);
                        }
                        if let Some(sig) = sig {
                            self.text_signature = Some(sig.to_owned());
                        }
                        emit(out, s, Delta::Text);
                    }
                } else if let Some(sig) = sig {
                    if thought {
                        self.reasoning_signature = Some(sig.to_owned());
                    } else {
                        self.text_signature = Some(sig.to_owned());
                    }
                }
            }
        }
        if let Some(reason) = candidate
            .get("finishReason")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
        {
            if is_error_finish_reason(reason) {
                return Err(Error::Provider(format!("Gemini stopped with {reason}")));
            }
            self.finish_reason = Some(reason.to_owned());
        }
        Ok(false)
    }

    pub fn eof(&mut self, out: &mut VecDeque<Delta>) -> Result<(), Error> {
        self.flush_reasoning_signature(out);
        self.flush_text_signature(out);
        let reason = match (self.finish_reason.take(), self.block_reason.take()) {
            (Some(r), _) => r,
            (None, Some(b)) => b,
            (None, None) => return Err(Error::Truncated),
        };
        if let Some(usage) = self.usage.take() {
            out.push_back(Delta::Usage(usage));
        }
        let finish = match reason.as_str() {
            "STOP" if self.has_tool_calls => Finish::ToolUse,
            "STOP" => Finish::Stop,
            "MAX_TOKENS" => Finish::Length,
            _ => Finish::Other(reason),
        };
        out.push_back(Delta::Finish(finish));
        Ok(())
    }
}
