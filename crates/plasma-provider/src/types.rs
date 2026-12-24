use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::provider::Price;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clear {
    pub keep: u32,
    pub batch: u32,
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRequest {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub max_tokens: Option<u32>,
    pub effort: Option<Effort>,
    pub budget: Option<u32>,
    pub clear: Option<Clear>,
    pub cache_key: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    #[default]
    Default,
    Openrouter,
    Openai,
    Deepseek,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub role: Role,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Reasoning {
        text: String,
        signature: Option<String>,
    },
    Redacted(String),
    ReasoningDetails(Vec<Value>),
    Phase(String),
    ToolCall {
        id: String,
        name: String,
        input: Value,
        extra: Option<Value>,
    },
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
    Image {
        media_type: String,
        data: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Effort(Cow<'static, str>);

impl Effort {
    pub const LOW: Self = Self(Cow::Borrowed("low"));
    pub const MEDIUM: Self = Self(Cow::Borrowed("medium"));
    pub const HIGH: Self = Self(Cow::Borrowed("high"));
    pub const MAX: Self = Self(Cow::Borrowed("max"));
    pub const NONE: Self = Self(Cow::Borrowed("none"));

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn rank(&self) -> Option<u8> {
        LADDER
            .iter()
            .position(|l| *l == self.as_str())
            .map(|i| i as u8)
    }

    pub fn is_none(&self) -> bool {
        self.as_str() == "none"
    }
}

const LADDER: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

impl Default for Effort {
    fn default() -> Self {
        Self::HIGH
    }
}

impl std::fmt::Display for Effort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for Effort {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let s = s.trim().to_ascii_lowercase();
        let s = if s == "off" { "none".to_owned() } else { s };
        if s.is_empty()
            || s.len() > 32
            || !s
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(format!(
                "`{s}` is not an effort label: use lowercase letters, digits, - or _"
            ));
        }
        Ok(LADDER
            .iter()
            .find(|l| **l == s)
            .map_or_else(|| Self(Cow::Owned(s)), |l| Self(Cow::Borrowed(l))))
    }
}

impl From<Effort> for String {
    fn from(e: Effort) -> Self {
        e.0.into_owned()
    }
}

impl TryFrom<String> for Effort {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Text(String),
    Reasoning(String),
    Signature(String),
    Redacted(String),
    ReasoningDetails(Vec<Value>),
    Phase(String),
    ToolStart { idx: u32, id: String, name: String },
    ToolArgs { idx: u32, fragment: String },
    ToolExtra { idx: u32, extra: Value },
    ToolEnd { idx: u32 },
    Usage(Usage),
    Finish(Finish),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
    pub charge: Option<f64>,
}

impl Usage {
    pub fn cost(&self, p: &Price) -> f64 {
        let m = |n: u64, per: f64| n as f64 * per / 1_000_000.0;
        let prompt = self.input + self.cache_read + self.cache_write;
        let (input, output) = p
            .long
            .filter(|l| prompt > l.above)
            .map_or((1.0, 1.0), |l| (l.input, l.output));
        input
            * (m(self.input, p.input)
                + m(self.cache_read, p.cache_read)
                + m(self.cache_write, p.cache_write))
            + output * m(self.output, p.output)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finish {
    Stop,
    Length,
    ToolUse,
    Other(String),
}

impl Finish {
    pub fn refused(&self) -> bool {
        matches!(
            self,
            Self::Other(r) if matches!(
                r.as_str(),
                "content_filter"
                    | "refusal"
                    | "SAFETY"
                    | "RECITATION"
                    | "PROHIBITED_CONTENT"
                    | "SPII"
                    | "BLOCKLIST"
                    | "IMAGE_SAFETY"
            )
        )
    }

    pub fn overflowed(&self) -> bool {
        matches!(self, Self::Other(r) if r == "model_context_window_exceeded")
    }
}
