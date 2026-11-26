use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::effort::{self, Levels, Source, Think};
use crate::error::Error;
use crate::types::{Effort, ModelRequest, Style};

/// The output cap sent to an Anthropic model plasma has no limits for; the
/// wire requires one.
pub(crate) const DEFAULT_OUTPUT: u32 = 32_000;

/// Providers whose `/responses` answered as missing, by name.
static NO_RESPONSES: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// An OpenAI `gpt-*` or `o1`, `o3`, `o4` model, with or without a gateway
/// prefix such as `openai/`. The open-weight gpt-oss is served on chat.
fn openai_model(model: &str) -> bool {
    let id = model.rsplit('/').next().unwrap_or(model);
    !id.starts_with("gpt-oss")
        && (id.starts_with("gpt-") || ["o1", "o3", "o4"].iter().any(|p| id.starts_with(p)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wire {
    Anthropic,
    OpenaiChat,
    OpenaiResponses,
}

impl Wire {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenaiChat => "openai-chat",
            Self::OpenaiResponses => "openai-responses",
        }
    }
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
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

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    pub price: Option<Price>,
    /// Output token cap; the request field depends on the wire and provider style.
    pub max_output: Option<u32>,
    /// Context window in tokens.
    pub context: Option<u32>,
    /// The highest reasoning effort the model takes, on the usual ladder.
    /// `efforts` says exactly which.
    pub effort: Option<Effort>,
    /// Every reasoning effort the model takes, lowest to highest, as the
    /// provider spells them. Overrides what the provider reports.
    pub efforts: Option<Vec<Effort>>,
    /// The effort the model uses when none is sent.
    pub default: Option<Effort>,
    /// The model cannot switch reasoning off.
    #[serde(default)]
    pub mandatory: bool,
    /// `false` says the model takes no reasoning effort.
    pub reasoning: Option<bool>,
    /// How an Anthropic-wire model thinks: `adaptive`, `budget` or `both`.
    pub thinking: Option<Think>,
    /// Sends this model over the other OpenAI wire than the provider's, for a
    /// gateway that serves it better there.
    pub wire: Option<Wire>,
}

impl Model {
    /// What the provider file says about this model's reasoning, if anything.
    fn declared(&self) -> Option<Levels> {
        let think = self.thinking.or_else(|| effort::family(&self.id)?.think);
        let efforts = match (&self.efforts, &self.effort, self.reasoning) {
            (_, _, Some(false)) => Vec::new(),
            (Some(list), _, _) => list.clone(),
            (None, Some(top), _) => ladder(top),
            (None, None, _) => return None,
        };
        Some(Levels {
            default: self.default.clone().filter(|d| efforts.contains(d)),
            efforts,
            mandatory: self.mandatory,
            think,
            source: Source::Config,
        })
    }
}

/// `low`, `medium`, `high` and then `top` itself, for a provider that names only
/// the highest effort its model takes.
fn ladder(top: &Effort) -> Vec<Effort> {
    let mut out: Vec<Effort> = [Effort::LOW, Effort::MEDIUM, Effort::HIGH]
        .into_iter()
        .filter(|e| e.rank() < top.rank())
        .collect();
    out.push(top.clone());
    out
}

/// What plasma knows about one model: a provider's `[[models]]` entry, what the
/// provider reports, else the built-in table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spec {
    pub output: Option<u32>,
    pub context: Option<u32>,
    pub levels: Levels,
}

