//! Reasoning effort levels per model. A cell declares them, the provider's
//! model listing reports them, or plasma knows them by model family, in that
//! order. Labels are opaque: each provider names its own.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cell::{Auth, Cell, Discovery, Key, Wire};
use crate::models::Listed;
use crate::stream::authorize;
use crate::types::Effort;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Api,
    Cell,
    #[default]
    Table,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Cell => "cell.toml",
            Self::Table => "built-in table",
        }
    }
}

/// How an Anthropic model takes reasoning: adaptive thinking with an effort,
/// a thinking token budget, or both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Think {
    #[default]
    Adaptive,
    Budget,
    Both,
}

/// What one model takes. No `efforts` means it takes none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels {
    /// Lowest to highest.
    pub efforts: Vec<Effort>,
    pub default: Option<Effort>,
    /// Reasoning cannot be switched off.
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

    /// `want` if the model lists it, else the highest listed level at or
    /// below it on the usual ladder, else the model's default or lowest.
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

/// Ordered, deduplicated; unknown labels keep their place after the known.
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
const GPT6: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const GPT5: &[&str] = &["minimal", "low", "medium", "high"];
const GEMINI: &[&str] = &["minimal", "low", "medium", "high"];
const DEEPSEEK: &[&str] = &["none", "low", "high", "max"];

/// Prefix-matched, most specific first, on the last path segment of the id so
/// a gateway's `anthropic/claude-sonnet-5-5` matches. Facts from the
/// providers' reasoning docs; a model not listed takes none until its cell
/// declares levels.
const FAMILIES: &[Fam] = &[
    Fam("claude-opus-4-5", LMH, Some("high"), Think::Both),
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
    Fam("claude-haiku-5-5", CLAUDE, Some("medium"), Think::Adaptive),
    Fam("claude-3", &[], None, Think::Adaptive),
    Fam("claude-", CLAUDE, Some("high"), Think::Adaptive),
    Fam("gpt-5.5", GPT, Some("medium"), Think::Adaptive),
    Fam("gpt-6", GPT6, Some("medium"), Think::Adaptive),
    Fam("gpt-5", GPT5, Some("medium"), Think::Adaptive),
    Fam("gpt-oss", LMH, Some("medium"), Think::Adaptive),
    Fam("o1-mini", &[], None, Think::Adaptive),
    Fam("o1-preview", &[], None, Think::Adaptive),
    Fam("o1", LMH, Some("medium"), Think::Adaptive),
    Fam("o3", LMH, Some("medium"), Think::Adaptive),
    Fam("o4", LMH, Some("medium"), Think::Adaptive),
    Fam("gemini-2.5", GEMINI, None, Think::Adaptive),
    Fam("gemini-3", GEMINI, None, Think::Adaptive),
    Fam("grok-4.6", GPT, None, Think::Adaptive),
    Fam("grok-4.7", GPT, None, Think::Adaptive),
    Fam("deepseek-v4", DEEPSEEK, Some("high"), Think::Adaptive),
    Fam("glm-", LMH, None, Think::Adaptive),
];

pub(crate) fn family(id: &str) -> Option<Levels> {
    let id = id.rsplit('/').next().unwrap_or(id).to_ascii_lowercase();
    let f = FAMILIES.iter().find(|f| id.starts_with(f.0))?;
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

pub(crate) fn codex(m: &Value) -> Option<Levels> {
    let arr = m["supported_reasoning_levels"].as_array()?;
    let list: Vec<Effort> = arr
        .iter()
        .filter_map(|l| l["effort"].as_str()?.parse().ok())
        .collect();
    Some(levels(
        list,
        m["default_reasoning_level"].as_str(),
        false,
        None,
    ))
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

/// A LiteLLM `/model/info` entry's `model_info`.
pub(crate) fn litellm(mi: &Value) -> Option<Levels> {
    match mi["supports_reasoning"].as_bool() {
        Some(true) => {}
        Some(false) => return Some(Levels::none(Source::Api)),
        None => return None,
    }
    let default = mi["default_reasoning_effort"].as_str();
    if let Some(list) = mi["reasoning_effort_levels"].as_array() {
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

fn store() -> &'static RwLock<HashMap<String, Table>> {
    static STORE: OnceLock<RwLock<HashMap<String, Table>>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn key(cell: &Cell) -> String {
    format!("{} {}", cell.name, cell.base_url)
}

/// What the provider reported for `model`, kept for the life of the process.
pub(crate) fn reported(cell: &Cell, model: &str) -> Option<Levels> {
    store()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key(cell))?
        .get(model)
        .cloned()
}

/// Adds `found` to what is known about `cell`, replacing what is there.
pub(crate) fn merge(cell: &Cell, found: Table) {
    if found.is_empty() {
        return;
    }
    store()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(key(cell))
        .or_default()
        .extend(found);
}

pub(crate) fn forget(cell: &Cell) {
    store()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&key(cell));
}

pub(crate) fn known(cell: &Cell) -> Table {
    store()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key(cell))
        .cloned()
        .unwrap_or_default()
}

/// How long a discovery result stays good.
pub const TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Serialize, Deserialize)]
struct Saved {
    base_url: String,
    fetched: u64,
    models: Table,
}

