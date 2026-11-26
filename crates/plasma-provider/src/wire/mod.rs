mod anthropic;
mod gemini;
mod openai_chat;
mod openai_responses;

use std::borrow::Cow;
use std::collections::VecDeque;

use serde_json::{Map, Value};

use crate::error::Error;
use crate::provider::Wire;
use crate::sse::Frame;
use crate::types::{Delta, ModelRequest, Part, Style};

pub(crate) fn body(w: Wire, style: Style, req: &ModelRequest) -> (Cow<'static, str>, Value) {
    match w {
        Wire::Anthropic => ("/messages".into(), anthropic::body(req)),
        Wire::OpenaiChat => ("/chat/completions".into(), openai_chat::body(req, style)),
        Wire::OpenaiResponses => ("/responses".into(), openai_responses::body(req)),
        Wire::Gemini => (gemini::path(&req.model).into(), gemini::body(req)),
    }
}

pub(crate) enum State {
    Anthropic(anthropic::State),
    Chat(openai_chat::State),
    Responses(openai_responses::State),
    Gemini(gemini::State),
}

impl State {
    pub fn new(w: Wire) -> Self {
        match w {
            Wire::Anthropic => Self::Anthropic(Default::default()),
            Wire::OpenaiChat => Self::Chat(Default::default()),
            Wire::OpenaiResponses => Self::Responses(Default::default()),
            Wire::Gemini => Self::Gemini(Default::default()),
        }
    }

    /// Returns true once the response is finished.
    pub fn frame(&mut self, f: &Frame, out: &mut VecDeque<Delta>) -> Result<bool, Error> {
        match self {
            Self::Anthropic(s) => s.frame(f, out),
            Self::Chat(s) => s.frame(f, out),
            Self::Responses(s) => s.frame(f, out),
            Self::Gemini(s) => s.frame(f, out),
        }
    }

    pub fn eof(&mut self, out: &mut VecDeque<Delta>) -> Result<(), Error> {
        match self {
            Self::Chat(s) => s.eof(out),
            Self::Gemini(s) => s.eof(out),
            Self::Anthropic(_) | Self::Responses(_) => Err(Error::Truncated),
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

/// A tool schema OpenAI accepts: its validator rejects regex lookaround, so a
/// `pattern` using one is dropped rather than failing every request.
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