struct Known(&'static str, u32, u32);

/// Prefix-matched, most specific first. Anthropic: platform.claude.com
/// models overview; OpenAI: developers.openai.com/api/docs/models, read
/// 2026-11-21. Reasoning levels are in `effort::FAMILIES`.
const ANTHROPIC: &[Known] = &[
    Known("claude-opus-4-5", 64_000, 200_000),
    Known("claude-sonnet-4-5", 64_000, 200_000),
    Known("claude-haiku-4-5", 64_000, 200_000),
    Known("claude-sonnet-4-2025", 64_000, 200_000),
    Known("claude-sonnet-4-0", 64_000, 200_000),
    Known("claude-opus-4-2025", 32_000, 200_000),
    Known("claude-opus-4-0", 32_000, 200_000),
    Known("claude-opus-4-1", 32_000, 200_000),
    Known("claude-3-7-sonnet", 64_000, 200_000),
    Known("claude-3-5-sonnet", 8_192, 200_000),
    Known("claude-3-5-haiku", 8_192, 200_000),
    Known("claude-3-opus", 4_096, 200_000),
    Known("claude-3-sonnet", 4_096, 200_000),
    Known("claude-3-haiku", 4_096, 200_000),
    Known("claude-", 128_000, 1_000_000),
];

const OPENAI: &[Known] = &[
    Known("gpt-5-chat-latest", 16_384, 128_000),
    Known("gpt-5.1-chat-latest", 16_384, 128_000),
    Known("gpt-5.2-chat-latest", 16_384, 128_000),
    Known("gpt-5.3-chat-latest", 16_384, 128_000),
    Known("gpt-6", 128_000, 1_050_000),
    Known("gpt-5.4-mini", 128_000, 400_000),
    Known("gpt-5.4-nano", 128_000, 400_000),
    Known("gpt-5.4", 128_000, 1_050_000),
    Known("gpt-5.5", 128_000, 1_050_000),
    Known("gpt-5.6", 128_000, 1_050_000),
    Known("gpt-5", 128_000, 400_000),
];

/// Where plasma learns reasoning levels not declared in the provider's config.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Discovery {
    /// The provider's own model list, and a LiteLLM gateway's `/model/info`
    /// for a provider on a host plasma does not know.
    #[default]
    Auto,
    /// Always read `/model/info` too.
    Litellm,
    /// Only the provider file and the built-in table.
    None,
}

impl Discovery {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Litellm => "litellm",
            Self::None => "none",
        }
    }
}

/// How a provider discovers and sends reasoning options, plus its chat wire style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reasoning {
    pub style: Style,
    pub discovery: Discovery,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    pub name: String,
    pub wire: Wire,
    pub base_url: String,
    pub auth: Auth,
    pub headers: Vec<(String, String)>,
    pub models: Vec<Model>,
    pub reasoning: Reasoning,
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

impl Provider {
    /// A non-empty env var wins; otherwise `<cred_dir>/<provider name>` holds the
    /// key. The ChatGPT subscription resolves through `crate::key`.
    pub(crate) fn api_key(&self, cred_dir: &Path) -> Result<Option<Key>, Error> {
        let secret = |s: String| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
        match &self.auth {
            Auth::None | Auth::ChatGpt => Ok(None),
            Auth::Key { env, .. } => std::env::var(env)
                .ok()
                .and_then(secret)
                .or_else(|| {
                    std::fs::read_to_string(cred_dir.join(&self.name))
                        .ok()
                        .and_then(secret)
                })
                .map(|s| Some(Key::new(s)))
                .ok_or_else(|| Error::MissingKey {
                    provider: self.name.clone(),
                    env: env.clone(),
                }),
        }
    }

    /// The wire `model` goes over: its own `wire`, else `/responses` for an
    /// OpenAI model on a plain chat provider, else the provider's.
    pub fn wire_of(&self, model: &str) -> Wire {
        match self
            .models
            .iter()
            .find(|m| m.id == model)
            .and_then(|m| m.wire)
        {
            Some(w) => w,
            None if self.defaults_to_responses(model) => Wire::OpenaiResponses,
            None => self.wire,
        }
    }

