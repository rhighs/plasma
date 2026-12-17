mod anthropic;
pub(crate) mod gemini;
pub(crate) mod google_interactions;
mod openai_chat;
mod openai_responses;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::error::{Error, retryable_status};
use crate::provider::Wire;
use crate::sse::Frame;
use crate::types::{Delta, ModelRequest, Part, Style};

pub(crate) fn body(w: Wire, style: Style, req: &ModelRequest) -> (Cow<'static, str>, Value) {
    match w {
        Wire::Anthropic => ("/messages".into(), anthropic::body(req)),
        Wire::Gemini => (
            format!(
                "/models/{}:streamGenerateContent",
                req.model.strip_prefix("models/").unwrap_or(&req.model)
            )
            .into(),
            gemini::body(req),
        ),
        Wire::GoogleInteractions => (
            "/interactions:createPerUserQuota".into(),
            google_interactions::body(req),
        ),
        Wire::OpenaiChat => ("/chat/completions".into(), openai_chat::body(req, style)),
        Wire::OpenaiResponses => ("/responses".into(), openai_responses::body(req)),
    }
}

pub(crate) enum State {
    Anthropic(anthropic::State),
    Gemini(gemini::State),
    GoogleInteractions(google_interactions::State),
    Chat(openai_chat::State),
    Responses(openai_responses::State),
}

impl State {
    pub fn new(w: Wire) -> Self {
        match w {
            Wire::Anthropic => Self::Anthropic(Default::default()),
            Wire::Gemini => Self::Gemini(Default::default()),
            Wire::GoogleInteractions => Self::GoogleInteractions(Default::default()),
            Wire::OpenaiChat => Self::Chat(Default::default()),
            Wire::OpenaiResponses => Self::Responses(Default::default()),
        }
    }

    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        match self {
            Self::Anthropic(s) => s.frame(f, out),
            Self::Gemini(s) => s.frame(f, out),
            Self::GoogleInteractions(s) => s.frame(f, out),
            Self::Chat(s) => s.frame(f, out),
            Self::Responses(s) => s.frame(f, out),
        }
    }

    pub fn eof(&mut self, out: &mut VecDeque<Delta>) -> Result<(), Error> {
        match self {
            Self::Chat(s) => s.eof(out),
            Self::Gemini(s) => s.eof(out),
            Self::Anthropic(_) | Self::GoogleInteractions(_) | Self::Responses(_) => {
                Err(Error::Truncated)
            }
        }
    }
}

fn json(data: &str) -> Result<Value, Error> {
    serde_json::from_str(data).map_err(|e| Error::Decode(e.to_string()))
}

fn num(v: &Value, ptr: &str) -> u64 {
    v.pointer(ptr).and_then(Value::as_u64).unwrap_or(0)
}

fn text<'a>(v: &'a Value, ptr: &str) -> &'a str {
    v.pointer(ptr).and_then(Value::as_str).unwrap_or("")
}

fn emit(out: &mut VecDeque<Delta>, s: &str, f: fn(String) -> Delta) {
    if !s.is_empty() {
        out.push_back(f(s.to_owned()));
    }
}

