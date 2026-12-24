use std::collections::HashMap;
use std::path::Path;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::Listed;
use crate::provider::{Discovery, Key, Price, Provider};
use crate::stream::{authorize, root_url};
use crate::types::Effort;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Api,
    Config,
    #[default]
    Table,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Config => "config.toml",
            Self::Table => "built-in table",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Think {
    #[default]
    Adaptive,
    Budget,
    Both,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels {
    pub efforts: Vec<Effort>,
    pub default: Option<Effort>,
    pub mandatory: bool,
    pub think: Option<Think>,
    pub source: Source,
}

impl Levels {
    pub fn none(source: Source) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    pub fn resolve(&self, want: &Effort) -> Option<Effort> {
        if self.efforts.is_empty() {
            return None;
        }
        if self.efforts.contains(want) {
            return Some(want.clone());
        }
        let below = want.rank().and_then(|r| {
            self.efforts
                .iter()
                .filter(|e| e.rank().is_some_and(|x| x <= r))
                .max_by_key(|e| e.rank())
        });
        below
            .or(self.default.as_ref())
            .or(self.efforts.first())
            .cloned()
    }
}

fn levels(
    labels: Vec<Effort>,
    default: Option<&str>,
    mandatory: bool,
    think: Option<Think>,
) -> Levels {
    let mut efforts: Vec<Effort> = Vec::new();
    for l in labels {
        if !efforts.contains(&l) {
            efforts.push(l);
        }
    }
    efforts.sort_by_key(|e| e.rank().unwrap_or(u8::MAX));
    let default = default
        .and_then(|d| d.parse::<Effort>().ok())
        .filter(|d| efforts.contains(d));
    Levels {
        efforts,
        default,
        mandatory,
        think,
        source: Source::Api,
    }
}

fn labels<'a>(it: impl IntoIterator<Item = &'a Value>) -> Vec<Effort> {
    it.into_iter()
        .filter_map(|v| v.as_str()?.parse().ok())
        .collect()
}

struct Fam(
    &'static str,
    &'static [&'static str],
    Option<&'static str>,
    Think,
);

const LMH: &[&str] = &["low", "medium", "high"];
const CLAUDE_OLD: &[&str] = &["low", "medium", "high", "max"];
const CLAUDE: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const GPT: &[&str] = &["low", "medium", "high", "xhigh"];
const GPT_NONE: &[&str] = &["none", "low", "medium", "high", "xhigh"];
const GPT_PRO: &[&str] = &["medium", "high", "xhigh"];
const GPT5_6: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
const GPT6: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const GPT5: &[&str] = &["minimal", "low", "medium", "high"];
const DEEPSEEK: &[&str] = &["none", "low", "high", "max"];
const GEMINI_3_PRO: &[&str] = &["low", "high"];
const GEMINI_2_5_FLASH: &[&str] = &["none", "low", "medium", "high"];
const GEMINI_FLASH: &[&str] = &["minimal", "low", "medium", "high"];
const GEMINI_HELIUM: &[&str] = &["minimal", "low", "medium", "high", "xhigh"];