    /// Whether `model` takes `/responses` only because it is an OpenAI model
    /// on a chat provider that has not turned out to lack the endpoint. Not for
    /// Openrouter or Deepseek providers, nor a model with its own `wire`.
    pub(crate) fn defaults_to_responses(&self, model: &str) -> bool {
        self.wire == Wire::OpenaiChat
            && matches!(self.reasoning.style, Style::Default | Style::Openai)
            && !self
                .models
                .iter()
                .any(|m| m.id == model && m.wire.is_some())
            && openai_model(model)
            && !NO_RESPONSES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&self.name)
    }

    /// Sends this provider's models to chat for the rest of the process.
    pub(crate) fn lacks_responses(&self) {
        NO_RESPONSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(self.name.clone());
    }

    pub fn spec(&self, model: &str) -> Spec {
        let table = match self.wire_of(model) {
            Wire::Anthropic | Wire::OpenaiChat => ANTHROPIC,
            Wire::OpenaiResponses => OPENAI,
        };
        let id = model.rsplit('/').next().unwrap_or(model);
        let known = table.iter().find(|k| id.starts_with(k.0));
        let m = self.models.iter().find(|m| m.id == model);
        let (context, output) = effort::limits(self, model);
        Spec {
            output: m
                .and_then(|m| m.max_output)
                .or(output)
                .or(known.map(|k| k.1)),
            context: m.and_then(|m| m.context).or(context).or(known.map(|k| k.2)),
            levels: self.levels(model),
        }
    }

    /// The reasoning levels of `model`: the provider file, else what the provider
    /// reported, else the built-in table; a model in none of them takes none.
    pub fn levels(&self, model: &str) -> Levels {
        self.models
            .iter()
            .find(|m| m.id == model)
            .and_then(Model::declared)
            .or_else(|| effort::reported(self, model))
            .or_else(|| effort::family(model).map(|l| self.capped(model, l)))
            .unwrap_or_else(|| Levels::none(Source::Table))
    }

    /// A chat-wire provider is often a gateway that maps `reasoning_effort` onto
    /// its own scale, so the built-in levels of Claude and GPT models stop at
    /// `high` there until the gateway reports its own, also when a GPT model
    /// goes to its `/responses` by default.
    fn capped(&self, model: &str, mut l: Levels) -> Levels {
        let id = model.rsplit('/').next().unwrap_or(model);
        if (self.wire_of(model) == Wire::OpenaiChat || self.defaults_to_responses(model))
            && (id.starts_with("claude-") || id.starts_with("gpt-"))
        {
            let top = Effort::HIGH.rank();
            l.efforts.retain(|e| e.rank() <= top);
            l.default = l.default.filter(|d| l.efforts.contains(d));
        }
        l
    }

    /// How long the provider keeps a cached prompt prefix alive between
    /// requests; only the Anthropic wire has an explicit cache.
    pub fn cache_ttl(&self) -> Option<std::time::Duration> {
        (self.wire == Wire::Anthropic).then_some(std::time::Duration::from_secs(300))
    }

    /// Whether `model` takes the priority service tier: the Responses wire,
    /// and `gpt-*` models on a chat wire, except the open-weight gpt-oss that
    /// other providers serve.
    pub fn takes_fast(&self, model: &str) -> bool {
        match self.wire_of(model) {
            Wire::OpenaiResponses => true,
            Wire::OpenaiChat => {
                let id = model.rsplit('/').next().unwrap_or(model);
                id.starts_with("gpt-") && !id.starts_with("gpt-oss")
            }
            Wire::Anthropic => false,
        }
    }

    /// Sets the output cap and reasoning for `req.model` at `want`, clamped
    /// to what the model takes.
    pub fn tune(&self, req: &mut ModelRequest, want: &Effort) {
        let s = self.spec(&req.model);
        req.max_tokens = s
            .output
            .or((self.wire == Wire::Anthropic).then_some(DEFAULT_OUTPUT));
        let label = s.levels.resolve(want);
        let think = s.levels.think.unwrap_or_default();
        let anthropic = self.wire == Wire::Anthropic;
        req.effort = label
            .clone()
            .filter(|l| !(anthropic && (l.is_none() || think == Think::Budget)));
        req.budget = label
            .as_ref()
            .filter(|_| anthropic && think != Think::Adaptive)
            .and_then(budget);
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

/// The thinking token budget an Anthropic model without adaptive thinking
/// gets for `effort`; none switches thinking off.
fn budget(effort: &Effort) -> Option<u32> {
    match effort.as_str() {
        "none" => None,
        "minimal" | "low" => Some(1024),
        "high" => Some(16_384),
        "xhigh" | "max" => Some(32_000),
        _ => Some(4096),
    }
}

pub fn builtins() -> Vec<Provider> {
    PRESETS
        .iter()
        .map(|p| Provider {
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
            reasoning: Reasoning {
                style: match p.0 {
                    "openrouter" => Style::Openrouter,
                    "deepseek" => Style::Deepseek,
                    _ => Style::Default,
                },
                discovery: Discovery::Auto,
            },
        })
        .collect()
}

/// A `[providers.<name>]` table from the user's `config.toml`. Every field is
/// optional: a table with a preset's name overrides that preset field by field.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub wire: Option<Wire>,
    pub base_url: Option<String>,
    pub auth: Option<AuthSpec>,
    pub headers: Option<BTreeMap<String, String>>,
    pub models: Option<Vec<Model>>,
    pub style: Option<Style>,
    pub discovery: Option<Discovery>,
}

/// The `[providers]` tables of one `config.toml`, by name.
pub type Patches = BTreeMap<String, Patch>;

impl Patch {
    /// Overlays every set field of `over` on top of `self`.
    #[must_use]
    pub fn merge(&self, over: &Self) -> Self {
        Self {
            wire: over.wire.or(self.wire),
            base_url: over.base_url.clone().or_else(|| self.base_url.clone()),
            auth: over.auth.clone().or_else(|| self.auth.clone()),
            headers: over.headers.clone().or_else(|| self.headers.clone()),
            models: over.models.clone().or_else(|| self.models.clone()),
            style: over.style.or(self.style),
            discovery: over.discovery.or(self.discovery),
        }
    }

