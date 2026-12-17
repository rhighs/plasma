use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::{emit, json, num, obj, text};
use crate::error::Error;
use crate::sse::Frame;
use crate::types::{Delta, Finish, ModelRequest, Part, Role, Usage};

const SKIP_THOUGHT_SIGNATURE: &str = "skip_thought_signature_validator";
const UPGRADE_URL: &str = "https://ai.dev/ultra";
const GUIDE_URL: &str = "https://ai.dev/connect";
const SIGN_IN_AGAIN: &str = "Run `plasma login google` or `/connect google` to sign in again.";
const MIN_RESET_SECONDS: u64 = 300;

fn thinking_level(effort: &str) -> &str {
    match effort {
        "max" | "ultra" => "xhigh",
        other => other,
    }
}

pub(super) fn body(req: &ModelRequest) -> Value {
    let model = req.model.strip_prefix("models/").unwrap_or(&req.model);
    let mut steps: Vec<Value> = Vec::new();
    let mut call_names: HashMap<&str, &str> = HashMap::new();

    for m in &req.messages {
        match m.role {
            Role::User => {
                let mut pending_texts: Vec<Value> = Vec::new();
                let mut images: Vec<Value> = Vec::new();
                for p in &m.parts {
                    match p {
                        Part::Text(t) if !t.is_empty() => {
                            pending_texts.push(json!({ "type": "text", "text": t }));
                        }
                        Part::ToolResult {
                            id,
                            output,
                            is_error,
                        } => {
                            if !pending_texts.is_empty() {
                                steps.push(json!({
                                    "type": "user_input",
                                    "content": std::mem::take(&mut pending_texts),
                                }));
                            }
                            let name = call_names
                                .get(id.as_str())
                                .copied()
                                .filter(|n| !n.is_empty())
                                .unwrap_or(if id.is_empty() { "tool" } else { id.as_str() });
                            let mut fr = obj([
                                ("type", json!("function_result")),
                                ("call_id", json!(id)),
                                ("name", json!(name)),
                                ("result", json!(output)),
                            ]);
                            if *is_error {
                                fr.insert("is_error".into(), json!(true));
                            }
                            steps.push(Value::Object(fr));
                        }
                        Part::Image { media_type, data } => {
                            images.push(
                                json!({ "type": "image", "data": data, "mime_type": media_type }),
                            );
                        }
                        _ => {}
                    }
                }
                images.append(&mut pending_texts);
                if !images.is_empty() {
                    steps.push(json!({
                        "type": "user_input",
                        "content": images,
                    }));
                }
            }
            Role::Assistant => {
                let mut signed = false;
                for p in &m.parts {
                    match p {
                        Part::Reasoning { text, signature } => {
                            let sig = signature.as_deref().filter(|s| !s.is_empty());
                            let has_summary = !text.trim().is_empty();
                            if sig.is_none() && !has_summary {
                                continue;
                            }
                            signed |= sig.is_some();
                            let mut step = obj([("type", json!("thought"))]);
                            if let Some(s) = sig {
                                step.insert("signature".into(), json!(s));
                            }
                            if has_summary {
                                step.insert(
                                    "summary".into(),
                                    json!([{ "type": "text", "text": text }]),
                                );
                            }
                            steps.push(Value::Object(step));
                        }
                        Part::Text(t) if !t.is_empty() => {
                            let item = json!({ "type": "text", "text": t });
                            if let Some(last) = steps.last_mut().filter(|s| {
                                s.get("type").and_then(Value::as_str) == Some("model_output")
                            }) && let Some(arr) =
                                last.get_mut("content").and_then(Value::as_array_mut)
                            {
                                arr.push(item);
                            } else {
                                steps.push(json!({
                                    "type": "model_output",
                                    "content": [item],
                                }));
                            }
                        }
                        Part::ToolCall {
                            id,
                            name,
                            input,
                            extra,
                        } => {
                            call_names.insert(id.as_str(), name.as_str());
                            if !signed {
                                let sig = super::gemini::extract_thought_signature(extra.as_ref())
                                    .unwrap_or(SKIP_THOUGHT_SIGNATURE);
                                steps.push(json!({
                                    "type": "thought",
                                    "signature": sig,
                                }));
                                signed = true;
                            }
                            let args = if input.is_object() {
                                input.clone()
                            } else {
                                json!({})
                            };
                            steps.push(json!({
                                "type": "function_call",
                                "id": id,
                                "name": name,
                                "arguments": args,
                            }));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    let mut b = obj([
        ("model", json!(model)),
        ("store", json!(false)),
        ("stream", json!(true)),
    ]);
    if let Some(s) = req.system.as_ref().filter(|s| !s.is_empty()) {
        b.insert("system_instruction".into(), json!(s));
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": super::gemini::normalize_schema(&t.schema),
                })
            })
            .collect();
        b.insert("tools".into(), Value::Array(tools));
    }
    let mut generation = Map::new();
    if let Some(e) = req.effort.as_ref().filter(|e| !e.is_none()) {
        generation.insert("thinking_level".into(), json!(thinking_level(e.as_str())));
        generation.insert("thinking_summaries".into(), json!("auto"));
    }
    if let Some(n) = req.max_tokens {
        generation.insert("max_output_tokens".into(), json!(n));
    }
    if !generation.is_empty() {
        b.insert("generation_config".into(), Value::Object(generation));
    }
    b.insert("input".into(), Value::Array(steps));
    Value::Object(b)
}

enum OpenStep {
    Thought {
        signature: String,
    },
    Text,
    Tool {
        idx: u32,
        initial_args: Option<String>,
        saw_delta: bool,
    },
}

#[derive(Default)]
pub(crate) struct State {
    open: BTreeMap<u64, OpenStep>,
    next_tool: u32,
    has_tool_calls: bool,
    seen_call_ids: HashSet<String>,
}

impl State {
    fn close_step(step: OpenStep, out: &mut VecDeque<Delta>) {
        match step {
            OpenStep::Thought { signature } => {
                emit(out, &signature, Delta::Signature);
            }
            OpenStep::Text => {}
            OpenStep::Tool {
                idx,
                initial_args,
                saw_delta,
            } => {
                if !saw_delta && let Some(fragment) = initial_args.filter(|s| !s.is_empty()) {
                    out.push_back(Delta::ToolArgs { idx, fragment });
                }
                out.push_back(Delta::ToolEnd { idx });
            }
        }
    }

    fn flush_open_thoughts(&mut self, out: &mut VecDeque<Delta>) {
        let thought_indices: Vec<u64> = self
            .open
            .iter()
            .filter_map(|(idx, step)| matches!(step, OpenStep::Thought { .. }).then_some(*idx))
            .collect();
        for idx in thought_indices {
            if let Some(step) = self.open.remove(&idx) {
                Self::close_step(step, out);
            }
        }
    }

    fn alloc_call_id(&mut self, supplied: Option<&str>) -> String {
        match supplied.filter(|s| !s.is_empty()) {
            Some(id) if self.seen_call_ids.insert(id.to_owned()) => id.to_owned(),
            _ => loop {
                let candidate = super::next_synthetic_call_id();
                if self.seen_call_ids.insert(candidate.clone()) {
                    break candidate;
                }
            },
        }
    }

    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        let raw = f.data.trim();
        if raw.is_empty() || raw == "[DONE]" {
            return Ok(false);
        }
        let v = json(raw)?;
        let event_type = text(&v, "/event_type");
        if f.event.as_deref() == Some("error") || event_type == "error" {
            let err_val = v.get("error").unwrap_or(&v);
            return Err(stream_error(err_val));
        }
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            return Err(stream_error(e));
        }
        match event_type {
            "step.start" => {
                let index = num(&v, "/index");
                if let Some(prev) = self.open.remove(&index) {
                    Self::close_step(prev, out);
                }
                let step = &v["step"];
                match text(step, "/type") {
                    "thought" => {
                        let signature = text(step, "/signature").to_owned();
                        if let Some(summary) = step.get("summary").and_then(Value::as_array) {
                            for item in summary {
                                if text(item, "/type") == "text" {
                                    emit(out, text(item, "/text"), Delta::Reasoning);
                                }
                            }
                        }
                        self.open.insert(index, OpenStep::Thought { signature });
                    }
                    "model_output" => {
                        self.flush_open_thoughts(out);
                        if let Some(content) = step.get("content").and_then(Value::as_array) {
                            for item in content {
                                if text(item, "/type") == "text" {
                                    emit(out, text(item, "/text"), Delta::Text);
                                }
                            }
                        }
                        self.open.insert(index, OpenStep::Text);
                    }
                    "function_call" => {
                        self.flush_open_thoughts(out);
                        let id = self.alloc_call_id(step.get("id").and_then(Value::as_str));
                        let name = text(step, "/name").to_owned();
                        let idx = self.next_tool;
                        self.next_tool = self
                            .next_tool
                            .checked_add(1)
                            .ok_or_else(|| Error::Provider("too many tool calls".into()))?;
                        out.push_back(Delta::ToolStart { idx, id, name });
                        let initial_args = match step.get("arguments") {
                            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                            Some(Value::Object(m)) if !m.is_empty() => {
                                Some(Value::Object(m.clone()).to_string())
                            }
                            _ => None,
                        };
                        self.has_tool_calls = true;
                        self.open.insert(
                            index,
                            OpenStep::Tool {
                                idx,
                                initial_args,
                                saw_delta: false,
                            },
                        );
                    }
                    _ => {}
                }
            }
            "step.delta" => {
                let index = num(&v, "/index");
                let delta = &v["delta"];
                match (self.open.get_mut(&index), text(delta, "/type")) {
                    (Some(OpenStep::Text), "text") => {
                        emit(out, text(delta, "/text"), Delta::Text);
                    }
                    (Some(OpenStep::Thought { .. }), "thought_summary") => {
                        let summary_text = delta
                            .pointer("/content")
                            .filter(|c| text(c, "/type") == "text")
                            .and_then(|c| c.get("text"))
                            .or_else(|| delta.get("text"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        emit(out, summary_text, Delta::Reasoning);
                    }
                    (Some(OpenStep::Thought { signature }), "thought_signature") => {
                        signature.push_str(text(delta, "/signature"));
                    }
                    (Some(OpenStep::Tool { idx, saw_delta, .. }), "arguments_delta") => {
                        let fragment = text(delta, "/arguments");
                        if !fragment.is_empty() {
                            *saw_delta = true;
                            out.push_back(Delta::ToolArgs {
                                idx: *idx,
                                fragment: fragment.to_owned(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            "step.stop" => {
                let index = num(&v, "/index");
                if let Some(step) = self.open.remove(&index) {
                    Self::close_step(step, out);
                }
            }
            "interaction.completed" => {
                while let Some((_, step)) = self.open.pop_first() {
                    Self::close_step(step, out);
                }
                let interaction = &v["interaction"];
                if let Some(u) = interaction.get("usage").filter(|u| u.is_object()) {
                    let total_in = num(u, "/total_input_tokens");
                    let total_out = num(u, "/total_output_tokens");
                    let cached = num(u, "/total_cached_tokens").min(total_in);
                    let thought = num(u, "/total_thought_tokens");
                    out.push_back(Delta::Usage(Usage {
                        input: total_in - cached,
                        output: total_out.saturating_add(thought),
                        cache_read: cached,
                        cache_write: 0,
                        reasoning: thought,
                    }));
                }
                let status = text(interaction, "/status");
                let finish = match status {
                    "requires_action" => Finish::ToolUse,
                    "completed" if self.has_tool_calls => Finish::ToolUse,
                    "completed" => Finish::Stop,
                    "incomplete" => Finish::Length,
                    other => {
                        return Err(Error::Provider(format!(
                            "Google interaction ended with status {other}"
                        )));
                    }
                };
                out.push_back(Delta::Finish(finish));
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}

fn stream_error(e: &Value) -> Error {
    super::stream_error_with(
        e,
        "status",
        &["rate_limit_exceeded", "server_error"],
        &[
            "RESOURCE_EXHAUSTED",
            "UNAVAILABLE",
            "INTERNAL",
            "DEADLINE_EXCEEDED",
            "ABORTED",
            "rate_limit_error",
            "overloaded_error",
            "server_error",
        ],
    )
}

pub(crate) struct ParsedError {
    pub(crate) message: String,
    reason: Option<String>,
    pub(crate) quota_id: Option<String>,
    pub(crate) quota_allowance: bool,
    pub(crate) quota_limit: Option<i64>,
    pub(crate) retry_delay: Option<Duration>,
}

fn parse_retry_delay(s: &str) -> Option<Duration> {
    let secs = s.trim().strip_suffix('s')?.parse::<f64>().ok()?;
    Duration::try_from_secs_f64(secs).ok()
}

pub(crate) fn parse_error_body(body: &str) -> ParsedError {
    let trimmed = body.trim();
    let candidate = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        Some(trimmed)
    } else {
        trimmed
            .lines()
            .find_map(|line| line.strip_prefix("data:"))
            .map(str::trim)
    };
    let Some(parsed) = candidate.and_then(|s| serde_json::from_str::<Value>(s).ok()) else {
        return ParsedError {
            message: trimmed.to_owned(),
            reason: None,
            quota_id: None,
            quota_allowance: false,
            quota_limit: None,
            retry_delay: None,
        };
    };
    let first = match &parsed {
        Value::Array(arr) => arr.first().unwrap_or(&Value::Null),
        other => other,
    };
    let err_obj = &first["error"];
    if let Some(msg) = err_obj.as_str() {
        return ParsedError {
            message: msg.to_owned(),
            reason: None,
            quota_id: None,
            quota_allowance: false,
            quota_limit: None,
            retry_delay: None,
        };
    }
    let Some(msg) = err_obj.get("message").and_then(Value::as_str) else {
        return ParsedError {
            message: trimmed.to_owned(),
            reason: None,
            quota_id: None,
            quota_allowance: false,
            quota_limit: None,
            retry_delay: None,
        };
    };
    let details = err_obj
        .get("details")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let reason = details.iter().find_map(|d| {
        d.get("@type")
            .and_then(Value::as_str)
            .filter(|t| t.ends_with("google.rpc.ErrorInfo"))
            .and_then(|_| d.get("reason").and_then(Value::as_str))
            .map(str::to_owned)
    });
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
        reason,
        quota_id,
        quota_allowance,
        quota_limit,
        retry_delay,
    }
}

fn is_allowance_message(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    (lower.contains("reached your monthly") || lower.contains("reached today's"))
        && (lower.contains("allowance") || lower.contains("limit"))
}

fn sanitized_period_limit(msg: &str) -> Option<Option<u64>> {
    let lower = msg.to_ascii_lowercase();
    if !lower.contains("rate limit exceeded") {
        return None;
    }
    let idx = lower.find(" (").or_else(|| lower.find('('))?;
    let inside = &lower[idx + 1..];
    let has_period = [
        "tokens per month)",
        "tokens per day)",
        "requests per month)",
        "requests per day)",
        "usage per month)",
        "usage per day)",
        "allowance per month)",
        "allowance per day)",
    ]
    .iter()
    .any(|suffix| inside.contains(suffix));
    if !has_period {
        return None;
    }
    let limit = inside.strip_prefix("limit: ").and_then(|rest| {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty())
            .then(|| digits.parse::<u64>().ok())
            .flatten()
    });
    Some(limit)
}

fn not_on_plan(model: &str) -> String {
    let id = model.strip_prefix("models/").unwrap_or(model);
    format!("{id} is not available on the Google AI Ultra plan. Choose another model.")
}

pub(crate) fn classify_http_error(
    status: u16,
    retry_after: Option<Duration>,
    body: &str,
    model: &str,
) -> String {
    let parsed = parse_error_body(body);
    let join = |hint: Option<String>| -> String {
        match (parsed.message.is_empty(), hint) {
            (true, Some(h)) => h,
            (false, Some(h)) => format!("{} {h}", parsed.message),
            (_, None) => parsed.message.clone(),
        }
    };
    if status == 429 {
        let wait_secs = retry_after.map(|d| d.as_secs());
        let allowance_msg = is_allowance_message(&parsed.message);
        let sanitized = sanitized_period_limit(&parsed.message);
        let upgrade_only = parsed.message.contains("Please upgrade your tier")
            && !parsed.message.contains("Please retry in")
            && wait_secs.is_none();
        if sanitized == Some(Some(0))
            || (!allowance_msg && (parsed.quota_limit == Some(0) || upgrade_only))
        {
            return join(Some(not_on_plan(model)));
        }
        let reset_secs = wait_secs.filter(|&s| s >= MIN_RESET_SECONDS);
        if allowance_msg || sanitized.is_some() || parsed.quota_allowance || reset_secs.is_some() {
            let hint = if allowance_msg {
                match reset_secs {
                    Some(s) => format!(
                        "Resets in {}. Learn more: {GUIDE_URL}",
                        crate::error::reset_in(s)
                    ),
                    None => format!("Learn more: {GUIDE_URL}"),
                }
            } else {
                let reset = reset_secs
                    .map(|s| format!(" (resets in {})", crate::error::reset_in(s)))
                    .unwrap_or_default();
                format!(
                    "Monthly Google AI Ultra allowance reached{reset}. Use a Gemini API key until then. Learn more: {GUIDE_URL}"
                )
            };
            return join(Some(hint));
        }
        return join(None);
    }
    let lower = parsed.message.to_ascii_lowercase();
    let hint = if status == 400
        && (lower.contains("not supported for per-user quota")
            || lower.contains("isn't supported for this request")
            || lower.contains("aren't supported for this request"))
    {
        Some(not_on_plan(model))
    } else if status == 401
        || (status == 403
            && (parsed.reason.as_deref() == Some("ACCESS_TOKEN_SCOPE_INSUFFICIENT")
                || lower.contains("insufficient authentication scopes")))
    {
        Some(SIGN_IN_AGAIN.to_owned())
    } else if status == 403
        && (parsed.reason.as_deref() == Some("SERVICE_DISABLED")
            || lower.contains("oauth client is not authorized"))
    {
        Some(
            "The configured Google OAuth client is not authorized for the Google AI Ultra plan."
                .to_owned(),
        )
    } else if matches!(status, 402 | 403) {
        Some(format!(
            "Your Google account does not have an eligible Google AI Ultra plan. Upgrade at {UPGRADE_URL}, or use a Gemini API key."
        ))
    } else {
        None
    };
    join(hint)
}

pub(crate) fn is_non_retryable_quota_body(body: &str) -> bool {
    body.contains("insufficient_quota")
        || body.contains("Monthly Google AI Ultra allowance reached")
        || body.contains("is not available on the Google AI Ultra plan")
        || is_allowance_message(body)
}
