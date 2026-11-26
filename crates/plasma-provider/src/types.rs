use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::provider::Price;

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRequest {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub max_tokens: Option<u32>,
    pub effort: Option<Effort>,
    /// A thinking token budget, for Anthropic models without adaptive
    /// thinking.
    pub budget: Option<u32>,
    /// Server-side clearing of old tool results, sent only by the Anthropic
    /// wire; the caller clears history itself for the others.
    pub clear: Option<Clear>,
    pub fast: bool,
}

/// How an OpenAI-compatible chat provider spells its reasoning and output cap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    /// `reasoning_effort: <label>`.
    #[default]
    Default,
    /// `reasoning: { effort: <label> }`.
    Openrouter,
    /// `thinking: { type: enabled | disabled }` with `reasoning_effort`.
    Deepseek,
    /// First-party Chat Completions: `reasoning_effort` and `max_completion_tokens`.
    Openai,
}

impl Style {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Openrouter => "openrouter",
            Self::Deepseek => "deepseek",
            Self::Openai => "openai",
        }
    }
}

/// Keep the newest `keep` tool results and clear older ones once `batch`
/// more have accumulated. Results of `exclude` tools are never cleared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clear {
    pub keep: u32,
    pub batch: u32,
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

/// Tool results travel in `User` messages; wires that need a separate tool
/// role split them out.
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
    ToolCall {
        id: String,
        name: String,
        input: Value,
        /// What a chat provider attached to the call, sent back as it came:
        /// Gemini's `extra_content` with the call's `thought_signature`.
        extra: Option<Value>,
    },
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
    /// An Anthropic `redacted_thinking` block's opaque `data`.
    Redacted(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

/// A reasoning effort label as one provider names it (`low`, `xhigh`, `none`,
/// or a value plasma has never seen). `off` is read as `none`.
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

    /// Position on the usual ladder, for clamping a label a model does not
    /// list; unknown labels have none.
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

/// `idx` is the tool call's ordinal within one response, starting at 0, on
/// every wire. A `Signature` arrives whole and closes the reasoning block
/// before it; later `Reasoning` starts a new block.
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Text(String),
    Reasoning(String),
    Signature(String),
    Redacted(String),
    ToolStart { idx: u32, id: String, name: String },
    ToolArgs { idx: u32, fragment: String },
    ToolExtra { idx: u32, extra: Value },
    ToolEnd { idx: u32 },
    Usage(Usage),
    Finish(Finish),
}

/// `input` excludes cached tokens on every wire; `reasoning` is a subset of
/// `output`. A wire may send usage more than once, each a running total: the
/// Anthropic wire sends input and cache counts when the message starts, the
/// OpenAI wires only at the end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
}

impl Usage {
    pub fn cost(&self, p: &Price) -> f64 {
        let m = |n: u64, per: f64| n as f64 * per / 1_000_000.0;
        m(self.input, p.input)
            + m(self.output, p.output)
            + m(self.cache_read, p.cache_read)
            + m(self.cache_write, p.cache_write)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finish {
    Stop,
    Length,
    ToolUse,
    Other(String),
}