    /// Applies this table on top of the preset of the same name, field by
    /// field. A new name needs the fields a preset would supply: `wire` and
    /// `base_url`.
    pub fn apply(
        &self,
        name: &str,
        base: Option<&Provider>,
        file: &Path,
    ) -> Result<Provider, Error> {
        let fail = |msg: String| Error::Config {
            path: file.to_owned(),
            msg: format!("provider `{name}`: {msg}"),
        };
        let missing = |field: &str| fail(format!("no `{field}` and no preset of that name"));
        let wire = match (self.wire, base) {
            (Some(w), _) => w,
            (None, Some(b)) => b.wire,
            (None, None) => return Err(missing("wire")),
        };
        let base_url = match (&self.base_url, base) {
            (Some(u), _) => u.clone(),
            (None, Some(b)) => b.base_url.clone(),
            (None, None) => return Err(missing("base_url")),
        };
        let auth = match (&self.auth, base) {
            (Some(a), _) => Auth::Key {
                env: a.env.clone(),
                header: a.header.clone(),
            },
            (None, Some(b)) => b.auth.clone(),
            (None, None) => Auth::None,
        };
        let headers = self.headers.as_ref().map_or_else(
            || base.map(|b| b.headers.clone()).unwrap_or_default(),
            |h| h.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        );
        let models = self
            .models
            .clone()
            .or_else(|| base.map(|b| b.models.clone()))
            .unwrap_or_default();
        let style = self.style.or_else(|| {
            base.map(|b| b.reasoning.style)
                .filter(|s| *s != Style::Default)
        });
        let discovery = self
            .discovery
            .or_else(|| base.map(|b| b.reasoning.discovery));
        build(
            name, wire, &base_url, auth, headers, models, style, discovery, &fail,
        )
    }
}

/// Built-in providers, then every `<dir>/<name>/cell.toml`, then the
/// `[providers.*]` tables in `file`, sorted by name. A preset is overridden
/// field by field; a name defined both in `dir` and in `file` is an error,
/// since there is no way to tell which one was meant.
pub fn catalog(dir: &Path, patches: &Patches, file: &Path) -> Result<Vec<Provider>, Error> {
    let mut providers: BTreeMap<String, Provider> = builtins()
        .into_iter()
        .map(|c| (c.name.clone(), c))
        .collect();
    let mut dirs: BTreeMap<String, PathBuf> = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("cell.toml"))
            .filter(|p| p.is_file())
            .collect();
        paths.sort();
        for p in paths {
            let provider = parse_provider(&p)?;
            dirs.insert(provider.name.clone(), p);
            providers.insert(provider.name.clone(), provider);
        }
    }
    for (name, patch) in patches {
        if let Some(cell_path) = dirs.get(name) {
            return Err(Error::Config {
                path: file.to_owned(),
                msg: format!(
                    "provider `{name}` is defined in both {} and {}",
                    cell_path.display(),
                    file.display()
                ),
            });
        }
        let base = providers.get(name);
        providers.insert(name.clone(), patch.apply(name, base, file)?);
    }
    Ok(providers.into_values().collect())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProvider {
    kind: String,
    name: Option<String>,
    wire: Wire,
    base_url: String,
    auth: Option<AuthSpec>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    models: Vec<Model>,
    style: Option<Style>,
    discovery: Option<Discovery>,
}

/// API key authentication declared in configuration: an env var name and an
/// optional header override. Never holds a secret value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthSpec {
    pub env: String,
    pub header: Option<String>,
}

fn check_name(name: &str, fail: &dyn Fn(String) -> Error) -> Result<(), Error> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(fail(format!(
            "`{name}` must be lowercase letters, digits, - or _"
        )));
    }
    Ok(())
}

fn check_url(base_url: &str, fail: &dyn Fn(String) -> Error) -> Result<(), Error> {
    if !(base_url.starts_with("http://") || base_url.starts_with("https://"))
        || base_url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(fail(format!("`{base_url}` is not an http(s) URL")));
    }
    Ok(())
}

