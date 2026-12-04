use crate::config::ScreenMode;
use serde::{Deserialize, Serialize};

pub const THEMES: &[(&str, &str)] = &[
    (
        "auto",
        "detect from PLASMA_COLOR, NO_COLOR, COLORTERM and TERM",
    ),
    ("truecolor", "24-bit colour"),
    ("256", "xterm-256 colours"),
    ("16", "the 16 ANSI colours"),
    ("mono", "no colour; bold and italic stay"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubagentRows {
    Fit,
    #[serde(untagged)]
    Limit(std::num::NonZeroU32),
}

impl std::str::FromStr for SubagentRows {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "fit" => Ok(Self::Fit),
            value => value
                .parse()
                .map(Self::Limit)
                .map_err(|_| "enter fit or a positive row limit"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_rows: Option<SubagentRows>,
}

impl Settings {
    pub fn screen_mode(&self) -> Option<ScreenMode> {
        self.screen.as_deref().and_then(ScreenMode::parse)
    }

    pub fn compact_tools(&self) -> bool {
        self.tools.as_deref() != Some("full")
    }

    pub fn theme_name(&self) -> &str {
        self.theme
            .as_deref()
            .filter(|name| THEMES.iter().any(|(theme, _)| theme == name))
            .unwrap_or("auto")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Screen,
    Thinking,
    Theme,
    Tools,
    SubagentRows,
}

impl Setting {
    pub const ALL: [Setting; 5] = [
        Setting::Screen,
        Setting::Thinking,
        Setting::Theme,
        Setting::Tools,
        Setting::SubagentRows,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Screen => "setting.screen",
            Self::Thinking => "setting.thinking",
            Self::Theme => "setting.theme",
            Self::Tools => "setting.tools",
            Self::SubagentRows => "setting.subagent_rows",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|setting| setting.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Screen => "screen",
            Self::Thinking => "reasoning",
            Self::Theme => "theme",
            Self::Tools => "tool calls",
            Self::SubagentRows => "subagent rows",
        }
    }

    pub fn choices(self) -> Vec<&'static str> {
        match self {
            Self::Screen => vec!["fullscreen", "inline"],
            Self::Thinking => vec!["shown", "hidden"],
            Self::Theme => THEMES.iter().map(|(name, _)| *name).collect(),
            Self::Tools => vec!["compact", "full"],
            Self::SubagentRows => vec![],
        }
    }
}

pub fn screen_label(mode: ScreenMode) -> &'static str {
    match mode {
        ScreenMode::Fullscreen => "fullscreen",
        ScreenMode::Inline => "inline",
    }
}

pub fn step_theme(current: &str, delta: isize) -> &'static str {
    let len = THEMES.len() as isize;
    let index = THEMES
        .iter()
        .position(|(name, _)| *name == current)
        .map_or(0, |index| (index as isize + delta).rem_euclid(len) as usize);
    THEMES[index].0
}

pub const COMPACT_AT: [u8; 6] = [60, 70, 80, 85, 90, 95];

pub fn step_compact_at(cur: Option<u8>, delta: isize) -> u8 {
    let len = COMPACT_AT.len() as isize;
    let i = COMPACT_AT.iter().position(|p| Some(*p) == cur).unwrap_or(2) as isize;
    COMPACT_AT[(i + delta).rem_euclid(len) as usize]
}

pub const RESOURCE_MEMORY: [&str; 7] = ["50%", "60%", "70%", "75%", "80%", "85%", "90%"];
pub const RESOURCE_CPU: [&str; 7] = ["25%", "50%", "60%", "70%", "80%", "90%", "100%"];

pub fn step_resource_memory(cur: &str, delta: isize) -> String {
    let len = RESOURCE_MEMORY.len() as isize;
    let i = RESOURCE_MEMORY.iter().position(|v| *v == cur).unwrap_or(3) as isize;
    RESOURCE_MEMORY[(i + delta).rem_euclid(len) as usize].to_owned()
}

pub fn step_resource_cpu(cur: &str, delta: isize) -> String {
    let len = RESOURCE_CPU.len() as isize;
    let i = RESOURCE_CPU.iter().position(|v| *v == cur).unwrap_or(4) as isize;
    RESOURCE_CPU[(i + delta).rem_euclid(len) as usize].to_owned()
}
