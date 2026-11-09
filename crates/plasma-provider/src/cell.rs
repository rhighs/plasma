use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::Error;
use crate::types::{Effort, ModelRequest};

/// The output cap sent to an Anthropic model plasma has no limits for; the
/// wire requires one.
pub(crate) const DEFAULT_OUTPUT: u32 = 32_000;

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

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    pub price: Option<Price>,
    /// Output token cap; sent as the request's `max_tokens`.
    pub max_output: Option<u32>,
    /// Context window in tokens.
    pub context: Option<u32>,
    /// The highest reasoning effort the model takes. Set, it opts the model
    /// into sending effort; without it plasma sends none for unknown models.
    pub effort: Option<Effort>,
}

/// What plasma knows about one model: a cell's `[[models]]` entry, else the
/// built-in table for the cell's wire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spec {
    pub output: Option<u32>,
    pub context: Option<u32>,
    pub effort: Option<Effort>,
    /// Takes `thinking.budget_tokens` instead of adaptive thinking.
    pub budget: bool,
}

struct Known(&'static str, u32, u32, Option<Effort>, bool);

/// Prefix-matched, most specific first. Anthropic: platform.claude.com
/// models overview, effort and thinking pages; OpenAI: the models and
/// reasoning guides.
const ANTHROPIC: &[Known] = &[
    Known("claude-opus-4-5", 64_000, 200_000, Some(Effort::High), true),
    Known("claude-sonnet-4-5", 64_000, 200_000, None, true),
    Known("claude-haiku-4-5", 64_000, 200_000, None, true),
    Known("claude-", 128_000, 1_000_000, Some(Effort::Max), false),
];

const OPENAI: &[Known] = &[
    Known("gpt-6", 128_000, 1_050_000, Some(Effort::Max), false),
    Known("gpt-5", 128_000, 400_000, Some(Effort::High), false),
];

/// A chat-wire cell is often a gateway in front of Claude or OpenAI models
/// and declares no models, so these families take reasoning effort by name,
/// with the vendor prefix of `vendor/model` ids ignored. The cap is `high`:
/// gateways map `reasoning_effort` onto their own scale.
fn gateway_effort(model: &str) -> Option<Effort> {
    let id = model.rsplit('/').next().unwrap_or(model);
    ["claude-", "gpt-5", "gpt-6"]
        .iter()
        .any(|p| id.starts_with(p))
        .then_some(Effort::High)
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
    /// The ChatGPT subscription resolves through `crate::key`.
    pub(crate) fn api_key(&self, cred_dir: &Path) -> Result<Option<Key>, Error> {
        match &self.auth {
            Auth::None | Auth::ChatGpt => Ok(None),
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

    pub fn spec(&self, model: &str) -> Spec {
        let table = match self.wire {
            Wire::Anthropic => ANTHROPIC,
            Wire::OpenaiResponses => OPENAI,
            Wire::OpenaiChat => &[],
        };
        let known = table
            .iter()
            .find(|k| model.starts_with(k.0))
            .map(|k| Spec {
                output: Some(k.1),
                context: Some(k.2),
                effort: k.3,
                budget: k.4,
            })
            .unwrap_or_else(|| Spec {
                effort: (self.wire == Wire::OpenaiChat)
                    .then(|| gateway_effort(model))
                    .flatten(),
                ..Spec::default()
            });
        let Some(m) = self.models.iter().find(|m| m.id == model) else {
            return known;
        };
        Spec {
            output: m.max_output.or(known.output),
            context: m.context.or(known.context),
            effort: m.effort.or(known.effort),
            budget: known.budget,
        }
    }

    /// Sets the output cap and reasoning for `req.model` at `want`, clamped
    /// to what the model takes.
    pub fn tune(&self, req: &mut ModelRequest, want: Effort) {
        let s = self.spec(&req.model);
        req.max_tokens = s
            .output
            .or((self.wire == Wire::Anthropic).then_some(DEFAULT_OUTPUT));
        req.effort = s.effort.map(|top| want.min(top));
        req.budget = s.budget.then_some(match want {
            Effort::Low => 1024,
            Effort::Medium => 4096,
            Effort::High => 16_384,
            Effort::Max => 32_000,
        });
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
    ChatGpt,
}

struct Preset(&'static str, Wire, &'static str, By);

const PRESETS: &[Preset] = &[
    Preset(
        "chatgpt",
        Wire::OpenaiResponses,
        "https://chatgpt.com/backend-api/codex",
        By::ChatGpt,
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
        "opencode-go",
        Wire::OpenaiChat,
        "https://opencode.ai/inference/go/openai/v1",
        By::Env("OPENCODE_API_KEY"),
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
                By::ChatGpt => Auth::ChatGpt,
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

/// Writes `<dir>/<name>/cell.toml` for an OpenAI-compatible provider. With
/// `key`, the cell reads it from `<NAME>_API_KEY` or the credentials file.
pub fn install(dir: &Path, name: &str, base_url: &str, key: bool) -> Result<Cell, Error> {
    let p = dir.join(name).join("cell.toml");
    let fail = |msg: String| Error::Cell {
        path: p.clone(),
        msg,
    };
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(fail(format!(
            "`{name}` must be lowercase letters, digits, - or _"
        )));
    }
    if !(base_url.starts_with("http://") || base_url.starts_with("https://"))
        || base_url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(fail(format!("`{base_url}` is not an http(s) URL")));
    }
    let mut text = format!(
        "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = {}\n",
        toml_str(base_url.trim_end_matches('/'))
    );
    if key {
        let env = format!("{}_API_KEY", name.to_ascii_uppercase().replace('-', "_"));
        text.push_str(&format!("\n[auth]\nenv = {}\n", toml_str(&env)));
    }
    std::fs::create_dir_all(dir.join(name)).map_err(|e| fail(e.to_string()))?;
    std::fs::write(&p, text).map_err(|e| fail(e.to_string()))?;
    parse_cell(&p)
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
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
