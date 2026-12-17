use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::effort::{self, Levels, Source, Think};
use crate::error::Error;
use crate::types::{Effort, ModelRequest, Style};

pub(crate) const DEFAULT_OUTPUT: u32 = 32_000;

static NO_RESPONSES: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

fn openai_model(model: &str) -> bool {
    let id = model.rsplit('/').next().unwrap_or(model);
    !id.starts_with("gpt-oss")
        && (id.starts_with("gpt-") || ["o1", "o3", "o4"].iter().any(|p| id.starts_with(p)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wire {
    Anthropic,
    Gemini,
    GoogleInteractions,
    OpenaiChat,
    OpenaiResponses,
}

impl Wire {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::GoogleInteractions => "google-interactions",
            Self::OpenaiChat => "openai-chat",
            Self::OpenaiResponses => "openai-responses",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    None,
    Key {
        env: String,
        header: Option<String>,
    },
    ChatGpt,
    Anthropic,
    Google {
        client_id: Option<String>,
        client_secret: Option<String>,
    },
}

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
    pub max_output: Option<u32>,
    pub context: Option<u32>,
    pub effort: Option<Effort>,
    pub efforts: Option<Vec<Effort>>,
    pub default: Option<Effort>,
    #[serde(default)]
    pub mandatory: bool,
    pub reasoning: Option<bool>,
    pub wire: Option<Wire>,
}

impl Model {
    fn declared(&self) -> Option<Levels> {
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
            think: None,
            source: Source::Config,
        })
    }
}