const FAMILIES: &[Fam] = &[
    Fam("claude-opus-4-5", LMH, Some("high"), Think::Both),
    Fam("claude-opus-4-1", LMH, Some("high"), Think::Budget),
    Fam("claude-opus-4-0", LMH, Some("high"), Think::Budget),
    Fam("claude-opus-4-2025", LMH, Some("high"), Think::Budget),
    Fam("claude-sonnet-4-0", CLAUDE_OLD, Some("high"), Think::Budget),
    Fam(
        "claude-sonnet-4-2025",
        CLAUDE_OLD,
        Some("high"),
        Think::Budget,
    ),
    Fam("claude-sonnet-4-5", CLAUDE_OLD, Some("high"), Think::Budget),
    Fam("claude-haiku-4-5", CLAUDE_OLD, Some("high"), Think::Budget),
    Fam("claude-opus-4-6", CLAUDE_OLD, Some("high"), Think::Adaptive),
    Fam(
        "claude-sonnet-4-6",
        CLAUDE_OLD,
        Some("high"),
        Think::Adaptive,
    ),
    Fam("claude-opus-5-5", CLAUDE, Some("medium"), Think::Adaptive),
    Fam("claude-opus-5-6", CLAUDE, Some("medium"), Think::Adaptive),
    Fam("claude-sonnet-5-6", CLAUDE, Some("medium"), Think::Adaptive),
    Fam("claude-haiku-5-5", CLAUDE, Some("medium"), Think::Adaptive),
    Fam("claude-3", &[], None, Think::Adaptive),
    Fam("claude-", CLAUDE, Some("high"), Think::Adaptive),
    Fam("gpt-5.4-pro", GPT_PRO, Some("medium"), Think::Adaptive),
    Fam("gpt-5.4", GPT_NONE, Some("none"), Think::Adaptive),
    Fam("gpt-5.5-pro", GPT_PRO, Some("high"), Think::Adaptive),
    Fam("gpt-5.5", GPT_NONE, Some("medium"), Think::Adaptive),
    Fam("gpt-5.6", GPT5_6, Some("medium"), Think::Adaptive),
    Fam("gpt-6-sol", GPT5_6, Some("medium"), Think::Adaptive),
    Fam("gpt-6-luna", GPT5_6, Some("medium"), Think::Adaptive),
    Fam("gpt-6.1-terra", GPT5_6, Some("medium"), Think::Adaptive),
    Fam("gpt-6", GPT6, Some("medium"), Think::Adaptive),
    Fam(
        "gpt-5.1",
        &["none", "low", "medium", "high"],
        Some("none"),
        Think::Adaptive,
    ),
    Fam("gpt-5.2-pro", GPT_PRO, Some("medium"), Think::Adaptive),
    Fam("gpt-5.2", GPT_NONE, Some("none"), Think::Adaptive),
    Fam("gpt-5.3-codex", GPT, None, Think::Adaptive),
    Fam("gpt-5", GPT5, Some("medium"), Think::Adaptive),
    Fam("gpt-oss", LMH, Some("medium"), Think::Adaptive),
    Fam("o1-mini", &[], None, Think::Adaptive),
    Fam("o1", LMH, Some("medium"), Think::Adaptive),
    Fam("o3", LMH, Some("medium"), Think::Adaptive),
    Fam("o4", LMH, Some("medium"), Think::Adaptive),
    Fam("grok-4.6", GPT, None, Think::Adaptive),
    Fam("grok-4.7", GPT, None, Think::Adaptive),
    Fam("deepseek-v4", DEEPSEEK, Some("high"), Think::Adaptive),
    Fam("deepseek-flash", DEEPSEEK, Some("high"), Think::Adaptive),
    Fam(
        "gemini-helium",
        GEMINI_HELIUM,
        Some("high"),
        Think::Adaptive,
    ),
    Fam("gemini-4-carbon", LMH, Some("medium"), Think::Adaptive),
    Fam("gemini-4-argon", LMH, Some("medium"), Think::Adaptive),
    Fam("gemini-4-neon", GPT, Some("high"), Think::Adaptive),
    Fam("gemini-4-hydrogen", GPT, Some("high"), Think::Adaptive),
    Fam("gemini-4-", LMH, Some("high"), Think::Adaptive),
    Fam("gemini-3.8-", LMH, Some("medium"), Think::Adaptive),
    Fam(
        "gemini-3.7-flash",
        GEMINI_FLASH,
        Some("high"),
        Think::Adaptive,
    ),
    Fam(
        "gemini-3.6-flash",
        GEMINI_FLASH,
        Some("medium"),
        Think::Adaptive,
    ),
    Fam(
        "gemini-3.5-flash-lite",
        GEMINI_FLASH,
        Some("minimal"),
        Think::Adaptive,
    ),
    Fam(
        "gemini-3.5-flash",
        GEMINI_FLASH,
        Some("high"),
        Think::Adaptive,
    ),
    Fam("gemini-3.1-pro", LMH, Some("high"), Think::Adaptive),
    Fam(
        "gemini-3.1-flash-lite",
        GEMINI_FLASH,
        Some("minimal"),
        Think::Adaptive,
    ),
    Fam(
        "gemini-3.1-flash",
        GEMINI_FLASH,
        Some("high"),
        Think::Adaptive,
    ),
    Fam("gemini-3-pro", GEMINI_3_PRO, Some("high"), Think::Adaptive),
    Fam(
        "gemini-3-flash",
        GEMINI_FLASH,
        Some("high"),
        Think::Adaptive,
    ),
    Fam("gemini-3", LMH, Some("high"), Think::Adaptive),
    Fam("gemini-2.5-pro", LMH, Some("high"), Think::Budget),
    Fam(
        "gemini-2.5-flash-lite",
        GEMINI_2_5_FLASH,
        Some("none"),
        Think::Budget,
    ),
    Fam(
        "gemini-2.5-flash",
        GEMINI_2_5_FLASH,
        Some("high"),
        Think::Budget,
    ),
    Fam("gemini-2.0-", &[], None, Think::Adaptive),
    Fam(
        "gemini-flash-lite-latest",
        GEMINI_FLASH,
        Some("minimal"),
        Think::Adaptive,
    ),
    Fam("gemini-flash-latest", LMH, Some("medium"), Think::Adaptive),
    Fam("gemini-pro-latest", LMH, Some("high"), Think::Adaptive),
    Fam("glm-", LMH, None, Think::Adaptive),
];

pub(crate) fn family(id: &str) -> Option<Levels> {
    let id = id.rsplit('/').next().unwrap_or(id).to_ascii_lowercase();
    let f = FAMILIES.iter().find(|f| match f.0 {
        "gpt-5.2-pro" => matches!(id.as_str(), "gpt-5.2-pro" | "gpt-5.2-pro-2025-12-11"),
        "gpt-5.1" | "gpt-5.2" => id
            .strip_prefix(f.0)
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('-')),
        _ => id.starts_with(f.0),
    })?;
    Some(Levels {
        efforts: f.1.iter().filter_map(|l| l.parse().ok()).collect(),
        default: f.2.and_then(|d| d.parse().ok()),
        mandatory: false,
        think: Some(f.3),
        source: Source::Table,
    })
}

pub(crate) fn openrouter(m: &Value) -> Option<Levels> {
    let r = &m["reasoning"];
    if r.is_object() {
        let list = labels(r["supported_efforts"].as_array()?);
        if list.is_empty() {
            return None;
        }
        return Some(levels(
            list,
            r["default_effort"].as_str(),
            r["mandatory"].as_bool() == Some(true),
            None,
        ));
    }
    let p = m["supported_parameters"].as_array()?;
    let has = |w: &str| p.iter().any(|x| x.as_str() == Some(w));
    (!has("reasoning") && !has("include_reasoning")).then(|| Levels::none(Source::Api))
}

pub(crate) fn anthropic(m: &Value) -> Option<Levels> {
    let c = &m["capabilities"];
    if !c.is_object() {
        return None;
    }
    let ok = |v: &Value| v["supported"].as_bool() == Some(true);
    let list: Vec<Effort> = ["low", "medium", "high", "xhigh", "max"]
        .iter()
        .filter(|l| ok(&c["effort"][**l]))
        .filter_map(|l| l.parse().ok())
        .collect();
    let think = match (
        ok(&c["thinking"]["types"]["adaptive"]),
        ok(&c["thinking"]["types"]["enabled"]),
    ) {
        (true, _) => Think::Adaptive,
        (false, true) if list.is_empty() => Think::Budget,
        (false, true) => Think::Both,
        (false, false) => return Some(Levels::none(Source::Api)),
    };
    let list = if list.is_empty() && think == Think::Budget {
        ["low", "medium", "high", "max"]
            .iter()
            .filter_map(|l| l.parse().ok())
            .collect()
    } else {
        list
    };
    Some(levels(list, None, false, Some(think)))
}