fn file(dir: &Path, cell: &Cell) -> std::path::PathBuf {
    dir.join(format!("{}.json", cell.name))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Loads the saved result into the process; true while it is fresh.
pub(crate) fn load(dir: &Path, cell: &Cell) -> bool {
    let Some(s) = std::fs::read_to_string(file(dir, cell))
        .ok()
        .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
        .filter(|s| s.base_url == cell.base_url)
    else {
        return false;
    };
    merge(cell, s.models);
    now().saturating_sub(s.fetched) < TTL.as_secs()
}

pub(crate) fn save(dir: &Path, cell: &Cell) {
    let s = Saved {
        base_url: cell.base_url.clone(),
        fetched: now(),
        models: known(cell),
    };
    if std::fs::create_dir_all(dir).is_ok()
        && let Ok(t) = serde_json::to_string(&s)
    {
        let _ = std::fs::write(file(dir, cell), t);
    }
}

pub(crate) fn drop_saved(dir: &Path, cell: &Cell) {
    let _ = std::fs::remove_file(file(dir, cell));
}

/// Hosts whose own model list says what reasoning each model takes; a cell on
/// any other host may be a LiteLLM gateway.
const KNOWN: &[&str] = &[
    "api.openai.com",
    "api.anthropic.com",
    "chatgpt.com",
    "generativelanguage.googleapis.com",
    "openrouter.ai",
    "api.groq.com",
    "api.deepseek.com",
    "api.mistral.ai",
    "api.x.ai",
    "opencode.ai",
];

fn probes_gateway(cell: &Cell) -> bool {
    match cell.reasoning.discovery {
        Discovery::None => false,
        Discovery::Litellm => true,
        Discovery::Auto => {
            let host = cell
                .base_url
                .split("://")
                .nth(1)
                .and_then(|r| r.split('/').next())
                .unwrap_or("");
            cell.wire != Wire::Anthropic
                && cell.auth != Auth::ChatGpt
                && !KNOWN.contains(&host)
                && !host.ends_with(":11434")
                && !host.ends_with(":1234")
        }
    }
}

/// Whether `/model/info` said only that the model reasons, not at what levels.
fn bare(mi: &Value) -> bool {
    mi["reasoning_effort_levels"]
        .as_array()
        .is_none_or(Vec::is_empty)
        && ["none", "minimal", "xhigh", "max"]
            .iter()
            .all(|l| mi[format!("supports_{l}_reasoning_effort")].is_null())
}

async fn gateway(http: &reqwest::Client, cell: &Cell, key: Option<&Key>) -> Table {
    let base = cell.base_url.trim_end_matches('/');
    let root = base.strip_suffix("/v1").unwrap_or(base);
    for url in [
        format!("{root}/model/info"),
        format!("{root}/v1/model/info"),
    ] {
        let Ok(res) = authorize(http.get(url).timeout(Duration::from_secs(5)), cell, key)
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
            let (Some(name), mi) = (e["model_name"].as_str(), &e["model_info"]) else {
                continue;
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
                    think: f.think,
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

/// Keeps what `listed` says about reasoning and, for a gateway, what its
/// `/model/info` says. Nothing here can fail a request: no answer means the
/// built-in table decides.
pub(crate) async fn learn(
    http: &reqwest::Client,
    cell: &Cell,
    key: Option<&Key>,
    listed: &[Listed],
) {
    let mut found: Table = listed
        .iter()
        .filter_map(|l| Some((l.id.clone(), l.levels.clone()?)))
        .collect();
    if probes_gateway(cell) {
        found.extend(gateway(http, cell, key).await);
    }
    merge(cell, found);
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::cell::{Auth, Model, Reasoning};
    use crate::types::{ModelRequest, Style};

    fn labels(l: &Levels) -> Vec<&str> {
        l.efforts.iter().map(Effort::as_str).collect()
    }

    fn cell(name: &str, base: &str, wire: Wire) -> Cell {
        Cell {
            name: name.into(),
            wire,
            base_url: base.into(),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: Reasoning::default(),
        }
    }

    fn body(c: &Cell, model: &str, want: &str) -> Value {
        let mut req = ModelRequest {
            fast: false,
            model: model.into(),
            system: None,
            messages: Vec::new(),
            tools: Vec::new(),
            max_tokens: None,
            effort: None,
            budget: None,
            clear: None,
        };
        c.tune(&mut req, &want.parse().expect("label"));
        crate::wire::body(c.wire, c.reasoning.style, &req).1
    }

    #[test]
    fn labels_are_opaque_and_off_is_none() {
        assert_eq!("off".parse::<Effort>(), Ok(Effort::NONE));
        assert_eq!(" XHigh ".parse::<Effort>().map(|e| e.rank()), Ok(Some(5)));
        let unknown: Effort = "ultra".parse().expect("label");
        assert_eq!(unknown.rank(), None);
        assert!("".parse::<Effort>().is_err());
        assert!("a b".parse::<Effort>().is_err());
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
        assert_eq!(l.resolve(&ultra), Some(Effort::MEDIUM));
        assert_eq!(Levels::default().resolve(&Effort::HIGH), None);
    }

    #[test]
    fn the_table_matches_through_a_gateway_prefix() {
        assert_eq!(
            labels(&family("anthropic/claude-sonnet-5-5").expect("row")),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            labels(&family("claude-sonnet-4-6").expect("row")),
            ["low", "medium", "high", "max"]
        );
        assert_eq!(
            family("claude-opus-5-5").and_then(|l| l.default),
            Some(Effort::MEDIUM)
        );
        assert_eq!(
            labels(&family("openai/gpt-5.5").expect("row")),
            ["low", "medium", "high", "xhigh"]
        );
        assert!(family("claude-3-5-haiku").is_some_and(|l| l.efforts.is_empty()));
        assert_eq!(
            labels(&family("glm-5.3-flash").expect("row")),
            ["low", "medium", "high"]
        );
        assert!(family("llama-3").is_none());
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

        let an = anthropic(&json!({ "capabilities": {
            "effort": { "low": { "supported": true }, "high": { "supported": true },
                        "max": { "supported": true }, "xhigh": { "supported": false } },
            "thinking": { "types": { "adaptive": { "supported": true },
                                      "enabled": { "supported": false } } } } }))
        .expect("levels");
        assert_eq!(labels(&an), ["low", "high", "max"]);
        assert_eq!(an.think, Some(Think::Adaptive));
        let old = anthropic(&json!({ "capabilities": {
            "effort": {}, "thinking": { "types": { "enabled": { "supported": true } } } } }))
        .expect("levels");
        assert_eq!(old.think, Some(Think::Budget));
        assert_eq!(labels(&old), ["low", "medium", "high", "max"]);

        let cx = codex(&json!({ "supported_reasoning_levels": [
            { "effort": "low" }, { "effort": "ultra" }, { "effort": "high" }],
            "default_reasoning_level": "high" }))
        .expect("levels");
        assert_eq!(labels(&cx), ["low", "high", "ultra"]);
        assert_eq!(cx.default, Some(Effort::HIGH));

        let ol = ollama(
            &json!({ "thinking": { "values": ["low", "medium", "high"], "default": "medium" } }),
        )
        .expect("levels");
        assert_eq!(labels(&ol), ["low", "medium", "high"]);
        let lm = lmstudio(&json!({ "capabilities": { "reasoning": {
            "allowed_options": ["off", "on", "low"], "default": "low" } } }))
        .expect("levels");
        assert_eq!(labels(&lm), ["none", "low", "on"]);
    }

    #[test]
    fn litellm_model_info_levels_flags_and_bare_support() {
        let listed = litellm(&json!({ "supports_reasoning": true,
            "reasoning_effort_levels": ["low", "high", "xhigh"], "default_reasoning_effort": "high" }))
        .expect("levels");
        assert_eq!(labels(&listed), ["low", "high", "xhigh"]);
        assert_eq!(listed.default, Some(Effort::HIGH));
        let flags = litellm(&json!({ "supports_reasoning": true,
            "supports_none_reasoning_effort": true, "supports_xhigh_reasoning_effort": true,
            "supports_max_reasoning_effort": false }))
        .expect("levels");
        assert_eq!(labels(&flags), ["none", "low", "medium", "high", "xhigh"]);
        let bare = litellm(&json!({ "supports_reasoning": true })).expect("levels");
        assert_eq!(labels(&bare), ["low", "medium", "high"]);
        assert!(
            litellm(&json!({ "supports_reasoning": false })).is_some_and(|l| l.efforts.is_empty())
        );
        assert!(litellm(&json!({ "max_input_tokens": 1 })).is_none());
    }

    #[test]
    fn a_cell_files_levels_beat_the_providers_which_beat_the_table() {
        let mut c = cell("prec", "http://prec.test", Wire::OpenaiChat);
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
        assert_eq!((labels(&l), l.source), (vec!["medium"], Source::Cell));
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
        c.models[0].effort = Some(Effort::MAX);
        assert_eq!(
            labels(&c.levels("claude-sonnet-5-5")),
            ["low", "medium", "high", "max"]
        );
    }

    #[test]
    fn each_wire_and_style_spells_the_level_its_own_way() {
        let mut chat = cell("w-chat", "http://w-chat.test", Wire::OpenaiChat);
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

        chat.reasoning.style = Style::Deepseek;
        assert_eq!(
            body(&chat, "m", "none")["thinking"],
            json!({ "type": "disabled" })
        );
        assert!(body(&chat, "m", "none").get("reasoning_effort").is_none());
        let b = body(&chat, "m", "high");
        assert_eq!(
            (b["thinking"].clone(), b["reasoning_effort"].clone()),
            (json!({ "type": "enabled" }), json!("high"))
        );

        let resp = cell("w-resp", "http://w-resp.test", Wire::OpenaiResponses);
        assert_eq!(
            body(&resp, "gpt-5.5", "xhigh")["reasoning"]["effort"],
            "xhigh"
        );
        assert_eq!(
            body(&resp, "gpt-5.5", "max")["reasoning"]["effort"],
            "xhigh"
        );

        let mut an = cell("w-an", "http://w-an.test", Wire::Anthropic);
        an.models.push(Model {
            id: "claude-off".into(),
            efforts: Some(
                ["none", "low"]
                    .iter()
                    .filter_map(|x| x.parse().ok())
                    .collect(),
            ),
            ..Model::default()
        });
        let b = body(&an, "claude-sonnet-5-5", "xhigh");
        assert_eq!(b["output_config"], json!({ "effort": "xhigh" }));
        assert_eq!(b["thinking"]["type"], "adaptive");
        let b = body(&an, "claude-off", "none");
        assert!(b.get("thinking").is_none() && b.get("output_config").is_none());
        let b = body(&an, "claude-sonnet-4-5", "high");
        assert_eq!(
            b["thinking"],
            json!({ "type": "enabled", "budget_tokens": 16_384 })
        );
        assert!(b.get("output_config").is_none());
        assert!(b["max_tokens"].as_u64() > Some(16_384));
    }

    type Seen = Arc<Mutex<Vec<String>>>;

    async fn serve(routes: Vec<(&'static str, Value)>) -> std::io::Result<(String, Seen)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let seen = Seen::default();
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let target = head
                    .lines()
                    .next()
                    .and_then(|l| l.split(' ').nth(1))
                    .unwrap_or("")
                    .to_owned();
                if let Ok(mut l) = log.lock() {
                    l.push(target.clone());
                }
                let res = routes.iter().find(|(p, _)| target.starts_with(p));
                let out = match res {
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
        Ok((url, seen))
    }

    fn info() -> Value {
        json!({ "data": [
            { "model_name": "claude-sonnet-5-5", "model_info": { "supports_reasoning": true } },
            { "model_name": "gpt-x", "model_info": { "supports_reasoning": true,
                "reasoning_effort_levels": ["low", "xhigh"], "default_reasoning_effort": "low" } },
            { "model_name": "plain", "model_info": { "supports_reasoning": false } },
            { "model_name": "bare-llama", "model_info": { "supports_reasoning": true } },
        ] })
    }

    #[tokio::test]
    async fn a_litellm_gateway_reports_each_models_levels() -> Result<(), Box<dyn std::error::Error>>
    {
        let (url, seen) = serve(vec![("/model/info", info())]).await?;
        let c = cell("gw", &url, Wire::OpenaiChat);
        let http = crate::http_client()?;
        learn(&http, &c, None, &[]).await;
        let sonnet = c.levels("claude-sonnet-5-5");
        assert_eq!(
            labels(&sonnet),
            ["low", "medium", "high", "xhigh", "max"],
            "a bare flag uses the family's levels"
        );
        assert_eq!(sonnet.source, Source::Api);
        let gpt = c.levels("gpt-x");
        assert_eq!(
            (labels(&gpt), gpt.default.clone()),
            (vec!["low", "xhigh"], Some(Effort::LOW))
        );
        assert!(c.levels("plain").efforts.is_empty());
        assert_eq!(labels(&c.levels("bare-llama")), ["low", "medium", "high"]);
        assert!(
            seen.lock()
                .map_err(|e| e.to_string())?
                .iter()
                .any(|t| t == "/model/info")
        );
        Ok(())
    }

    #[tokio::test]
    async fn repeated_names_null_flags_and_empty_info_resolve_like_varco()
    -> Result<(), Box<dyn std::error::Error>> {
        let (url, _) = serve(vec![(
            "/model/info",
            json!({ "data": [
                { "model_name": "gpt-9", "model_info": { "supports_reasoning": null,
                    "supports_none_reasoning_effort": null, "reasoning_effort_levels": null } },
                { "model_name": "gpt-9", "model_info": { "supports_reasoning": true,
                    "supports_none_reasoning_effort": true, "supports_xhigh_reasoning_effort": true,
                    "supports_minimal_reasoning_effort": false, "reasoning_effort_levels": null } },
                { "model_name": "claude-sonnet-5-5", "model_info": {} },
                { "model_name": "other", "model_info": { "supports_reasoning": true,
                    "supports_max_reasoning_effort": true } },
                { "model_name": "other", "model_info": { "supports_reasoning": true,
                    "supports_none_reasoning_effort": false } },
            ] }),
        )])
        .await?;
        let c = cell("varco-like", &url, Wire::OpenaiChat);
        learn(&crate::http_client()?, &c, None, &[]).await;
        let gpt = c.levels("gpt-9");
        assert_eq!(
            (labels(&gpt), gpt.source),
            (vec!["none", "low", "medium", "high", "xhigh"], Source::Api)
        );
        let sonnet = c.levels("claude-sonnet-5-5");
        assert_eq!(
            (labels(&sonnet), sonnet.source),
            (vec!["low", "medium", "high"], Source::Table)
        );
        assert_eq!(
            labels(&c.levels("other")),
            ["low", "medium", "high", "max"],
            "the copy with more levels wins"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_gateway_with_no_model_info_leaves_the_table_in_charge()
    -> Result<(), Box<dyn std::error::Error>> {
        let (url, seen) = serve(Vec::new()).await?;
        let c = cell("gw-none", &url, Wire::OpenaiChat);
        learn(&crate::http_client()?, &c, None, &[]).await;
        assert_eq!(c.levels("claude-opus-4-6").source, Source::Table);
        assert_eq!(
            seen.lock().map_err(|e| e.to_string())?.len(),
            2,
            "model/info then v1/model/info"
        );

        let (url, seen) = serve(vec![("/model/info", info())]).await?;
        let mut off = cell("gw-off", &url, Wire::OpenaiChat);
        off.reasoning.discovery = crate::cell::Discovery::None;
        learn(&crate::http_client()?, &off, None, &[]).await;
        assert!(seen.lock().map_err(|e| e.to_string())?.is_empty());
        assert_eq!(off.levels("plain").source, Source::Table);

        let mut known = cell(
            "gw-known",
            "https://api.groq.com/openai/v1",
            Wire::OpenaiChat,
        );
        assert!(!probes_gateway(&known));
        known.reasoning.discovery = crate::cell::Discovery::Litellm;
        assert!(probes_gateway(&known));
        Ok(())
    }

    #[test]
    fn saved_levels_load_while_fresh_and_expire_after_a_day()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("plasma-effort-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let c = cell("ttl", "http://ttl.test", Wire::OpenaiChat);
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
        saved["fetched"] = json!(now() - TTL.as_secs() - 5);
        std::fs::write(&file, saved.to_string())?;
        forget(&c);
        assert!(!load(&dir, &c), "stale: discover again");
        assert_eq!(
            labels(&c.levels("m")),
            ["low", "high"],
            "but still usable meanwhile"
        );
        let other = cell("ttl", "http://elsewhere.test", Wire::OpenaiChat);
        assert!(!load(&dir, &other), "another base url is another cell");
        drop_saved(&dir, &c);
        assert!(!load(&dir, &c));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
