use serde::Deserialize;
use serde_json::Value;

use crate::cell::Price;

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
    },
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Max,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Max => "max",
        }
    }
}

impl std::str::FromStr for Effort {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "max" => Ok(Self::Max),
            _ => Err(format!(
                "unknown effort `{s}`: use low, medium, high or max"
            )),
        }
    }
}

/// `idx` is the tool call's ordinal within one response, starting at 0, on
/// every wire.
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Text(String),
    Reasoning(String),
    Signature(String),
    ToolStart { idx: u32, id: String, name: String },
    ToolArgs { idx: u32, fragment: String },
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
