//! The facts the always-visible footer shows for the active session.

use crate::app::AppState;
use crate::goal::{self, GoalFooter};
use crate::session::model_slug;
use crate::transcript::MessageKind;
use plasma_protocol::{ModelInfo, TokenUsage};

/// Context fill above this percentage is a warning.
pub const CONTEXT_WARNING: f64 = 70.0;
/// Context fill above this percentage is critical.
pub const CONTEXT_CRITICAL: f64 = 90.0;

/// How full the context window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageLevel {
    Normal,
    Warning,
    Critical,
}

/// Host CPU, RAM and available workspace disk space, sampled by the TUI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemStats {
    pub cpu_percent: Option<u8>,
    pub memory_percent: Option<u8>,
    pub disk_available: Option<u64>,
}

/// The tokens the newest step left in context, against the model's window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUsage {
    pub used: u64,
    pub window: Option<u64>,
    /// The space the compaction buffer keeps free; `None` when unknown.
    pub free: Option<u64>,
}

impl ContextUsage {
    /// The fill percentage, when the window is known.
    pub fn percent(&self) -> Option<f64> {
        self.window
            .filter(|window| *window > 0)
            .map(|window| self.used as f64 * 100.0 / window as f64)
    }

    /// Where the next step compacts: the window less the buffer, as a
    /// percentage. This is the point the status bar marks, since a step that
    /// lands past it triggers a summary.
    pub fn compacts_at(&self) -> Option<f64> {
        let window = self.window.filter(|window| *window > 0)?;
        let free = self.free?;
        Some(window.saturating_sub(free) as f64 * 100.0 / window as f64)
    }

    pub fn level(&self) -> UsageLevel {
        match self.percent() {
            Some(percent) if percent > CONTEXT_CRITICAL => UsageLevel::Critical,
            Some(percent) if percent > CONTEXT_WARNING => UsageLevel::Warning,
            _ => UsageLevel::Normal,
        }
    }
}

/// One footer's worth of session facts.
#[derive(Debug, Clone, PartialEq)]
pub struct Footer {
    /// The root agent and the active or next session's model, with its effort
    /// as `#<level>` or `#default`; `None` when no model is chosen.
    pub model: Option<String>,
    pub no_model: bool,
    pub context: ContextUsage,
    pub input: u64,
    pub output: u64,
    /// The session's spend, when the server reported a non-zero cost.
    pub cost: Option<f64>,
    pub directory: Option<String>,
    pub branch: Option<String>,
    /// The session's goal; child sessions have none.
    pub goal: Option<GoalFooter>,
    pub fast: bool,
    pub system_stats: Option<SystemStats>,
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

    /// The footer for the active session. Usage comes from the session
    /// summary; the context fill comes from the newest step that reported
    /// tokens, which the stream keeps current during a turn.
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
        let mut ancestor = session_id;
        let mut visited = Vec::new();
        let mut agent = None;
        while let Some(id) = ancestor.filter(|id| !visited.contains(id)) {
            visited.push(id);
            let summary = self.sessions.get(id);
            agent = summary
                .and_then(|summary| summary.agent.as_deref())
                .or(agent);
            ancestor = summary
                .and_then(|summary| summary.parent_id.as_deref())
                .or_else(|| {
                    self.workflow
                        .tasks()
                        .find(|task| task.session_id.as_deref() == Some(id))
                        .map(|task| task.parent_id.as_str())
                });
        }
        let no_model = slug.is_none() && self.catalog.models.loaded;
        let model = slug.clone();
        let model = match (agent, model) {
            (Some(agent), Some(model)) => Some(format!("{agent} · {model}")),
            (Some(agent), None) => Some(agent.to_string()),
            (None, model) => model,
        };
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
            model,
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
            fast: self.session_flag("fast"),
            system_stats: self
                .system_stats
                .as_ref()
                .filter(|(directory, _, _)| self.location.directory() == Some(directory.as_str()))
                .map(|(_, stats, _)| *stats),
        }
    }
}

impl AppState {
    /// The tokens the server keeps free before a step compacts, for the
    /// model `slug`; `None` before the server said.
    fn compaction_buffer(&self, slug: Option<&str>) -> Option<u64> {
        let c = self.location.config.compaction?;
        match c.buffer_percent {
            Some(p) => Some(context_window(&self.catalog.models.items, slug)? / 100 * u64::from(p)),
            None => c.buffer,
        }
    }
}

/// The tokens one step leaves in the window: its prompt, cache and output.
pub fn context_tokens(tokens: &TokenUsage) -> u64 {
    input_tokens(tokens).saturating_add(count(tokens.output))
}

/// Input sent on one step, including the cached part of the prompt.
pub fn input_tokens(tokens: &TokenUsage) -> u64 {
    count(tokens.input)
        .saturating_add(count(tokens.cache.read))
        .saturating_add(count(tokens.cache.write))
}

/// The context window of a `provider/model#variant` slug.
pub fn context_window(models: &[ModelInfo], slug: Option<&str>) -> Option<u64> {
    let (provider, model) = slug?.split_once('/')?;
    let model = model.split('#').next().unwrap_or(model);
    models
        .iter()
        .find(|candidate| candidate.provider_id == provider && candidate.model_id == model)
        .map(|candidate| candidate.limit.context)
}

/// A token count as an integer; negative and non-finite values count as zero.
pub fn count(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rounded = value as u64;
    rounded
}
