//! Client-owned settings the `/settings` and `/theme` overlays change.
//!
//! The runtime stores them in the Rust-owned `state.json`; `cli.json` stays
//! read-only. An unset field leaves the `cli.json` value or detection in force.

use crate::config::ScreenMode;
use serde::{Deserialize, Serialize};

/// The colour tiers `/theme` offers, `auto` first.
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

/// The persisted settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// `fullscreen` or `inline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// Whether reasoning shows by default in a newly opened session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<bool>,
    /// One of the [`THEMES`] names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// `compact` (the default) or `full`: how an answer's tool calls show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<String>,
}

impl Settings {
    pub fn screen_mode(&self) -> Option<ScreenMode> {
        self.screen.as_deref().and_then(ScreenMode::parse)
    }

    /// Tool calls fold into one summary row per stretch of an answer.
    pub fn compact_tools(&self) -> bool {
        self.tools.as_deref() != Some("full")
    }

    /// The theme name, `auto` when unset or unknown.
    pub fn theme_name(&self) -> &str {
        self.theme
            .as_deref()
            .filter(|name| THEMES.iter().any(|(theme, _)| theme == name))
            .unwrap_or("auto")
    }
}

/// One row of the settings overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Screen,
    Thinking,
    Theme,
    Tools,
}

impl Setting {
    pub const ALL: [Setting; 4] = [
        Setting::Screen,
        Setting::Thinking,
        Setting::Theme,
        Setting::Tools,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Screen => "setting.screen",
            Self::Thinking => "setting.thinking",
            Self::Theme => "setting.theme",
            Self::Tools => "setting.tools",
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
        }
    }

    /// Every value the setting takes, in the order `←` `→` step through.
    pub fn choices(self) -> Vec<&'static str> {
        match self {
            Self::Screen => vec!["fullscreen", "inline"],
            Self::Thinking => vec!["shown", "hidden"],
            Self::Theme => THEMES.iter().map(|(name, _)| *name).collect(),
            Self::Tools => vec!["compact", "full"],
        }
    }
}

pub fn screen_label(mode: ScreenMode) -> &'static str {
    match mode {
        ScreenMode::Fullscreen => "fullscreen",
        ScreenMode::Inline => "inline",
    }
}

/// The theme `delta` steps from `current` in [`THEMES`], wrapping.
pub fn step_theme(current: &str, delta: isize) -> &'static str {
    let len = THEMES.len() as isize;
    let index = THEMES
        .iter()
        .position(|(name, _)| *name == current)
        .map_or(0, |index| (index as isize + delta).rem_euclid(len) as usize);
    THEMES[index].0
}
