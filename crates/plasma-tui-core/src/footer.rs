use crate::app::AppState;
use crate::goal::{self, GoalFooter};
use crate::session::model_slug;
use crate::transcript::MessageKind;
use plasma_protocol::{ModelInfo, TokenUsage};

pub const CONTEXT_WARNING: f64 = 70.0;
pub const CONTEXT_CRITICAL: f64 = 90.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageLevel {
    Normal,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemStats {
    pub cpu_percent: Option<u8>,
    pub memory_percent: Option<u8>,
    pub disk_available: Option<u64>,
    pub disk_total: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUsage {
    pub used: u64,
    pub window: Option<u64>,
    pub free: Option<u64>,
}

impl ContextUsage {
    pub fn percent(&self) -> Option<f64> {
        self.window
            .filter(|window| *window > 0)
            .map(|window| self.used as f64 * 100.0 / window as f64)
    }

    pub fn level(&self) -> UsageLevel {
        match self.percent() {
            Some(percent) if percent > CONTEXT_CRITICAL => UsageLevel::Critical,
            Some(percent) if percent > CONTEXT_WARNING => UsageLevel::Warning,
            _ => UsageLevel::Normal,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Footer {
    pub model: Option<String>,
    pub no_model: bool,
    pub context: ContextUsage,
    pub input: u64,
    pub output: u64,
    pub cost: Option<f64>,
    pub directory: Option<String>,
    pub branch: Option<String>,
    pub goal: Option<GoalFooter>,
    pub system_stats: Option<SystemStats>,
    pub resources: Option<plasma_protocol::ResourceStatus>,
}

impl AppState {
    fn with_effort(&self, slug: String) -> String {
        if slug.contains('#') {
            return slug;
        }
        let Some((provider, model)) = slug.split_once('/') else {
            return slug;
        };
        let Some(item) = self
            .catalog
            .models
            .items
            .iter()
            .find(|item| item.provider_id == provider && item.model_id == model)
            .filter(|item| !item.variants.is_empty())
        else {
            return slug;
        };
        match item.variants.iter().find(|variant| variant.default) {
            Some(variant) => format!("{slug}#{}", variant.id),
            None => slug,
        }
    }

    pub fn footer(&self) -> Footer {
        let session_id = self.active_session();
        let summary = session_id.and_then(|session_id| self.sessions.get(session_id));
        let newest = session_id.and_then(|session_id| {
            self.transcript
                .messages(session_id)
                .iter()
                .rev()
                .find_map(|message| match &message.kind {
                    MessageKind::Assistant(assistant) if assistant.tokens.is_some() => {
                        Some(assistant.as_ref())
                    }
                    _ => None,
                })
        });
        let step_model = newest.and_then(|assistant| assistant.model.as_ref().map(model_slug));
        let selected = match session_id {
            Some(_) => summary
                .and_then(|summary| summary.model.clone())
                .or_else(|| step_model.clone()),
            None => match &self.model_selection {
                Some(selection) => selection.model.as_ref().map(model_slug),
                None => self.location.config.model.clone(),
            },
        };
        let slug = selected.map(|slug| self.with_effort(slug));
        let context_model = step_model.as_deref().or(slug.as_deref());
        let no_model = slug.is_none() && self.catalog.models.loaded;
        let used = newest
            .and_then(|assistant| assistant.tokens.as_ref())
            .map_or(0, context_tokens);
        Footer {
            context: ContextUsage {
                used,
                window: context_window(&self.catalog.models.items, context_model),
                free: self.compaction_buffer(context_model),
            },
            no_model,
            model: slug,
            input: summary.map_or(0, |summary| count(summary.tokens.input)),
            output: summary.map_or(0, |summary| count(summary.tokens.output)),
            cost: summary
                .map(|summary| summary.cost)
                .filter(|cost| *cost > 0.0),
            directory: self.location.directory().map(str::to_string),
            branch: self.location.branch.clone(),
            goal: summary
                .filter(|summary| summary.parent_id.is_none())
                .and_then(|summary| goal::footer(summary.metadata.as_ref())),
            system_stats: self
                .system_stats
                .as_ref()
                .filter(|(directory, _, _)| self.location.directory() == Some(directory.as_str()))
                .map(|(_, stats, _)| *stats),
            resources: self.resource_status.clone(),
        }
    }
}

impl AppState {
    fn compaction_buffer(&self, slug: Option<&str>) -> Option<u64> {
        let c = self.location.config.compaction?;
        if let Some(at) = c.at {
            let w = context_window(&self.catalog.models.items, slug)?;
            return Some(w.saturating_sub(w / 100 * u64::from(at.min(100))));
        }
        match c.buffer_percent {
            Some(p) => Some(context_window(&self.catalog.models.items, slug)? / 100 * u64::from(p)),
            None => c.buffer,
        }
    }
}

pub fn context_tokens(tokens: &TokenUsage) -> u64 {
    input_tokens(tokens).saturating_add(count(tokens.output))
}

pub fn input_tokens(tokens: &TokenUsage) -> u64 {
    count(tokens.input)
        .saturating_add(count(tokens.cache.read))
        .saturating_add(count(tokens.cache.write))
}

pub fn context_window(models: &[ModelInfo], slug: Option<&str>) -> Option<u64> {
    let (provider, model) = slug?.split_once('/')?;
    let model = model.split('#').next().unwrap_or(model);
    models
        .iter()
        .find(|candidate| candidate.provider_id == provider && candidate.model_id == model)
        .map(|candidate| candidate.limit.context)
}

pub fn count(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    value as u64
}

pub fn token_count(value: u64) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    let units = [(1_000.0, "k"), (1_000_000.0, "m"), (1_000_000_000.0, "b")];
    let value = value as f64;
    for (index, (scale, suffix)) in units.iter().enumerate() {
        let scaled = (value / scale * 10.0).round() / 10.0;
        if scaled < 1_000.0 || index == units.len() - 1 {
            let text = format!("{scaled:.1}");
            return format!("{}{suffix}", text.replacen(".0", "", 1));
        }
    }
    value.to_string()
}
