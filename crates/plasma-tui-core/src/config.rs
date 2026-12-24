use plasma_protocol::{CompactionInfo, ConfigEntry, ModelSelector, ResourceSettings};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub loaded: bool,
    pub model: Option<String>,
    pub compaction: Option<CompactionInfo>,
    pub resources: Option<ResourceSettings>,
}

impl Config {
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
            if let Some(resources) = info.resources.as_deref() {
                self.resources = Some(resources.clone());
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeybindValue {
    Disabled,
    Chords(Vec<String>),
}

impl KeybindValue {
    pub fn chord(&self) -> Option<&str> {
        match self {
            Self::Disabled => None,
            Self::Chords(chords) => chords.first().map(String::as_str),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionPreferences {
    pub thinking: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalPreferences {
    pub title: Option<bool>,
    pub kitty_keyboard: Option<bool>,
    pub screen: Option<ScreenMode>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScreenMode {
    #[default]
    Fullscreen,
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliConfig {
    pub subagent_rows: Option<crate::settings::SubagentRows>,
    pub motion: Option<bool>,
    pub keybinds: BTreeMap<String, KeybindValue>,
    pub session: SessionPreferences,
    pub terminal: TerminalPreferences,
}

impl CliConfig {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut doc: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
        let table = match doc.remove("tui") {
            Some(toml::Value::Table(table)) => table,
            Some(_) => return Err("`tui` in config.toml is not a table".to_string()),
            None => toml::Table::new(),
        };
        Ok(Self {
            subagent_rows: table
                .get("subagent_rows")
                .and_then(|value| value.clone().try_into().ok()),
            motion: match table.get("motion").and_then(toml::Value::as_str) {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            },
            keybinds: table
                .get("keybinds")
                .and_then(toml::Value::as_table)
                .map(|keybinds| {
                    keybinds
                        .iter()
                        .filter_map(|(id, value)| {
                            keybind_value(value).map(|value| (id.clone(), value))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            session: parse_session(table.get("session")),
            terminal: parse_terminal(table.get("terminal")),
        })
    }

    pub fn keybind(&self, id: &str) -> Option<&KeybindValue> {
        self.keybinds.get(id)
    }

    pub fn chord(&self, id: &str) -> Option<&str> {
        self.keybind(id).and_then(KeybindValue::chord)
    }
}

fn parse_session(value: Option<&toml::Value>) -> SessionPreferences {
    let Some(session) = value.and_then(toml::Value::as_table) else {
        return SessionPreferences::default();
    };
    SessionPreferences {
        thinking: match session.get("thinking").and_then(toml::Value::as_str) {
            Some("show") => Some(true),
            Some("hide") => Some(false),
            _ => None,
        },
    }
}

fn parse_terminal(value: Option<&toml::Value>) -> TerminalPreferences {
    let Some(terminal) = value.and_then(toml::Value::as_table) else {
        return TerminalPreferences::default();
    };
    TerminalPreferences {
        title: terminal.get("title").and_then(toml::Value::as_bool),
        kitty_keyboard: terminal
            .get("kitty_keyboard")
            .and_then(toml::Value::as_bool),
        screen: terminal
            .get("screen")
            .and_then(toml::Value::as_str)
            .and_then(ScreenMode::parse),
    }
}

fn keybind_value(value: &toml::Value) -> Option<KeybindValue> {
    match value {
        toml::Value::Boolean(false) => Some(KeybindValue::Disabled),
        toml::Value::Array(items) => Some(keybind_items(items)),
        toml::Value::String(text) => Some(keybind_text(text)),
        toml::Value::Table(_) => binding_item(value)
            .map(|chord| KeybindValue::Chords(vec![chord]))
            .or(Some(KeybindValue::Disabled)),
        _ => None,
    }
}

fn keybind_items(items: &[toml::Value]) -> KeybindValue {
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

fn binding_item(value: &toml::Value) -> Option<String> {
    match value {
        toml::Value::String(text) => {
            let text = text.trim();
            (!text.is_empty() && !text.eq_ignore_ascii_case("none")).then(|| text.to_string())
        }
        toml::Value::Table(binding) => {
            let key = binding.get("key")?;
            let (name, stroke) = match key {
                toml::Value::String(name) => (name.as_str(), binding),
                toml::Value::Table(stroke) => (stroke.get("name")?.as_str()?, stroke),
                _ => return None,
            };
            if name.eq_ignore_ascii_case("none") {
                return None;
            }
            let modifier =
                |name: &str| stroke.get(name).and_then(toml::Value::as_bool) == Some(true);
            let mut parts: Vec<&str> = Vec::new();
            for (modifier_name, part) in [
                ("ctrl", "ctrl"),
                ("shift", "shift"),
                ("alt", "alt"),
                ("meta", "alt"),
                ("super", "super"),
                ("hyper", "hyper"),
            ] {
                if modifier(modifier_name) {
                    parts.push(part);
                }
            }
            let known = [
                "key", "name", "ctrl", "shift", "alt", "meta", "super", "hyper",
            ];
            for (k, v) in stroke {
                if v.as_bool() == Some(true) && !known.contains(&k.as_str()) {
                    parts.push(k);
                }
            }
            parts.push(name);
            Some(parts.join("+"))
        }
        _ => None,
    }
}
