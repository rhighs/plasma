use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wire {
    Anthropic,
    OpenaiChat,
    OpenaiResponses,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    None,
    /// `header` overrides the wire's default (`x-api-key` or bearer).
    Key {
        env: String,
        header: Option<String>,
    },
    Subscription(Subscription),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subscription {
    Claude,
    ChatGpt,
}

/// USD per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    #[serde(default)]
    pub input: f64,
    #[serde(default)]
    pub output: f64,
    #[serde(default)]
    pub cache_read: f64,
    #[serde(default)]
    pub cache_write: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    pub price: Option<Price>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub name: String,
    pub wire: Wire,
    pub base_url: String,
    pub auth: Auth,
    pub headers: Vec<(String, String)>,
    pub models: Vec<Model>,
}

/// A credential. `Debug` never prints it.
#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    pub(crate) secret: String,
    pub(crate) account: Option<String>,
}

impl Key {
    pub fn new(s: impl Into<String>) -> Self {
        Self {
            secret: s.into(),
            account: None,
        }
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(<redacted>)")
    }
}

impl Cell {
    /// The env var wins; otherwise `<cred_dir>/<cell name>` holds the key.
    /// Subscriptions resolve through `crate::key`.
    pub(crate) fn api_key(&self, cred_dir: &Path) -> Result<Option<Key>, Error> {
        match &self.auth {
            Auth::None | Auth::Subscription(_) => Ok(None),
            Auth::Key { env, .. } => std::env::var(env)
                .ok()
                .or_else(|| std::fs::read_to_string(cred_dir.join(&self.name)).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .map(|s| Some(Key::new(s)))
                .ok_or_else(|| Error::MissingKey {
                    cell: self.name.clone(),
                    env: env.clone(),
                }),
        }
    }

    pub fn price(&self, model: &str) -> Option<Price> {
        self.models
            .iter()
            .find(|m| m.id == model)
            .and_then(|m| m.price)
    }
}

enum By {
    None,
    Env(&'static str),
    Sub(Subscription),
}

struct Preset(&'static str, Wire, &'static str, By);

const PRESETS: &[Preset] = &[
    Preset(
        "claude",
        Wire::Anthropic,
        "https://api.anthropic.com/v1",
        By::Sub(Subscription::Claude),
    ),
    Preset(
        "chatgpt",
        Wire::OpenaiResponses,
        "https://chatgpt.com/backend-api/codex",
        By::Sub(Subscription::ChatGpt),
    ),
    Preset(
        "anthropic",
        Wire::Anthropic,
        "https://api.anthropic.com/v1",
        By::Env("ANTHROPIC_API_KEY"),
    ),
    Preset(
        "openai",
        Wire::OpenaiResponses,
        "https://api.openai.com/v1",
        By::Env("OPENAI_API_KEY"),
    ),
    Preset(
        "openai-compatible",
        Wire::OpenaiChat,
        "http://localhost:8000/v1",
        By::None,
    ),
    Preset(
        "gemini",
        Wire::OpenaiChat,
        "https://generativelanguage.googleapis.com/v1beta/openai",
        By::Env("GEMINI_API_KEY"),
    ),
    Preset(
        "openrouter",
        Wire::OpenaiChat,
        "https://openrouter.ai/api/v1",
        By::Env("OPENROUTER_API_KEY"),
    ),
    Preset(
        "groq",
        Wire::OpenaiChat,
        "https://api.groq.com/openai/v1",
        By::Env("GROQ_API_KEY"),
    ),
    Preset(
        "deepseek",
        Wire::OpenaiChat,
        "https://api.deepseek.com/v1",
        By::Env("DEEPSEEK_API_KEY"),
    ),
    Preset(
        "mistral",
        Wire::OpenaiChat,
        "https://api.mistral.ai/v1",
        By::Env("MISTRAL_API_KEY"),
    ),
    Preset(
        "xai",
        Wire::OpenaiChat,
        "https://api.x.ai/v1",
        By::Env("XAI_API_KEY"),
    ),
    Preset(
        "ollama",
        Wire::OpenaiChat,
        "http://localhost:11434/v1",
        By::None,
    ),
    Preset(
        "lmstudio",
        Wire::OpenaiChat,
        "http://localhost:1234/v1",
        By::None,
    ),
];

pub fn builtins() -> Vec<Cell> {
    PRESETS
        .iter()
        .map(|p| Cell {
            name: p.0.to_owned(),
            wire: p.1,
            base_url: p.2.to_owned(),
            auth: match p.3 {
                By::None => Auth::None,
                By::Env(env) => Auth::Key {
                    env: env.to_owned(),
                    header: None,
                },
                By::Sub(s) => Auth::Subscription(s),
            },
            headers: Vec::new(),
            models: Vec::new(),
        })
        .collect()
}

/// Built-in cells plus every `<dir>/<name>/cell.toml`, sorted by name. An
/// installed cell replaces the built-in of the same name.
pub fn catalog(dir: &Path) -> Result<Vec<Cell>, Error> {
    let mut cells: BTreeMap<String, Cell> = builtins()
        .into_iter()
        .map(|c| (c.name.clone(), c))
        .collect();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(cells.into_values().collect());
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path().join("cell.toml"))
        .filter(|p| p.is_file())
        .collect();
    paths.sort();
    for p in paths {
        let cell = parse_cell(&p)?;
        cells.insert(cell.name.clone(), cell);
    }
    Ok(cells.into_values().collect())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCell {
    kind: String,
    name: Option<String>,
    wire: Wire,
    base_url: String,
    auth: Option<RawAuth>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    models: Vec<Model>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAuth {
    env: String,
    header: Option<String>,
}

/// The cell's name is `name`, else its directory name.
pub fn parse_cell(path: &Path) -> Result<Cell, Error> {
    let fail = |msg: String| Error::Cell {
        path: path.to_owned(),
        msg,
    };
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    let raw: RawCell = toml::from_str(&text).map_err(|e| fail(e.to_string()))?;
    if raw.kind != "provider" {
        return Err(fail(format!("unknown kind `{}`", raw.kind)));
    }
    let name = raw
        .name
        .or_else(|| path.parent()?.file_name()?.to_str().map(str::to_owned))
        .ok_or_else(|| fail("cell has no name".into()))?;
    Ok(Cell {
        name,
        wire: raw.wire,
        base_url: raw.base_url.trim_end_matches('/').to_owned(),
        auth: raw.auth.map_or(Auth::None, |a| Auth::Key {
            env: a.env,
            header: a.header,
        }),
        headers: raw.headers.into_iter().collect(),
        models: raw.models,
    })
}