/// Writes `<dir>/<name>/cell.toml` for an OpenAI-compatible provider. With
/// `key`, the provider reads it from `<NAME>_API_KEY` or the credentials file.
pub fn install(dir: &Path, name: &str, base_url: &str, key: bool) -> Result<Provider, Error> {
    let p = dir.join(name).join("cell.toml");
    let fail = |msg: String| Error::Config {
        path: p.clone(),
        msg,
    };
    check_name(name, &fail)?;
    check_url(base_url, &fail)?;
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
    parse_provider(&p)
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Parses one `<dir>/<name>/cell.toml` into `(name, Patch)` for migration,
/// validating it identically to `parse_provider`.
pub(crate) fn parse_cell_patch(path: &Path) -> Result<(String, Patch), Error> {
    let fail = |msg: String| Error::Config {
        path: path.to_owned(),
        msg,
    };
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    let raw: RawProvider = toml::from_str(&text).map_err(|e| fail(e.to_string()))?;
    if raw.kind != "provider" {
        return Err(fail(format!("unknown kind `{}`", raw.kind)));
    }
    let name = raw
        .name
        .or_else(|| path.parent()?.file_name()?.to_str().map(str::to_owned))
        .ok_or_else(|| fail("cell has no name".into()))?;
    let patch = Patch {
        wire: Some(raw.wire),
        base_url: Some(raw.base_url.trim_end_matches('/').to_owned()),
        auth: raw.auth,
        headers: (!raw.headers.is_empty()).then_some(raw.headers),
        models: (!raw.models.is_empty()).then_some(raw.models),
        style: raw.style,
        discovery: raw.discovery,
    };
    // Validate with the exact same rules as `parse_provider`.
    patch.apply(&name, None, path)?;
    Ok((name, patch))
}

/// The provider's name is `name`, else its directory name.
pub fn parse_provider(path: &Path) -> Result<Provider, Error> {
    let fail = |msg: String| Error::Config {
        path: path.to_owned(),
        msg,
    };
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    let raw: RawProvider = toml::from_str(&text).map_err(|e| fail(e.to_string()))?;
    if raw.kind != "provider" {
        return Err(fail(format!("unknown kind `{}`", raw.kind)));
    }
    let name = raw
        .name
        .or_else(|| path.parent()?.file_name()?.to_str().map(str::to_owned))
        .ok_or_else(|| fail("cell has no name".into()))?;
    let auth = raw.auth.map_or(Auth::None, |a| Auth::Key {
        env: a.env,
        header: a.header,
    });
    build(
        &name,
        raw.wire,
        &raw.base_url,
        auth,
        raw.headers.into_iter().collect(),
        raw.models,
        raw.style,
        raw.discovery,
        &fail,
    )
}

/// How a provider's fields are resolved, shared by `parse_provider` and
/// `Patch::apply` so both validate the same way.
#[allow(clippy::too_many_arguments)]
fn build(
    name: &str,
    wire: Wire,
    base_url: &str,
    auth: Auth,
    headers: Vec<(String, String)>,
    models: Vec<Model>,
    style: Option<Style>,
    discovery: Option<Discovery>,
    fail: &dyn Fn(String) -> Error,
) -> Result<Provider, Error> {
    check_name(name, fail)?;
    for m in &models {
        check_model(wire, m, fail)?;
    }
    check_url(base_url, fail)?;
    let base_url = base_url.trim_end_matches('/');
    let style = style.unwrap_or_else(|| {
        if wire == Wire::OpenaiChat
            && Url::parse(base_url).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str() == Some("api.openai.com")
                    && url.port_or_known_default() == Some(443)
            })
        {
            Style::Openai
        } else {
            Style::Default
        }
    });
    Ok(Provider {
        name: name.to_owned(),
        wire,
        base_url: base_url.to_owned(),
        auth,
        headers,
        models,
        reasoning: Reasoning {
            style,
            discovery: discovery.unwrap_or_default(),
        },
    })
}

fn check_model(wire: Wire, m: &Model, fail: &dyn Fn(String) -> Error) -> Result<(), Error> {
    if let Some(w) = m.wire
        && (w == Wire::Anthropic || wire == Wire::Anthropic)
        && w != wire
    {
        return Err(fail(format!(
            "model `{}`: `wire` switches only between openai-chat and openai-responses",
            m.id
        )));
    }
    match (&m.default, &m.efforts) {
        (Some(d), Some(list)) if !list.contains(d) => Err(fail(format!(
            "model `{}`: default `{d}` is not one of its efforts",
            m.id
        ))),
        (Some(_), None) => Err(fail(format!("model `{}`: `default` needs `efforts`", m.id))),
        _ => Ok(()),
    }
}
