use crate::app::AppState;
use crate::config::ScreenMode;
use crate::goal::GoalState;
use crate::settings::screen_label;
use crate::slash::{current_model, default_effort, efforts};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeState {
    pub text: String,
    pub on: Option<bool>,
}

impl ModeState {
    fn flag(on: bool) -> Self {
        Self {
            text: if on { "on" } else { "off" }.to_string(),
            on: Some(on),
        }
    }

    fn value(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            on: None,
        }
    }
}

impl AppState {
    pub(crate) fn session_flag(&self, key: &str) -> bool {
        self.active_session()
            .and_then(|id| self.sessions.get(id))
            .and_then(|summary| summary.metadata.as_ref()?.get(key)?.as_bool())
            .unwrap_or(false)
    }

    /// The shown session is a stem's run, which only the stem writes to.
    pub fn stem_run(&self) -> bool {
        self.active_session()
            .and_then(|id| self.sessions.get(id))
            .and_then(|summary| summary.metadata.as_ref())
            .is_some_and(|m| m.get("stem").is_some())
    }

    pub fn reasoning_shown(&self) -> bool {
        match self.active_session() {
            Some(id) => self.overlays.reasoning_visible(id),
            None => self.settings.thinking.unwrap_or(true),
        }
    }

    pub fn modes(&self) -> Vec<(&'static str, ModeState)> {
        let footer = self.footer();
        let effort = current_model(self).map(|model| {
            let loaded = self.catalog.models.loaded;
            match (&model.variant, efforts(self, &model).is_empty() && loaded) {
                (_, true) => ModeState::value("none"),
                (Some(level), _) => ModeState::value(level.clone()),
                (None, _) => ModeState::value(match default_effort(self, &model) {
                    Some(level) => format!("{level} (default)"),
                    None => "default".to_string(),
                }),
            }
        });
        let model = footer
            .model
            .as_deref()
            .map(|text| text.rsplit(" · ").next().unwrap_or(text).to_string());
        let agent = self
            .active_session()
            .and_then(|id| self.sessions.get(id))
            .and_then(|summary| summary.agent.clone());
        let goal = match &footer.goal {
            Some(goal) if goal.state == GoalState::Active => ModeState {
                text: goal.text.clone(),
                on: Some(true),
            },
            Some(goal) => ModeState::value(format!(
                "{}: {}",
                if goal.state == GoalState::Paused {
                    "paused"
                } else {
                    "done"
                },
                goal.text
            )),
            None => ModeState::flag(false),
        };
        let mut rows = vec![
            ("fast", ModeState::flag(footer.fast)),
            ("ultracode", ModeState::flag(self.session_flag("ultracode"))),
            ("goal", goal),
            ("theme", ModeState::value(self.settings.theme_name())),
            ("mode", ModeState::value(screen_label(self.screen))),
            (
                "fullscreen",
                ModeState::flag(self.screen == ScreenMode::Fullscreen),
            ),
            ("inline", ModeState::flag(self.screen == ScreenMode::Inline)),
        ];
        if let Some(effort) = effort {
            rows.push(("effort", effort));
        }
        if let Some(model) = model {
            rows.push(("models", ModeState::value(model)));
        }
        if let Some(agent) = agent {
            rows.push(("agents", ModeState::value(agent)));
        }
        rows
    }
}
