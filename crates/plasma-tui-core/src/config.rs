//! Configuration the client reads.
//!
//! [`Config`] is the server's location-scoped configuration. [`CliConfig`] is
//! the CLI-owned `cli.json`, parsed here and never written: the CLI remains its
//! only writer. Unknown keys, including keybind ids the old renderer retired,
//! are ignored so an existing file always loads.

use plasma_protocol::{ConfigEntry, ModelSelector};
use std::collections::BTreeMap;

/// The subset of `GET /api/config` the TUI uses.
///
/// `config.updated` carries no payload: it means the server dropped its cached
/// configuration, so the client marks this value stale and refetches it through
/// the effect the reducer returns.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Whether a read has completed at least once.
    pub loaded: bool,
    /// Whether the server invalidated the cached value.
    pub stale: bool,
    pub default_agent: Option<String>,
    pub model: Option<String>,
}

impl Config {
    /// Mark the cached value as needing a fresh read.
    pub fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Apply one successful `config.get` response. The last document wins,
    /// matching the server's merged-config ordering.
    pub fn apply(&mut self, entries: &[ConfigEntry]) {
        self.loaded = true;
        self.stale = false;
        for entry in entries {
            let ConfigEntry::Document { info, .. } = entry else {
                continue;
            };
            if let Some(agent) = &info.default_agent {
                self.default_agent = Some(agent.clone());
            }
            if let Some(model) = &info.model {
                self.model = Some(selector_slug(model));
            }
        }
    }
}

fn selector_slug(selector: &ModelSelector) -> String {
    match selector {
        ModelSelector::Slug(slug) => slug.clone(),
        ModelSelector::Explicit {
            provider_id,
            model,
            variant,
        } => match variant {
            Some(variant) => format!("{provider_id}/{model}#{variant}"),
            None => format!("{provider_id}/{model}"),
        },
    }
}

/// One key binding from `cli.json`, reduced to the chord spellings the client
/// can parse. `Disabled` is what `false`, `"none"` and an unparsable value
/// become: the id stays reserved, the key stays unbound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeybindValue {
    Disabled,
    /// Alternative chords, in the order the CLI wrote them.
    Chords(Vec<String>),
}

impl KeybindValue {
    /// The first chord, which is the one the client binds.
    pub fn chord(&self) -> Option<&str> {
        match self {
            Self::Disabled => None,
            Self::Chords(chords) => chords.first().map(String::as_str),
        }
    }
}

/// Transcript preferences carried by `session` in `cli.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionPreferences {
    /// `session.thinking`: show or hide reasoning by default.
    pub thinking: Option<bool>,
    /// `session.grouping`: group related tool calls (`auto`) or not (`none`).
    pub grouping: Option<Grouping>,
    /// `session.verbosity`.
    pub verbosity: Option<Verbosity>,
    /// `session.markdown`: rendered or source.
    pub markdown: Option<Markdown>,
}

/// How related transcript items are grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grouping {
    Auto,
    None,
}

/// Transcript detail level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    Low,
    Medium,
    High,
}

/// Whether Markdown markers are concealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Markdown {
    Source,
    Rendered,
}

/// Terminal integration preferences carried by `terminal` in `cli.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalPreferences {
    /// `terminal.title`: update the window title.
    pub title: Option<bool>,
    /// `terminal.copy`: copy manually or immediately after selecting.
    pub copy: Option<CopyMode>,
    /// `terminal.kitty_keyboard`: request the Kitty keyboard protocol.
    pub kitty_keyboard: Option<bool>,
    /// `terminal.emoji`: show role emoji. Unset leaves it to detection.
    pub emoji: Option<bool>,
    /// `terminal.screen`: the alternate screen or the inline viewport.
    pub screen: Option<ScreenMode>,
}

/// Where the client draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScreenMode {
    /// The alternate screen, with a scrollable transcript above the composer.
    #[default]
    Fullscreen,
    /// An inline viewport under the native scrollback.
    Inline,
}

impl ScreenMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fullscreen" => Some(Self::Fullscreen),
            "inline" => Some(Self::Inline),
            _ => None,
        }
    }
}