fn joined_text(parts: &[Part]) -> String {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn obj(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn portable(schema: &Value) -> Value {
    match schema {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, v)| {
                    !(k.as_str() == "pattern"
                        && v.as_str().is_some_and(|p| {
                            ["(?=", "(?!", "(?<=", "(?<!"].iter().any(|l| p.contains(l))
                        }))
                })
                .map(|(k, v)| (k.clone(), portable(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(portable).collect()),
        v => v.clone(),
    }
}

pub(crate) fn next_synthetic_call_id() -> String {
    static PREFIX: OnceLock<String> = OnceLock::new();
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let prefix = PREFIX.get_or_init(|| {
        let mut bytes = [0u8; 4];
        if getrandom::fill(&mut bytes).is_err() {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u32);
            bytes = (std::process::id() ^ nanos).to_be_bytes();
        }
        format!(
            "{:02x}{:02x}{:02x}{:02x}",
            bytes[0], bytes[1], bytes[2], bytes[3]
        )
    });
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("call_{prefix}_{seq}")
}

pub(super) fn stream_error_with(
    e: &Value,
    kind_field: &str,
    retryable_codes: &[&str],
    retryable_kinds: &[&str],
) -> Error {
    let msg = e
        .get("message")
        .and_then(Value::as_str)
        .filter(|m| !m.trim().is_empty())
        .map_or_else(|| e.to_string(), str::to_owned);
    let kind = e
        .get(kind_field)
        .and_then(Value::as_str)
        .unwrap_or_default();
    let code = match e.get("code") {
        Some(Value::String(c)) => c.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let detail = [kind, code.as_str()]
        .into_iter()
        .filter(|d| !d.is_empty() && !msg.contains(*d))
        .collect::<Vec<_>>()
        .join(" ");
    let msg = if detail.is_empty() {
        msg
    } else {
        format!("{msg} ({detail})")
    };
    let quota = code == "insufficient_quota"
        || kind == "insufficient_quota"
        || msg.contains("insufficient_quota");
    let busy = !quota
        && (code.parse::<u16>().is_ok_and(retryable_status)
            || retryable_codes.contains(&code.as_str())
            || retryable_kinds.contains(&kind));
    if busy {
        Error::Overloaded(msg)
    } else {
        Error::Provider(msg)
    }
}

pub(super) fn stream_error(e: &Value) -> Error {
    stream_error_with(
        e,
        "type",
        &["rate_limit_exceeded", "server_error"],
        &[
            "rate_limit_error",
            "throttling_error",
            "overloaded_error",
            "api_error",
            "timeout_error",
            "server_error",
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn synthetic_call_ids_are_monotonic_and_prefixed_with_random_hex() {
        let a = next_synthetic_call_id();
        let b = next_synthetic_call_id();
        assert_ne!(a, b);
        let parse = |id: &str| -> (String, u64) {
            let rest = id.strip_prefix("call_").unwrap();
            let (prefix, seq) = rest.split_once('_').unwrap();
            assert_eq!(prefix.len(), 8);
            assert!(prefix.bytes().all(|c| c.is_ascii_hexdigit()));
            (prefix.to_owned(), seq.parse().unwrap())
        };
        let (pa, sa) = parse(&a);
        let (pb, sb) = parse(&b);
        assert_eq!(pa, pb);
        assert!(sb > sa);
    }

    #[test]
    fn shared_stream_error_classifies_openai_and_gemini_payloads() {
        let rate = stream_error(&json!({
            "message": "slow down",
            "type": "rate_limit_error",
            "code": "429"
        }));
        assert!(
            matches!(rate, Error::Overloaded(ref m) if m == "slow down (rate_limit_error 429)")
        );

        let quota = stream_error(&json!({
            "message": "out of credit",
            "type": "rate_limit_error",
            "code": "insufficient_quota"
        }));
        assert!(matches!(quota, Error::Provider(ref m) if m.contains("insufficient_quota")));

        let gemini_busy = stream_error_with(
            &json!({ "message": "try again", "status": "RESOURCE_EXHAUSTED", "code": 429 }),
            "status",
            &[],
            &["RESOURCE_EXHAUSTED", "UNAVAILABLE"],
        );
        assert!(
            matches!(gemini_busy, Error::Overloaded(ref m) if m == "try again (RESOURCE_EXHAUSTED 429)")
        );

        let gemini_bad = stream_error_with(
            &json!({ "message": "   ", "status": "INVALID_ARGUMENT", "code": 400 }),
            "status",
            &[],
            &["RESOURCE_EXHAUSTED"],
        );
        assert!(matches!(gemini_bad, Error::Provider(ref m) if m.contains("INVALID_ARGUMENT")));
    }
}
