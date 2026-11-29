//! Configuration the client reads.
//!
//! [`Config`] is the server's location-scoped configuration. [`CliConfig`] is
//! `[tui]` in `config.toml`, parsed here and never written: the user remains its
//! only writer. Unknown keys, including keybind ids the old renderer retired,
//! are ignored so an existing file always loads.

use plasma_protocol::{CompactionInfo, ConfigEntry, ModelSelector, PermissionMode};
use std::collections::BTreeMap;

/// The subset of `config` the TUI uses.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Whether a read has completed at least once.
    pub loaded: bool,
    pub model: Option<String>,
    pub compaction: Option<CompactionInfo>,
    pub permission_mode: PermissionMode,
}

impl Config {
    /// Apply one successful `config.get` response. The last document wins.
    pub fn apply(&mut self, entries: &[ConfigEntry]) {
        self.loaded = true;
        for entry in entries {
            let ConfigEntry::Document { info, .. } = entry else {
                continue;
            };
            if let Some(model) = &info.model {
                self.model = Some(selector_slug(model));
            }
            if info.compaction.is_some() {
                self.compaction = info.compaction;
            }
            if let Some(mode) = info.permission_mode {
                self.permission_mode = mode;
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

/// One key binding from `[tui]`, reduced to the chord spellings the client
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

/// Transcript preferences carried by `session` in `[tui]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionPreferences {
    /// `session.thinking`: show or hide reasoning by default.
    pub thinking: Option<bool>,
}

/// Terminal integration preferences carried by `terminal` in `[tui]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalPreferences {
    /// `terminal.title`: update the window title.
    pub title: Option<bool>,
    /// `terminal.kitty_keyboard`: request the Kitty keyboard protocol.
    pub kitty_keyboard: Option<bool>,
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

/// The subset of `[tui]` in `config.toml` the client honours.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliConfig {
    pub keybinds: BTreeMap<String, KeybindValue>,
    pub session: SessionPreferences,
    pub terminal: TerminalPreferences,
}

impl CliConfig {
    /// Parse the `[tui]` table of a `config.toml` document.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut doc: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
        let value = match doc.remove("tui") {
            Some(tui) => serde_json::to_value(tui).map_err(|error| error.to_string())?,
            None => serde_json::Value::Object(serde_json::Map::new()),
        };
        let object = value
            .as_object()
            .ok_or_else(|| "`tui` in config.toml is not a table".to_string())?;
        Ok(Self {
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
    }
}

fn parse_terminal(value: Option<&serde_json::Value>) -> TerminalPreferences {
    let Some(terminal) = value.and_then(serde_json::Value::as_object) else {
        return TerminalPreferences::default();
    };
    TerminalPreferences {
        title: terminal.get("title").and_then(serde_json::Value::as_bool),
        kitty_keyboard: terminal
            .get("kitty_keyboard")
            .and_then(serde_json::Value::as_bool),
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