/// Workflow preferences carried by `workflow` in `cli.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowPreferences {
    /// `workflow.large_run.agents`: the agent count that triggers the warning.
    pub large_run_agents: Option<u32>,
    /// `workflow.large_run.tokens`: the projected tokens that trigger it.
    pub large_run_tokens: Option<u64>,
}

impl WorkflowPreferences {
    /// The large-run thresholds, with each unset value at its default.
    pub fn thresholds(&self) -> crate::workflow::LargeRunThresholds {
        let defaults = crate::workflow::LargeRunThresholds::default();
        crate::workflow::LargeRunThresholds {
            agents: self.large_run_agents.unwrap_or(defaults.agents),
            tokens: self.large_run_tokens.unwrap_or(defaults.tokens),
        }
    }
}

/// What a selection does with the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMode {
    Manual,
    Select,
}

/// The subset of the CLI-owned `cli.json` the client honours.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliConfig {
    /// `theme.name`. v1 ships one palette, so any name maps to Console.
    pub theme: Option<String>,
    /// A model preference a user may write into `cli.json`.
    pub model: Option<String>,
    pub keybinds: BTreeMap<String, KeybindValue>,
    pub session: SessionPreferences,
    pub terminal: TerminalPreferences,
    pub workflow: WorkflowPreferences,
}