pub(crate) fn gemini(m: &Value) -> Option<Levels> {
    (m["thinking"].as_bool() == Some(false)).then(|| Levels::none(Source::Api))
}

pub(crate) fn xai(m: &Value) -> Option<Levels> {
    let c = &m["capabilities"];
    let list = labels(c["reasoning_effort"].as_array()?);
    (!list.is_empty()).then(|| levels(list, c["default_reasoning_effort"].as_str(), false, None))
}

pub(crate) fn deepseek(m: &Value) -> Option<Levels> {
    let e = &m["effort"];
    let list = labels(e["supported_levels"].as_array()?);
    (!list.is_empty()).then(|| levels(list, e["default_level"].as_str(), false, None))
}

pub(crate) fn opencode(m: &Value) -> Option<Levels> {
    let r = &m["capabilities"]["reasoning"];
    if r["supported"].as_bool() == Some(false) {
        return Some(Levels::none(Source::Api));
    }
    let list = labels(r["effort"].as_array()?);
    let think = m["id"].as_str().and_then(family).and_then(|f| f.think);
    (!list.is_empty()).then(|| levels(list, r["default"]["value"].as_str(), false, think))
}

pub(crate) fn ollama(show: &Value) -> Option<Levels> {
    let t = &show["thinking"];
    let list = labels(t["values"].as_array()?);
    (!list.is_empty()).then(|| levels(list, t["default"].as_str(), false, None))
}

pub(crate) fn lmstudio(m: &Value) -> Option<Levels> {
    let r = &m["capabilities"]["reasoning"];
    if !r.is_object() {
        return None;
    }
    Some(levels(
        labels(r["allowed_options"].as_array()?),
        r["default"].as_str(),
        false,
        None,
    ))
}

pub(crate) fn litellm(mi: &Value) -> Option<Levels> {
    match mi["supports_reasoning"].as_bool() {
        Some(true) => {}
        Some(false) => return Some(Levels::none(Source::Api)),
        None => return None,
    }
    let default = mi["default_reasoning_effort"].as_str();
    if let Some(list) = mi["reasoning_effort_levels"]
        .as_array()
        .or_else(|| mi["supported_reasoning_efforts"].as_array())
    {
        let list = labels(list);
        if !list.is_empty() {
            return Some(levels(list, default, false, None));
        }
    }
    let mut list: Vec<Effort> = ["low", "medium", "high"]
        .iter()
        .filter_map(|l| l.parse().ok())
        .collect();
    for l in ["none", "minimal", "xhigh", "max"] {
        if mi[format!("supports_{l}_reasoning_effort")].as_bool() == Some(true)
            && let Ok(e) = l.parse()
        {
            list.push(e);
        }
    }
    Some(levels(list, default, false, None))
}

type Table = HashMap<String, Levels>;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Known {
    models: Table,
    #[serde(default)]
    limits: HashMap<String, (Option<u32>, Option<u32>)>,
    #[serde(default)]
    prices: HashMap<String, Price>,
}

fn store() -> &'static RwLock<HashMap<String, Known>> {
    static STORE: OnceLock<RwLock<HashMap<String, Known>>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn key(provider: &Provider) -> String {
    format!("{} {}", provider.name, provider.base_url)
}

pub(crate) fn reported(provider: &Provider, model: &str) -> Option<Levels> {
    store()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key(provider))?
        .models
        .get(model)
        .cloned()
}

pub(crate) fn model_ids(provider: &Provider) -> Vec<String> {
    let mut ids: Vec<_> = provider.models.iter().map(|m| m.id.clone()).collect();
    if let Some(k) = store()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key(provider))
    {
        ids.extend(k.models.keys().chain(k.limits.keys()).cloned());
    }
    ids.sort();
    ids.dedup();
    ids
}

pub(crate) fn limits(provider: &Provider, model: &str) -> (Option<u32>, Option<u32>) {
    store()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key(provider))
        .and_then(|known| known.limits.get(model))
        .copied()
        .unwrap_or_default()
}

pub(crate) fn price(provider: &Provider, model: &str) -> Option<Price> {
    store()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key(provider))?
        .prices
        .get(model)
        .copied()
}

pub(crate) fn merge(provider: &Provider, found: Table) {
    if found.is_empty() {
        return;
    }
    store()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(key(provider))
        .or_default()
        .models
        .extend(found);
}

pub(crate) fn forget(provider: &Provider) {
    store()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&key(provider));
}

fn known(provider: &Provider) -> Known {
    store()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key(provider))
        .cloned()
        .unwrap_or_default()
}

pub const TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Serialize, Deserialize)]
struct Saved {
    base_url: String,
    fetched: u64,
    #[serde(flatten)]
    known: Known,
}