fn ladder(top: &Effort) -> Vec<Effort> {
    let mut out: Vec<Effort> = [Effort::LOW, Effort::MEDIUM, Effort::HIGH]
        .into_iter()
        .filter(|e| e.rank() < top.rank())
        .collect();
    out.push(top.clone());
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spec {
    pub output: Option<u32>,
    pub context: Option<u32>,
    pub levels: Levels,
}

struct Known(&'static str, u32, u32);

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

const GEMINI: &[Known] = &[
    Known("gemini-4-", 65_536, 1_048_576),
    Known("gemini-3.", 65_536, 1_048_576),
    Known("gemini-3-", 65_536, 1_048_576),
    Known("gemini-2.5-", 65_536, 1_048_576),
    Known("gemini-2.0-", 8_192, 1_048_576),
    Known("gemini-1.5-pro", 8_192, 2_097_152),
    Known("gemini-1.5-", 8_192, 1_048_576),
    Known("gemini-", 65_536, 1_048_576),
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Discovery {
    #[default]
    Auto,
    Litellm,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CredentialKind {
    Standard,
    AnthropicOAuth,
    GoogleOAuth,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    pub(crate) secret: String,
    pub(crate) account: Option<String>,
    kind: CredentialKind,
}

impl Key {
    pub fn new(s: impl Into<String>) -> Self {
        Self {
            secret: s.into(),
            account: None,
            kind: CredentialKind::Standard,
        }
    }

    pub(crate) fn with_account(secret: String, account: Option<String>) -> Self {
        Self {
            secret,
            account,
            kind: CredentialKind::Standard,
        }
    }

    pub(crate) fn anthropic_oauth(secret: String, account: Option<String>) -> Self {
        Self {
            secret,
            account,
            kind: CredentialKind::AnthropicOAuth,
        }
    }

    pub(crate) fn google_oauth(secret: String) -> Self {
        Self {
            secret,
            account: None,
            kind: CredentialKind::GoogleOAuth,
        }
    }

    pub(crate) fn is_google_oauth(&self) -> bool {
        self.kind == CredentialKind::GoogleOAuth
    }

    pub(crate) fn is_anthropic_oauth(&self) -> bool {
        self.kind == CredentialKind::AnthropicOAuth || self.secret.starts_with("sk-ant-oat")
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(<redacted>)")
    }
}

impl Provider {
    pub fn has_credentials(&self, cred_dir: &Path) -> bool {
        match &self.auth {
            Auth::None => true,
            Auth::ChatGpt => crate::credential(cred_dir).is_ok(),
            Auth::Anthropic => {
                crate::anthropic_credential(cred_dir).is_ok() || self.api_key(cred_dir).is_ok()
            }
            Auth::Google { .. } => {
                crate::google_credential(cred_dir, &self.name).is_ok()
                    || self.api_key(cred_dir).is_ok()
            }
            Auth::Key { .. } => self.api_key(cred_dir).is_ok(),
        }
    }

    pub(crate) fn api_key(&self, cred_dir: &Path) -> Result<Option<Key>, Error> {
        let secret = |s: String| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
        let env = match &self.auth {
            Auth::None | Auth::ChatGpt => return Ok(None),
            Auth::Anthropic => "ANTHROPIC_API_KEY",
            Auth::Google { .. } => "GEMINI_API_KEY",
            Auth::Key { env, .. } => env.as_str(),
        };
        let envs: &[&str] = if env == "GEMINI_API_KEY" {
            &[
                "GEMINI_API_KEY",
                "GOOGLE_GENERATIVE_AI_API_KEY",
                "GOOGLE_API_KEY",
            ]
        } else {
            &[env]
        };
        envs.iter()
            .find_map(|name| std::env::var(name).ok().and_then(secret))
            .or_else(|| {
                std::fs::read_to_string(cred_dir.join(&self.name))
                    .ok()
                    .and_then(secret)
            })
            .map(|s| Some(Key::new(s)))
            .ok_or_else(|| Error::MissingKey {
                provider: self.name.clone(),
                env: env.to_owned(),
            })
    }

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

    fn responses_key(&self) -> (String, String) {
        (
            self.name.clone(),
            self.base_url.trim_end_matches('/').to_owned(),
        )
    }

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
                .contains(&self.responses_key())
    }

    pub(crate) fn lacks_responses(&self) {
        NO_RESPONSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(self.responses_key());
    }

    pub(crate) fn forget_responses(&self) {
        NO_RESPONSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.responses_key());
    }

    pub fn spec(&self, model: &str) -> Spec {
        let id = model.rsplit('/').next().unwrap_or(model);
        let known = OPENAI
            .iter()
            .chain(ANTHROPIC.iter())
            .chain(GEMINI.iter())
            .find(|k| id.starts_with(k.0));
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

    pub fn levels(&self, model: &str) -> Levels {
        if let Some(mut l) = self
            .models
            .iter()
            .find(|m| m.id == model)
            .and_then(Model::declared)
        {
            if l.think.is_none() {
                l.think = effort::reported(self, model)
                    .and_then(|r| r.think)
                    .or_else(|| effort::family(model).and_then(|r| r.think));
            }
            return l;
        }
        effort::reported(self, model)
            .or_else(|| effort::family(model).map(|l| self.capped(model, l)))
            .unwrap_or_else(|| Levels::none(Source::Table))
    }

    pub fn model_ids(&self) -> Vec<String> {
        effort::model_ids(self)
    }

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

    pub fn tune(&self, req: &mut ModelRequest, want: &Effort) {
        let s = self.spec(&req.model);
        let wire = self.wire_of(&req.model);
        let anthropic = wire == Wire::Anthropic;
        let gemini = wire == Wire::Gemini;
        let interactions = wire == Wire::GoogleInteractions;
        req.max_tokens = s.output.or(anthropic.then_some(DEFAULT_OUTPUT));
        let label = s.levels.resolve(want);
        let think = s.levels.think.unwrap_or_default();
        req.effort = label.clone().filter(|l| {
            !((anthropic && (l.is_none() || think == Think::Budget))
                || (gemini && (l.is_none() || think == Think::Budget))
                || (interactions && l.is_none()))
        });
        let cap = req.max_tokens.unwrap_or(DEFAULT_OUTPUT);
        req.budget = if interactions {
            None
        } else if gemini && think == Think::Budget {
            label.as_ref().and_then(|l| {
                if l.is_none() {
                    Some(0)
                } else {
                    budget(l)
                        .map(|b| b.min(24_576).min(cap.saturating_sub(1024)))
                        .filter(|&b| b >= 512)
                }
            })
        } else {
            label
                .as_ref()
                .filter(|_| anthropic && think != Think::Adaptive)
                .and_then(budget)
                .map(|b| b.min(cap.saturating_sub(1024)))
                .filter(|&b| b >= 1024)
        };
    }

    pub fn price(&self, model: &str) -> Option<Price> {
        self.models
            .iter()
            .find(|m| m.id == model)
            .and_then(|m| m.price)
            .or_else(|| crate::effort::price(self, model))
    }
}

fn budget(effort: &Effort) -> Option<u32> {
    match effort.as_str() {
        "none" => None,
        "minimal" | "low" => Some(1024),
        "high" => Some(16_384),
        "xhigh" | "max" => Some(32_000),
        _ => Some(4096),
    }
}

enum By {
    None,
    Env(&'static str),
    ChatGpt,
    Anthropic,
    Google,
}

struct Preset(&'static str, Wire, &'static str, By);

const PRESETS: &[Preset] = &[
    Preset(
        "anthropic",
        Wire::Anthropic,
        "https://api.anthropic.com/v1",
        By::Anthropic,
    ),
    Preset(
        "chatgpt",
        Wire::OpenaiResponses,
        "https://chatgpt.com/backend-api/codex",
        By::ChatGpt,
    ),
    Preset(
        "openai",
        Wire::OpenaiResponses,
        "https://api.openai.com/v1",
        By::Env("OPENAI_API_KEY"),
    ),
    Preset(
        "google",
        Wire::Gemini,
        "https://generativelanguage.googleapis.com/v1beta",
        By::Google,
    ),
    Preset(
        "openrouter",
        Wire::OpenaiChat,
        "https://openrouter.ai/api/v1",
        By::Env("OPENROUTER_API_KEY"),
    ),
    Preset(
        "opencode",
        Wire::OpenaiChat,
        "https://opencode.ai/zen/v1",
        By::Env("OPENCODE_API_KEY"),
    ),
    Preset(
        "opencode-go",
        Wire::OpenaiChat,
        "https://opencode.ai/inference/go/openai/v1",
        By::Env("OPENCODE_API_KEY"),
    ),
    Preset(
        "deepseek",
        Wire::OpenaiChat,
        "https://api.deepseek.com/v1",
        By::Env("DEEPSEEK_API_KEY"),
    ),
    Preset(
        "groq",
        Wire::OpenaiChat,
        "https://api.groq.com/openai/v1",
        By::Env("GROQ_API_KEY"),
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
        "together",
        Wire::OpenaiChat,
        "https://api.together.xyz/v1",
        By::Env("TOGETHER_API_KEY"),
    ),
    Preset(
        "cerebras",
        Wire::OpenaiChat,
        "https://api.cerebras.ai/v1",
        By::Env("CEREBRAS_API_KEY"),
    ),
    Preset(
        "fireworks",
        Wire::OpenaiChat,
        "https://api.fireworks.ai/inference/v1",
        By::Env("FIREWORKS_API_KEY"),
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
    Preset(
        "openai-compatible",
        Wire::OpenaiChat,
        "http://localhost:8000/v1",
        By::None,
    ),
];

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
                By::Anthropic => Auth::Anthropic,
                By::Google => Auth::Google {
                    client_id: None,
                    client_secret: None,
                },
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

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub wire: Option<Wire>,
    pub base_url: Option<String>,
    pub auth: Option<AuthSpec>,
    pub oauth: Option<OAuthClientSpec>,
    pub headers: Option<BTreeMap<String, String>>,
    pub models: Option<Vec<Model>>,
    pub style: Option<Style>,
    pub discovery: Option<Discovery>,
}

pub type Patches = BTreeMap<String, Patch>;

impl Patch {
    #[must_use]
    pub fn merge(&self, over: &Self) -> Self {
        Self {
            wire: over.wire.or(self.wire),
            base_url: over.base_url.clone().or_else(|| self.base_url.clone()),
            auth: over.auth.clone().or_else(|| self.auth.clone()),
            oauth: over.oauth.clone().or_else(|| self.oauth.clone()),
            headers: over.headers.clone().or_else(|| self.headers.clone()),
            models: over.models.clone().or_else(|| self.models.clone()),
            style: over.style.or(self.style),
            discovery: over.discovery.or(self.discovery),
        }
    }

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
        let auth = match (&self.auth, &self.oauth, base) {
            (Some(_), Some(_), _) => {
                return Err(fail("cannot set both `auth` and `oauth`".into()));
            }
            (Some(a), None, _) => Auth::Key {
                env: a.env.clone(),
                header: a.header.clone(),
            },
            (None, Some(o), _) => {
                let cid = o.client_id.trim();
                let sec = o.client_secret.trim();
                if cid.is_empty() || sec.is_empty() {
                    return Err(fail(
                        "`oauth.client_id` and `oauth.client_secret` must not be empty".into(),
                    ));
                }
                Auth::Google {
                    client_id: Some(cid.to_owned()),
                    client_secret: Some(sec.to_owned()),
                }
            }
            (None, None, Some(b)) => b.auth.clone(),
            (None, None, None) if wire == Wire::GoogleInteractions => Auth::Google {
                client_id: None,
                client_secret: None,
            },
            (None, None, None) => Auth::None,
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

pub fn catalog(patches: &Patches, file: &Path) -> Result<Vec<Provider>, Error> {
    let mut providers: BTreeMap<String, Provider> = builtins()
        .into_iter()
        .map(|c| (c.name.clone(), c))
        .collect();
    for (name, patch) in patches {
        let base = providers.get(name);
        providers.insert(name.clone(), patch.apply(name, base, file)?);
    }
    Ok(providers.into_values().collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthSpec {
    pub env: String,
    pub header: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthClientSpec {
    pub client_id: String,
    pub client_secret: String,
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

#[expect(
    clippy::too_many_arguments,
    reason = "internal constructor validates all provider config fields in one pass"
)]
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
        check_model(m, fail)?;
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

fn check_model(m: &Model, fail: &dyn Fn(String) -> Error) -> Result<(), Error> {
    if let Some(p) = &m.price {
        for (field, rate) in [
            ("input", p.input),
            ("output", p.output),
            ("cache_read", p.cache_read),
            ("cache_write", p.cache_write),
        ] {
            if !rate.is_finite() || rate < 0.0 {
                return Err(fail(format!(
                    "model `{}`: price.{field} must be a non-negative finite number",
                    m.id
                )));
            }
        }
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