impl CliConfig {
    /// Parse a `cli.json` document. JSONC comments and trailing commas are
    /// accepted because the CLI writes with `jsonc-parser`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let value: serde_json::Value =
            serde_json::from_str(&strip_jsonc(text)).map_err(|error| error.to_string())?;
        let object = value
            .as_object()
            .ok_or_else(|| "the configuration root is not an object".to_string())?;
        Ok(Self {
            theme: object
                .get("theme")
                .and_then(|theme| theme.get("name"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            model: object
                .get("model")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            keybinds: object
                .get("keybinds")
                .and_then(serde_json::Value::as_object)
                .map(|keybinds| {
                    keybinds
                        .iter()
                        .filter_map(|(id, value)| {
                            keybind_value(value).map(|value| (id.clone(), value))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            session: parse_session(object.get("session")),
            terminal: parse_terminal(object.get("terminal")),
            workflow: parse_workflow(object.get("workflow")),
        })
    }

    pub fn keybind(&self, id: &str) -> Option<&KeybindValue> {
        self.keybinds.get(id)
    }

    /// The first chord of one id, for the keymap.
    pub fn chord(&self, id: &str) -> Option<&str> {
        self.keybind(id).and_then(KeybindValue::chord)
    }
}

fn parse_session(value: Option<&serde_json::Value>) -> SessionPreferences {
    let Some(session) = value.and_then(serde_json::Value::as_object) else {
        return SessionPreferences::default();
    };
    SessionPreferences {
        thinking: match session.get("thinking").and_then(serde_json::Value::as_str) {
            Some("show") => Some(true),
            Some("hide") => Some(false),
            _ => None,
        },
        grouping: match session.get("grouping").and_then(serde_json::Value::as_str) {
            Some("auto") => Some(Grouping::Auto),
            Some("none") => Some(Grouping::None),
            _ => None,
        },
        verbosity: match session.get("verbosity").and_then(serde_json::Value::as_str) {
            Some("low") => Some(Verbosity::Low),
            Some("medium") => Some(Verbosity::Medium),
            Some("high") => Some(Verbosity::High),
            _ => None,
        },
        markdown: match session.get("markdown").and_then(serde_json::Value::as_str) {
            Some("source") => Some(Markdown::Source),
            Some("rendered") => Some(Markdown::Rendered),
            _ => None,
        },
    }
}

fn parse_workflow(value: Option<&serde_json::Value>) -> WorkflowPreferences {
    let Some(large) = value
        .and_then(|workflow| workflow.get("large_run"))
        .and_then(serde_json::Value::as_object)
    else {
        return WorkflowPreferences::default();
    };
    WorkflowPreferences {
        large_run_agents: large
            .get("agents")
            .and_then(serde_json::Value::as_u64)
            .filter(|agents| *agents > 0)
            .and_then(|agents| u32::try_from(agents).ok()),
        large_run_tokens: large
            .get("tokens")
            .and_then(serde_json::Value::as_u64)
            .filter(|tokens| *tokens > 0),
    }
}

fn parse_terminal(value: Option<&serde_json::Value>) -> TerminalPreferences {
    let Some(terminal) = value.and_then(serde_json::Value::as_object) else {
        return TerminalPreferences::default();
    };
    TerminalPreferences {
        title: terminal.get("title").and_then(serde_json::Value::as_bool),
        copy: match terminal.get("copy").and_then(serde_json::Value::as_str) {
            Some("manual") => Some(CopyMode::Manual),
            Some("select") => Some(CopyMode::Select),
            _ => None,
        },
        kitty_keyboard: terminal
            .get("kitty_keyboard")
            .and_then(serde_json::Value::as_bool),
        emoji: terminal.get("emoji").and_then(serde_json::Value::as_bool),
        screen: terminal
            .get("screen")
            .and_then(serde_json::Value::as_str)
            .and_then(ScreenMode::parse),
    }
}

fn keybind_value(value: &serde_json::Value) -> Option<KeybindValue> {
    match value {
        serde_json::Value::Bool(false) => Some(KeybindValue::Disabled),
        serde_json::Value::Array(items) => Some(keybind_items(items)),
        serde_json::Value::String(text) => Some(keybind_text(text)),
        serde_json::Value::Object(_) => binding_item(value)
            .map(|chord| KeybindValue::Chords(vec![chord]))
            .or(Some(KeybindValue::Disabled)),
        _ => None,
    }
}

fn keybind_items(items: &[serde_json::Value]) -> KeybindValue {
    let chords: Vec<String> = items.iter().filter_map(binding_item).collect();
    if chords.is_empty() {
        return KeybindValue::Disabled;
    }
    KeybindValue::Chords(chords)
}

fn keybind_text(text: &str) -> KeybindValue {
    let chords: Vec<String> = text
        .split(',')
        .map(str::trim)
        .filter(|chord| !chord.is_empty() && !chord.eq_ignore_ascii_case("none"))
        .map(str::to_string)
        .collect();
    if chords.is_empty() {
        return KeybindValue::Disabled;
    }
    KeybindValue::Chords(chords)
}

/// One binding item: a chord string or a structured key stroke.
fn binding_item(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => {
            let text = text.trim();
            (!text.is_empty() && !text.eq_ignore_ascii_case("none")).then(|| text.to_string())
        }
        serde_json::Value::Object(binding) => {
            let key = binding.get("key")?;
            let (name, stroke) = match key {
                serde_json::Value::String(name) => (name.as_str(), binding),
                serde_json::Value::Object(stroke) => (stroke.get("name")?.as_str()?, stroke),
                _ => return None,
            };
            if name.eq_ignore_ascii_case("none") {
                return None;
            }
            let modifier =
                |name: &str| stroke.get(name).and_then(serde_json::Value::as_bool) == Some(true);
            let mut parts: Vec<&str> = Vec::new();
            for (modifier_name, part) in [
                ("ctrl", "ctrl"),
                ("shift", "shift"),
                ("meta", "alt"),
                ("super", "super"),
                ("hyper", "hyper"),
            ] {
                if modifier(modifier_name) {
                    parts.push(part);
                }
            }
            parts.push(name);
            Some(parts.join("+"))
        }
        _ => None,
    }
}

/// Remove JSONC comments and trailing commas outside strings.
pub fn strip_jsonc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for next in chars.by_ref() {
                    if star && next == '/' {
                        break;
                    }
                    star = next == '*';
                }
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    strip_trailing_commas(&out)
}

/// Drop a comma whose next non-whitespace character closes a container.
fn strip_trailing_commas(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = input.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }
        if ch != ',' {
            out.push(ch);
            continue;
        }
        let mut lookahead = chars.clone().map(|(_, next)| next);
        let closes = lookahead.find(|next| !next.is_whitespace());
        if matches!(closes, Some('}' | ']')) {
            continue;
        }
        out.push(ch);
    }
    out
}
