use crate::config::ScreenMode;
use plasma_protocol::{ResourceSettingsPatch, SkillSettingsPatch};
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
    pub motion: Option<bool>,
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
    Motion,
    Tools,
    SubagentRows,
}

impl Setting {
    pub const ALL: [Setting; 6] = [
        Setting::Screen,
        Setting::Thinking,
        Setting::Theme,
        Setting::Motion,
        Setting::Tools,
        Setting::SubagentRows,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Screen => "setting.screen",
            Self::Thinking => "setting.thinking",
            Self::Theme => "setting.theme",
            Self::Motion => "setting.motion",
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
            Self::Motion => "motion",
            Self::Tools => "tool calls",
            Self::SubagentRows => "subagent rows",
        }
    }

    pub fn choices(self) -> Vec<&'static str> {
        match self {
            Self::Screen => vec!["fullscreen", "inline"],
            Self::Thinking => vec!["shown", "hidden"],
            Self::Theme => THEMES.iter().map(|(name, _)| *name).collect(),
            Self::Motion => vec!["on", "off"],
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsCustom {
    pub compact_at: Option<u8>,
    pub resource_memory: Option<String>,
    pub resource_cpu: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pending<T> {
    pub val: T,
    count: usize,
}

impl<T: Default> Pending<T> {
    pub(crate) fn request(&mut self) -> &mut T {
        self.count += 1;
        &mut self.val
    }

    pub(crate) fn settle(&mut self) {
        self.count = self.count.saturating_sub(1);
        if self.count == 0 {
            self.val = T::default();
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingSettings {
    pub skills: Pending<SkillSettingsPatch>,
    pub compact_at: Pending<Option<u8>>,
    pub resources: Pending<ResourceSettingsPatch>,
}

pub const COMPACT_AT: [u8; 6] = [60, 70, 80, 85, 90, 95];

pub fn compact_at_choices(custom: Option<u8>) -> Vec<u8> {
    let mut list = COMPACT_AT.to_vec();
    if let Some(val) = custom
        && !list.contains(&val)
    {
        let pos = list.iter().position(|p| *p > val).unwrap_or(list.len());
        list.insert(pos, val);
    }
    list
}

pub fn step_compact_at(cur: Option<u8>, delta: isize) -> u8 {
    step_compact_at_with_custom(cur, None, delta)
}

pub fn step_compact_at_with_custom(cur: Option<u8>, custom: Option<u8>, delta: isize) -> u8 {
    let effective = cur
        .filter(|v| !COMPACT_AT.contains(v))
        .or_else(|| custom.filter(|v| !COMPACT_AT.contains(v)));
    let list = compact_at_choices(effective);
    let len = list.len() as isize;
    let i = cur
        .and_then(|v| list.iter().position(|p| *p == v))
        .or_else(|| list.iter().position(|p| *p == 80))
        .unwrap_or(0) as isize;
    list[(i + delta).rem_euclid(len) as usize]
}

pub const RESOURCE_MEMORY: [&str; 7] = ["50%", "60%", "70%", "75%", "80%", "85%", "90%"];
pub const RESOURCE_CPU: [&str; 7] = ["25%", "50%", "60%", "70%", "80%", "90%", "100%"];

fn parse_percent(value: &str) -> Option<f64> {
    value
        .strip_suffix('%')
        .and_then(|num| num.trim().parse::<f64>().ok())
        .filter(|pct| pct.is_finite())
}

fn budget_choices(presets: &[&str], custom: Option<&str>) -> Vec<String> {
    let mut list: Vec<String> = presets.iter().map(|v| (*v).to_owned()).collect();
    let Some(val) = custom.map(str::trim).filter(|v| !v.is_empty()) else {
        return list;
    };
    if list.iter().any(|existing| existing == val) {
        return list;
    }
    if let Some(pct) = parse_percent(val) {
        let pos = list
            .iter()
            .position(|existing| parse_percent(existing).is_some_and(|p| p > pct))
            .unwrap_or(list.len());
        list.insert(pos, val.to_owned());
    } else {
        list.insert(0, val.to_owned());
    }
    list
}

fn step_budget(
    presets: &[&str],
    default_preset: &str,
    cur: &str,
    custom: Option<&str>,
    delta: isize,
) -> String {
    let cur = cur.trim();
    let effective = (!cur.is_empty() && !presets.contains(&cur))
        .then_some(cur)
        .or_else(|| {
            custom
                .map(str::trim)
                .filter(|v| !v.is_empty() && !presets.contains(v))
        });
    let list = budget_choices(presets, effective);
    let len = list.len() as isize;
    let i = list
        .iter()
        .position(|v| v == cur)
        .or_else(|| list.iter().position(|v| v == default_preset))
        .unwrap_or(0) as isize;
    list[(i + delta).rem_euclid(len) as usize].clone()
}

pub fn resource_memory_choices(custom: Option<&str>) -> Vec<String> {
    budget_choices(&RESOURCE_MEMORY, custom)
}

pub fn resource_cpu_choices(custom: Option<&str>) -> Vec<String> {
    budget_choices(&RESOURCE_CPU, custom)
}

pub fn step_resource_memory(cur: &str, delta: isize) -> String {
    step_resource_memory_with_custom(cur, None, delta)
}

pub fn step_resource_memory_with_custom(cur: &str, custom: Option<&str>, delta: isize) -> String {
    step_budget(&RESOURCE_MEMORY, "75%", cur, custom, delta)
}

pub fn step_resource_cpu(cur: &str, delta: isize) -> String {
    step_resource_cpu_with_custom(cur, None, delta)
}

pub fn step_resource_cpu_with_custom(cur: &str, custom: Option<&str>, delta: isize) -> String {
    step_budget(&RESOURCE_CPU, "80%", cur, custom, delta)
}

pub fn format_cpu_budget(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.ends_with('%') {
        return trimmed.to_owned();
    }
    if let Ok(cores) = trimmed.parse::<f64>()
        && cores.is_finite()
        && cores > 0.0
    {
        let unit = if (cores - 1.0).abs() < f64::EPSILON {
            "core"
        } else {
            "cores"
        };
        return format!("{trimmed} {unit}");
    }
    trimmed.to_owned()
}