fn file(dir: &Path, provider: &Provider) -> std::path::PathBuf {
    dir.join(format!("{}.json", provider.name))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn load(dir: &Path, provider: &Provider) -> bool {
    let Some(s) = std::fs::read_to_string(file(dir, provider))
        .ok()
        .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
        .filter(|s| s.base_url == provider.base_url)
    else {
        return false;
    };
    let mut cache = store()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let known = cache.entry(key(provider)).or_default();
    known.models.extend(s.known.models);
    known.limits.extend(s.known.limits);
    known.prices.extend(s.known.prices);
    now().saturating_sub(s.fetched) < TTL.as_secs()
}

pub(crate) fn save(dir: &Path, provider: &Provider) {
    let s = Saved {
        base_url: provider.base_url.clone(),
        fetched: now(),
        known: known(provider),
    };
    if std::fs::create_dir_all(dir).is_ok()
        && let Ok(t) = serde_json::to_string(&s)
    {
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let target = file(dir, provider);
        let tmp = target.with_extension(format!("json.{}.{seq}.tmp", std::process::id()));
        if std::fs::write(&tmp, t).is_ok() && std::fs::rename(&tmp, &target).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

pub(crate) fn drop_saved(dir: &Path, provider: &Provider) {
    let _ = std::fs::remove_file(file(dir, provider));
}

const KNOWN: &[&str] = &[
    "api.anthropic.com",
    "api.openai.com",
    "openrouter.ai",
    "api.groq.com",
    "api.deepseek.com",
    "api.mistral.ai",
    "api.x.ai",
    "api.together.xyz",
    "api.cerebras.ai",
    "api.fireworks.ai",
    "opencode.ai",
    "generativelanguage.googleapis.com",
];

fn probes_gateway(provider: &Provider) -> bool {
    match provider.reasoning.discovery {
        Discovery::None => false,
        Discovery::Litellm => true,
        Discovery::Auto => {
            let host = crate::models::normalized_host(&provider.base_url);
            !KNOWN.contains(&host.as_str())
        }
    }
}

fn bare(mi: &Value) -> bool {
    ["reasoning_effort_levels", "supported_reasoning_efforts"]
        .iter()
        .all(|k| mi[*k].as_array().is_none_or(Vec::is_empty))
        && ["none", "minimal", "xhigh", "max"]
            .iter()
            .all(|l| mi[format!("supports_{l}_reasoning_effort")].is_null())
}

async fn gateway(http: &reqwest::Client, provider: &Provider, key: Option<&Key>) -> Table {
    for url in [
        root_url(&provider.base_url, &["/v1"], "/model/info"),
        root_url(&provider.base_url, &["/v1"], "/v1/model/info"),
        root_url(&provider.base_url, &["/v1"], "/model_group/info"),
    ] {
        let Ok(res) = authorize(
            http.get(url).timeout(Duration::from_secs(5)),
            provider,
            key,
            provider.wire,
        )
        .send()
        .await
        else {
            continue;
        };
        if !res.status().is_success() {
            continue;
        }
        let Ok(v) = res.json::<Value>().await else {
            continue;
        };
        let mut out = Table::new();
        for e in v["data"].as_array().into_iter().flatten() {
            let (name, mi) = match (e["model_name"].as_str(), e["model_group"].as_str()) {
                (Some(name), _) => (name, &e["model_info"]),
                (None, Some(name)) => (name, e),
                (None, None) => continue,
            };
            let Some(mut l) = litellm(mi) else {
                continue;
            };
            if bare(mi)
                && let Some(f) = family(name).filter(|f| !f.efforts.is_empty())
                && !l.efforts.is_empty()
            {
                l = Levels {
                    default: l.default.or(f.default),
                    efforts: f.efforts,
                    ..l
                };
            }
            let slot = out.entry(name.to_owned()).or_insert_with(|| l.clone());
            if l.efforts.len() > slot.efforts.len() {
                *slot = l;
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    Table::new()
}

pub(crate) async fn learn(
    http: &reqwest::Client,
    provider: &Provider,
    auth: Option<&Key>,
    listed: &[Listed],
) {
    let mut found: Table = listed
        .iter()
        .filter_map(|l| Some((l.id.clone(), l.levels.clone()?)))
        .collect();
    if probes_gateway(provider) {
        found.extend(gateway(http, provider, auth).await);
    }
    merge(provider, found);
    let mut cache = store()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let known = cache.entry(key(provider)).or_default();
    for model in listed {
        let limits = known.limits.entry(model.id.clone()).or_default();
        limits.0 = model.context.or(limits.0);
        limits.1 = model.output.or(limits.1);
        if let Some(p) = model.price {
            known.prices.insert(model.id.clone(), p);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::provider::{Auth, Model, Reasoning, Wire};
    use crate::types::{ModelRequest, Style};

    fn labels(l: &Levels) -> Vec<&str> {
        l.efforts.iter().map(Effort::as_str).collect()
    }

    fn provider(name: &str, base: &str, wire: Wire) -> Provider {
        Provider {
            name: name.into(),
            wire,
            base_url: base.into(),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: Reasoning::default(),
        }
    }

    fn body(c: &Provider, model: &str, want: &str) -> Value {
        let mut req = ModelRequest {
            model: model.into(),
            system: None,
            messages: Vec::new(),
            tools: Vec::new(),
            max_tokens: None,
            effort: None,
            budget: None,
            clear: None,
            cache_key: None,
        };
        c.tune(&mut req, &want.parse().expect("label"));
        crate::wire::body(c.wire, c.reasoning.style, &req).1
    }

    #[test]
    fn ultra_ranks_above_max_and_clamps_down_where_unlisted() {
        let v = json!({"supports_reasoning": true,
            "supported_reasoning_efforts": ["ultra", "low", "max"],
            "default_reasoning_effort": "low"});
        let l = litellm(&v).expect("levels");
        assert_eq!(labels(&l), ["low", "max", "ultra"]);
        assert_eq!(l.default.as_ref().map(Effort::as_str), Some("low"));
        let ultra: Effort = "ultra".parse().expect("label");
        assert_eq!(
            l.resolve(&ultra).as_ref().map(Effort::as_str),
            Some("ultra")
        );
        let capped = levels(
            vec!["low".parse().expect("label"), "max".parse().expect("label")],
            None,
            false,
            None,
        );
        assert_eq!(
            capped.resolve(&ultra).as_ref().map(Effort::as_str),
            Some("max")
        );
    }

    #[test]
    fn gpt_5_versions_offer_only_their_supported_levels() {
        let c = provider(
            "gpt-versions",
            "http://gpt-versions.test",
            Wire::OpenaiResponses,
        );
        for model in ["gpt-5.1", "gpt-5.1-2025-11-13", "openai/gpt-5.1"] {
            let l = c.levels(model);
            assert_eq!(labels(&l), ["none", "low", "medium", "high"]);
            assert_eq!(l.default, Some(Effort::NONE));
            assert!(!l.efforts.contains(&"minimal".parse().expect("label")));
            assert!(!l.efforts.contains(&"xhigh".parse().expect("label")));
            for effort in ["none", "low", "medium", "high"] {
                assert_eq!(body(&c, model, effort)["reasoning"]["effort"], effort);
            }
            assert_eq!(body(&c, model, "minimal")["reasoning"]["effort"], "none");
        }
        for model in ["gpt-5.2", "gpt-5.2-2025-12-11", "openai/gpt-5.2"] {
            let l = c.levels(model);
            assert_eq!(labels(&l), ["none", "low", "medium", "high", "xhigh"]);
            assert_eq!(l.default, Some(Effort::NONE));
            assert!(!l.efforts.contains(&"minimal".parse().expect("label")));
            for effort in ["none", "low", "medium", "high", "xhigh"] {
                assert_eq!(body(&c, model, effort)["reasoning"]["effort"], effort);
            }
            assert_eq!(body(&c, model, "minimal")["reasoning"]["effort"], "none");
        }
        for model in ["gpt-5", "gpt-5-mini", "gpt-5.10", "gpt-5.20", "gpt-5.3"] {
            assert_eq!(labels(&c.levels(model)), GPT5);
        }
        let chat = provider("gpt-chat", "http://gpt-chat.test", Wire::OpenaiChat);
        for model in ["gpt-5.1", "gpt-5.2"] {
            assert_eq!(
                labels(&chat.levels(model)),
                ["none", "low", "medium", "high"]
            );
            assert_eq!(body(&chat, model, "xhigh")["reasoning_effort"], "high");
            assert_eq!(body(&chat, model, "minimal")["reasoning_effort"], "none");
            for effort in ["none", "low", "medium", "high"] {
                assert_eq!(body(&chat, model, effort)["reasoning_effort"], effort);
            }
        }
    }

    #[test]
    fn gpt_5_4_and_later_send_none_and_clamp_levels_they_lack() {
        let native = provider(
            "gpt-new-native",
            "https://api.openai.com/v1",
            Wire::OpenaiResponses,
        );
        let chat = provider("gpt-new-chat", "http://gpt-new-chat.test", Wire::OpenaiChat);
        for model in [
            "gpt-5.4",
            "gpt-5.4-mini",
            "gpt-5.4-nano",
            "gpt-5.5",
            "openai/gpt-5.6-sol",
        ] {
            for (want, responses, chat_sent) in [
                ("none", "none", "none"),
                ("minimal", "none", "none"),
                ("low", "low", "low"),
                ("xhigh", "xhigh", "high"),
            ] {
                let b = body(&native, model, want);
                assert_eq!(b["reasoning"]["effort"], responses, "{model}#{want}");
                let b = body(&chat, model, want);
                assert_eq!(b["reasoning_effort"], chat_sent, "{model}#{want}");
            }
        }
        assert_eq!(
            body(&native, "gpt-5.6-terra", "max")["reasoning"]["effort"],
            "max"
        );
        for (model, default) in [("gpt-5.4-pro", "medium"), ("gpt-5.5-pro", "high")] {
            for want in ["none", "minimal", "low"] {
                let b = body(&native, model, want);
                assert_eq!(b["reasoning"]["effort"], default, "{model}#{want}");
                let b = body(&chat, model, want);
                assert_eq!(b["reasoning_effort"], default, "{model}#{want}");
            }
            assert_eq!(
                body(&native, model, "xhigh")["reasoning"]["effort"],
                "xhigh"
            );
        }
        for want in ["none", "minimal"] {
            let b = body(&native, "gpt-6.2-astra", want);
            assert_eq!(b["reasoning"]["effort"], "medium", "gpt-6.2-astra#{want}");
        }
    }

    #[test]
    fn gpt_5_2_pro_efforts_follow_the_wire() {
        let native = provider(
            "pro-native",
            "https://api.openai.com/v1",
            Wire::OpenaiResponses,
        );
        let gateway = provider("pro-gateway", "http://pro-gateway.test", Wire::OpenaiChat);
        for model in [
            "gpt-5.2-pro",
            "gpt-5.2-pro-2025-12-11",
            "openai/gpt-5.2-pro",
        ] {
            let l = native.levels(model);
            assert_eq!(labels(&l), ["medium", "high", "xhigh"], "{model}");
            assert_eq!(l.default, Some(Effort::MEDIUM));
            assert_eq!(
                labels(&gateway.levels(model)),
                ["medium", "high"],
                "{model}"
            );
            for (want, responses, chat) in [
                ("none", "medium", "medium"),
                ("minimal", "medium", "medium"),
                ("low", "medium", "medium"),
                ("medium", "medium", "medium"),
                ("high", "high", "high"),
                ("xhigh", "xhigh", "high"),
            ] {
                let b = body(&native, model, want);
                assert_eq!(b["reasoning"]["effort"], responses, "{model}#{want}");
                assert!(b.get("reasoning_effort").is_none());
                let b = body(&gateway, model, want);
                assert_eq!(b["reasoning_effort"], chat, "{model}#{want}");
                assert!(b.get("reasoning").is_none());
            }
        }
    }

    #[test]
    fn gpt_5_2_pro_configured_and_discovered_efforts_override_fallback() {
        let mut c = provider(
            "pro-overrides",
            "http://pro-overrides.test",
            Wire::OpenaiChat,
        );
        let model = "openai/gpt-5.2-pro-2025-12-11";
        assert_eq!(c.levels(model).source, Source::Table);
        let reported = litellm(&json!({
            "supports_reasoning": true,
            "reasoning_effort_levels": ["xhigh"],
        }))
        .expect("discovered levels");
        merge(&c, [(model.to_owned(), reported)].into());
        let l = c.levels(model);
        assert_eq!((labels(&l), l.source), (vec!["xhigh"], Source::Api));
        assert_eq!(body(&c, model, "xhigh")["reasoning_effort"], "xhigh");

        c.models.push(Model {
            id: model.into(),
            efforts: Some(vec![Effort::LOW]),
            ..Model::default()
        });
        let l = c.levels(model);
        assert_eq!((labels(&l), l.source), (vec!["low"], Source::Config));
        assert_eq!(body(&c, model, "xhigh")["reasoning_effort"], "low");
        forget(&c);
    }

    #[test]
    fn single_model_rows_override_their_family() {
        for (model, want, default) in [
            ("claude-opus-5-6", CLAUDE, Some("medium")),
            ("claude-sonnet-5-6", CLAUDE, Some("medium")),
            ("claude-sonnet-5-5", CLAUDE, Some("high")),
            ("gpt-5.3-codex", &["low", "medium", "high", "xhigh"], None),
            ("deepseek-v4-pro", DEEPSEEK, Some("high")),
            ("deepseek-flash", DEEPSEEK, Some("high")),
        ] {
            let l = family(model).expect("row");
            assert_eq!(labels(&l), want, "{model}");
            assert_eq!(l.default.as_ref().map(Effort::as_str), default, "{model}");
        }
    }

    #[test]
    fn a_level_a_model_lacks_clamps_to_the_highest_below_it() {
        let l = Levels {
            efforts: ["low", "medium", "high"]
                .iter()
                .filter_map(|x| x.parse().ok())
                .collect(),
            default: Some(Effort::MEDIUM),
            ..Levels::default()
        };
        assert_eq!(l.resolve(&Effort::MAX), Some(Effort::HIGH));
        assert_eq!(l.resolve(&Effort::LOW), Some(Effort::LOW));
        assert_eq!(l.resolve(&Effort::NONE), Some(Effort::MEDIUM));
        let ultra: Effort = "ultra".parse().expect("label");
        assert_eq!(l.resolve(&ultra), Some(Effort::HIGH));
        assert_eq!(Levels::default().resolve(&Effort::HIGH), None);
    }

    #[test]
    fn providers_list_levels_in_their_own_shapes() {
        let or = openrouter(&json!({ "reasoning": {
            "supported_efforts": ["max", "xhigh", "high", "medium", "low", "minimal", "none"],
            "default_effort": "medium", "mandatory": false } }))
        .expect("levels");
        assert_eq!(
            labels(&or),
            ["none", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(or.default, Some(Effort::MEDIUM));
        assert_eq!(or.source, Source::Api);
        let plain = openrouter(&json!({ "supported_parameters": ["tools"] })).expect("levels");
        assert!(plain.efforts.is_empty());
    }

    #[test]
    fn configured_levels_beat_reported_levels_which_beat_the_table() {
        let mut c = provider("prec", "http://prec.test", Wire::OpenaiChat);
        assert_eq!(c.levels("claude-sonnet-5-5").source, Source::Table);
        merge(
            &c,
            [(
                "claude-sonnet-5-5".to_owned(),
                Levels {
                    efforts: vec![Effort::LOW, Effort::HIGH],
                    source: Source::Api,
                    ..Levels::default()
                },
            )]
            .into(),
        );
        assert_eq!(labels(&c.levels("claude-sonnet-5-5")), ["low", "high"]);
        c.models.push(Model {
            id: "claude-sonnet-5-5".into(),
            efforts: Some(vec![Effort::MEDIUM]),
            default: Some(Effort::MEDIUM),
            ..Model::default()
        });
        let l = c.levels("claude-sonnet-5-5");
        assert_eq!((labels(&l), l.source), (vec!["medium"], Source::Config));
        c.models[0].reasoning = Some(false);
        assert!(c.levels("claude-sonnet-5-5").efforts.is_empty());
        c.models[0].reasoning = None;
        c.models[0].efforts = None;
        c.models[0].default = None;
        c.models[0].effort = Some(Effort::HIGH);
        assert_eq!(
            labels(&c.levels("claude-sonnet-5-5")),
            ["low", "medium", "high"]
        );
    }

    #[test]
    fn each_wire_and_style_spells_the_level_its_own_way() {
        let mut chat = provider("w-chat", "http://w-chat.test", Wire::OpenaiChat);
        chat.models.push(Model {
            id: "m".into(),
            efforts: Some(
                ["none", "low", "high"]
                    .iter()
                    .filter_map(|x| x.parse().ok())
                    .collect(),
            ),
            ..Model::default()
        });
        assert_eq!(body(&chat, "m", "high")["reasoning_effort"], "high");
        assert_eq!(body(&chat, "m", "none")["reasoning_effort"], "none");
        assert!(
            body(&chat, "no-effort-model", "high")
                .get("reasoning_effort")
                .is_none()
        );

        chat.reasoning.style = Style::Openrouter;
        assert_eq!(
            body(&chat, "m", "low")["reasoning"],
            json!({ "effort": "low" })
        );
        assert!(body(&chat, "m", "low").get("reasoning_effort").is_none());

        let resp = provider("w-resp", "http://w-resp.test", Wire::OpenaiResponses);
        assert_eq!(
            body(&resp, "gpt-5.5", "max")["reasoning"]["effort"],
            "xhigh"
        );
    }

    async fn serve(routes: Vec<(&'static str, Value)>) -> std::io::Result<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let target = head.split(' ').nth(1).unwrap_or("").to_owned();
                let out = match routes.iter().find(|(p, _)| target.starts_with(p)) {
                    Some((_, v)) => format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{v}",
                        v.to_string().len()
                    ),
                    None => {
                        "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                            .into()
                    }
                };
                let _ = sock.write_all(out.as_bytes()).await;
            }
        });
        Ok(url)
    }

    #[tokio::test]
    async fn a_gateway_that_lists_model_groups_reports_their_levels()
    -> Result<(), Box<dyn std::error::Error>> {
        let url = serve(vec![(
            "/model_group/info",
            json!({ "data": [
                { "model_group": "gpt-x", "supports_reasoning": true,
                    "supported_reasoning_efforts": ["low", "medium", "high", "xhigh", "max"] },
                { "model_group": "plain", "supports_reasoning": false,
                    "supported_reasoning_efforts": null },
            ] }),
        )])
        .await?;
        let c = provider("groups", &url, Wire::OpenaiChat);
        learn(&crate::http_client()?, &c, None, &[]).await;
        let gpt = c.levels("gpt-x");
        assert_eq!(
            (labels(&gpt), gpt.source),
            (vec!["low", "medium", "high", "xhigh", "max"], Source::Api)
        );
        assert!(c.levels("plain").efforts.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn a_litellm_gateway_reports_each_models_levels() -> Result<(), Box<dyn std::error::Error>>
    {
        let url = serve(vec![(
            "/model/info",
            json!({ "data": [
                { "model_name": "claude-sonnet-5-5", "model_info": { "supports_reasoning": true } },
                { "model_name": "gpt-x", "model_info": { "supports_reasoning": true,
                    "reasoning_effort_levels": ["low", "xhigh"], "default_reasoning_effort": "low" } },
                { "model_name": "plain", "model_info": { "supports_reasoning": false } },
                { "model_name": "claude-opus-4-6", "model_info": {} },
                { "model_name": "gpt-9", "model_info": { "supports_reasoning": null,
                    "supports_none_reasoning_effort": null, "reasoning_effort_levels": null } },
                { "model_name": "gpt-9", "model_info": { "supports_reasoning": true,
                    "supports_none_reasoning_effort": true, "supports_xhigh_reasoning_effort": true,
                    "supports_minimal_reasoning_effort": false, "reasoning_effort_levels": null } },
            ] }),
        )])
        .await?;
        let c = provider("gw", &url, Wire::OpenaiChat);
        learn(&crate::http_client()?, &c, None, &[]).await;
        let sonnet = c.levels("claude-sonnet-5-5");
        assert_eq!(
            (labels(&sonnet), sonnet.source),
            (vec!["low", "medium", "high", "xhigh", "max"], Source::Api),
            "a bare flag uses the family's levels"
        );
        let gpt = c.levels("gpt-x");
        assert_eq!(
            (labels(&gpt), gpt.default.clone()),
            (vec!["low", "xhigh"], Some(Effort::LOW))
        );
        assert!(c.levels("plain").efforts.is_empty());
        assert_eq!(c.levels("claude-opus-4-6").source, Source::Table);
        assert_eq!(
            labels(&c.levels("gpt-9")),
            ["none", "low", "medium", "high", "xhigh"],
            "a repeated name keeps the copy with more levels"
        );
        Ok(())
    }

    #[tokio::test]
    async fn discovered_limits_reach_requests_and_survive_a_restart()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("plasma-limits-{}", std::process::id()));
        let mut c = provider("limits", "https://api.openai.com/v1", Wire::OpenaiChat);
        learn(
            &crate::http_client()?,
            &c,
            None,
            &[
                Listed {
                    id: "anthropic/claude-fable-5-1".into(),
                    context: Some(1_000_000),
                    output: Some(48_000),
                    levels: None,
                    price: None,
                },
                Listed {
                    id: "claude-haiku-4-5".into(),
                    context: Some(100_000),
                    output: Some(40_000),
                    levels: None,
                    price: None,
                },
                Listed {
                    id: "custom/model".into(),
                    context: Some(120_000),
                    output: Some(16_000),
                    levels: None,
                    price: None,
                },
            ],
        )
        .await;
        let model = "anthropic/claude-fable-5-1";
        assert_eq!(body(&c, model, "high")["max_tokens"], 48_000);
        assert_eq!(c.spec(model).context, Some(1_000_000));
        assert_eq!(c.spec("claude-haiku-4-5").output, Some(40_000));
        assert_eq!(c.spec("claude-haiku-4-5").context, Some(100_000));
        assert_eq!(c.levels("claude-haiku-4-5").source, Source::Table);
        save(&dir, &c);
        forget(&c);
        assert_eq!(c.spec(model).output, Some(128_000));
        assert_eq!(c.spec("custom/model").output, None);
        assert!(load(&dir, &c));
        assert_eq!(body(&c, "custom/model", "high")["max_tokens"], 16_000);
        assert_eq!(c.spec("custom/model").context, Some(120_000));
        assert_eq!(body(&c, model, "high")["max_tokens"], 48_000);
        assert_eq!(c.spec(model).context, Some(1_000_000));
        c.models.push(Model {
            id: model.into(),
            context: Some(200_000),
            ..Model::default()
        });
        assert_eq!(c.spec(model).context, Some(200_000));
        assert_eq!(c.spec(model).output, Some(48_000));
        c.models[0].context = None;
        c.models[0].max_output = Some(36_000);
        assert_eq!(c.spec(model).context, Some(1_000_000));
        assert_eq!(body(&c, model, "high")["max_tokens"], 36_000);
        drop_saved(&dir, &c);
        std::fs::remove_dir(&dir)?;
        Ok(())
    }

    #[test]
    fn saved_levels_load_while_fresh_and_expire_after_a_day()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("plasma-effort-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let c = provider("ttl", "http://ttl.test", Wire::OpenaiChat);
        assert!(!load(&dir, &c));
        merge(
            &c,
            [(
                "m".to_owned(),
                Levels {
                    efforts: vec![Effort::LOW, Effort::HIGH],
                    source: Source::Api,
                    ..Levels::default()
                },
            )]
            .into(),
        );
        save(&dir, &c);
        forget(&c);
        assert!(c.levels("m").efforts.is_empty());
        assert!(load(&dir, &c), "fresh");
        assert_eq!(labels(&c.levels("m")), ["low", "high"]);
        let file = file(&dir, &c);
        let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        saved
            .as_object_mut()
            .ok_or("invalid cache")?
            .remove("limits");
        std::fs::write(&file, saved.to_string())?;
        forget(&c);
        assert!(load(&dir, &c), "old caches without limits still load");
        assert_eq!(labels(&c.levels("m")), ["low", "high"]);
        saved["fetched"] = json!(now() - TTL.as_secs() - 5);
        std::fs::write(&file, saved.to_string())?;
        forget(&c);
        assert!(!load(&dir, &c), "stale: discover again");
        assert_eq!(
            labels(&c.levels("m")),
            ["low", "high"],
            "but still usable meanwhile"
        );
        let other = provider("ttl", "http://elsewhere.test", Wire::OpenaiChat);
        assert!(!load(&dir, &other), "another base url is another provider");
        drop_saved(&dir, &c);
        assert!(!load(&dir, &c));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn probes_gateway_normalizes_host_and_default_port() {
        assert!(!probes_gateway(&provider(
            "openai",
            "https://API.OPENAI.COM:443/v1",
            Wire::OpenaiResponses
        )));
        assert!(!probes_gateway(&provider(
            "anthropic",
            "https://user:pass@api.anthropic.com/v1?x=1",
            Wire::Anthropic
        )));
        assert!(probes_gateway(&provider(
            "proxy",
            "https://api.openai.com:8443/v1",
            Wire::OpenaiChat
        )));
        assert!(!probes_gateway(&provider(
            "google",
            "https://generativelanguage.googleapis.com/v1beta",
            Wire::Gemini
        )));
    }

    #[test]
    fn gemini_generations_use_expected_thinking_levels_and_budgets() {
        let g = provider(
            "google",
            "https://generativelanguage.googleapis.com/v1beta",
            Wire::Gemini,
        );
        for (model, want_levels, default) in [
            (
                "gemini-4-carbon",
                &["low", "medium", "high"][..],
                Some("medium"),
            ),
            (
                "gemini-4-argon",
                &["low", "medium", "high"][..],
                Some("medium"),
            ),
            (
                "gemini-4-neon",
                &["low", "medium", "high", "xhigh"][..],
                Some("high"),
            ),
            (
                "gemini-4-hydrogen",
                &["low", "medium", "high", "xhigh"][..],
                Some("high"),
            ),
            (
                "gemini-3.8-flash",
                &["low", "medium", "high"][..],
                Some("medium"),
            ),
            (
                "gemini-3.7-flash",
                &["minimal", "low", "medium", "high"][..],
                Some("high"),
            ),
            (
                "gemini-3.6-flash",
                &["minimal", "low", "medium", "high"][..],
                Some("medium"),
            ),
            (
                "gemini-helium",
                &["minimal", "low", "medium", "high", "xhigh"][..],
                Some("high"),
            ),
            (
                "gemini-3.1-pro-preview",
                &["low", "medium", "high"][..],
                Some("high"),
            ),
            (
                "gemini-3.1-flash-lite-preview",
                &["minimal", "low", "medium", "high"][..],
                Some("minimal"),
            ),
            ("gemini-3-pro-preview", &["low", "high"][..], Some("high")),
            (
                "gemini-3-flash-preview",
                &["minimal", "low", "medium", "high"][..],
                Some("high"),
            ),
            (
                "gemini-2.5-pro",
                &["low", "medium", "high"][..],
                Some("high"),
            ),
            (
                "gemini-2.5-flash",
                &["none", "low", "medium", "high"][..],
                Some("high"),
            ),
            (
                "gemini-2.5-flash-lite",
                &["none", "low", "medium", "high"][..],
                Some("none"),
            ),
            ("gemini-2.0-flash", &[][..], None),
        ] {
            let l = g.levels(model);
            assert_eq!(labels(&l), want_levels, "{model}");
            assert_eq!(l.default.as_ref().map(Effort::as_str), default, "{model}");
        }

        assert_eq!(
            body(&g, "gemini-4-neon", "xhigh")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingLevel": "XHIGH", "includeThoughts": true })
        );
        assert_eq!(
            body(&g, "gemini-4-carbon", "xhigh")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingLevel": "HIGH", "includeThoughts": true })
        );
        assert_eq!(
            body(&g, "gemini-3.8-flash", "minimal")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingLevel": "MEDIUM", "includeThoughts": true })
        );
        assert_eq!(
            body(&g, "gemini-3-pro-preview", "medium")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingLevel": "LOW", "includeThoughts": true })
        );
        assert_eq!(
            body(&g, "gemini-3-flash-preview", "minimal")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingLevel": "MINIMAL", "includeThoughts": true })
        );
        assert_eq!(
            body(&g, "gemini-2.5-pro", "high")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingBudget": 16_384, "includeThoughts": true })
        );
        assert_eq!(
            body(&g, "gemini-2.5-pro", "none")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingBudget": 16_384, "includeThoughts": true })
        );
        assert_eq!(
            body(&g, "gemini-2.5-flash", "none")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingBudget": 0, "includeThoughts": false })
        );
        assert_eq!(
            body(&g, "gemini-2.5-flash", "low")["generationConfig"]["thinkingConfig"],
            json!({ "thinkingBudget": 1024, "includeThoughts": true })
        );
        assert!(
            body(&g, "gemini-2.0-flash", "high")["generationConfig"]
                .get("thinkingConfig")
                .is_none()
        );
    }
}
