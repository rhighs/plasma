use plasma_protocol::{ModelRef, SessionInfo, TokenUsage};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    Idle,
    Running,
}

#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub id: String,
    pub title: Option<String>,
    pub parent_id: Option<String>,
    pub resumed_parent_id: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub cost: f64,
    pub tokens: TokenUsage,
    pub updated: f64,
    pub status: SessionStatus,
    pub running_since: Option<f64>,
    pub retrying: bool,
    pub metadata: Option<serde_json::Value>,
    metadata_event_time: Option<f64>,
    pub model_ref: Option<ModelRef>,
    pub directory: Option<String>,
    pub missing: bool,
}

impl SessionSummary {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            title: None,
            parent_id: None,
            resumed_parent_id: None,
            agent: None,
            model: None,
            cost: 0.0,
            tokens: TokenUsage::default(),
            updated: 0.0,
            status: SessionStatus::Idle,
            running_since: None,
            retrying: false,
            metadata: None,
            metadata_event_time: None,
            model_ref: None,
            directory: None,
            missing: false,
        }
    }

    fn from_info(info: &SessionInfo) -> Self {
        Self {
            id: info.id.clone(),
            title: info.title.clone(),
            parent_id: info.parent_id.clone(),
            resumed_parent_id: info.resumed_parent_id.clone(),
            agent: info.agent.clone(),
            model: info.model.as_ref().map(model_slug),
            cost: info.cost,
            tokens: info.tokens.clone(),
            updated: info.time.updated,
            status: SessionStatus::Idle,
            running_since: None,
            retrying: false,
            metadata: info.metadata.clone(),
            metadata_event_time: None,
            model_ref: info.model.clone(),
            directory: Some(info.location.directory.clone()),
            missing: info.missing,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Sessions {
    entries: BTreeMap<String, SessionSummary>,
    pub here_only: bool,
    loaded: bool,
    loading: bool,
    error: Option<String>,
}

impl Sessions {
    pub fn get(&self, session_id: &str) -> Option<&SessionSummary> {
        self.entries.get(session_id)
    }

    pub fn begin(&mut self) {
        self.loading = true;
        self.error = None;
    }

    pub fn succeed(&mut self) {
        self.loaded = true;
        self.loading = false;
        self.error = None;
    }

    pub fn fail(&mut self, error: String) {
        self.loading = false;
        self.error = Some(error);
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_model(&mut self, session_id: &str, model: ModelRef) {
        let entry = self
            .entries
            .entry(session_id.to_string())
            .or_insert_with(|| SessionSummary::new(session_id));
        entry.model = Some(model_slug(&model));
        entry.model_ref = Some(model);
    }

    pub fn set_metadata(&mut self, session_id: &str, metadata: serde_json::Value) {
        let entry = self
            .entries
            .entry(session_id.to_string())
            .or_insert_with(|| SessionSummary::new(session_id));
        entry.metadata = Some(metadata);
        entry.metadata_event_time = None;
    }

    pub(crate) fn update_metadata(
        &mut self,
        session_id: &str,
        metadata: serde_json::Value,
        time: f64,
    ) {
        let entry = self
            .entries
            .entry(session_id.to_string())
            .or_insert_with(|| SessionSummary::new(session_id));
        entry.metadata = Some(metadata);
        entry.metadata_event_time = Some(time);
    }

    pub fn insert(&mut self, info: &SessionInfo) {
        let mut summary = SessionSummary::from_info(info);
        if let Some(existing) = self.entries.get(&info.id) {
            if info.usage_omitted {
                summary.cost = existing.cost;
                summary.tokens = existing.tokens.clone();
            }
            summary.status = existing.status;
            summary.running_since = existing.running_since;
            summary.retrying = existing.retrying;
            summary.resumed_parent_id = existing.resumed_parent_id.clone();
            summary.metadata_event_time = existing.metadata_event_time;
            if existing
                .metadata_event_time
                .is_some_and(|time| time >= info.time.updated)
            {
                summary.metadata = existing.metadata.clone();
            }
        }
        self.entries.insert(info.id.clone(), summary);
    }

    pub(crate) fn set_attachment(&mut self, id: &str, parent: Option<String>) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.resumed_parent_id = parent;
        }
    }

    pub fn add_usage(&mut self, session_id: &str, cost: f64, tokens: &TokenUsage) {
        let Some(entry) = self.entries.get_mut(session_id) else {
            return;
        };
        entry.cost += cost;
        entry.tokens.input += tokens.input;
        entry.tokens.output += tokens.output;
        entry.tokens.reasoning += tokens.reasoning;
        entry.tokens.cache.read += tokens.cache.read;
        entry.tokens.cache.write += tokens.cache.write;
    }

    pub fn set_status(&mut self, session_id: &str, status: SessionStatus) {
        let entry = self
            .entries
            .entry(session_id.to_string())
            .or_insert_with(|| SessionSummary::new(session_id));
        entry.status = status;
    }

    pub fn track_run(&mut self, session_id: &str, at: Option<f64>) {
        let Some(entry) = self.entries.get_mut(session_id) else {
            return;
        };
        match entry.status {
            SessionStatus::Running => {
                entry
                    .running_since
                    .get_or_insert(at.unwrap_or(entry.updated));
            }
            SessionStatus::Idle => {
                entry.running_since = None;
                entry.retrying = false;
            }
        }
    }

    pub fn set_retrying(&mut self, session_id: &str, retrying: bool) {
        if let Some(entry) = self.entries.get_mut(session_id) {
            entry.retrying = retrying;
        }
    }

    pub fn status(&self, session_id: &str) -> Option<SessionStatus> {
        self.entries.get(session_id).map(|entry| entry.status)
    }

    pub fn is_running(&self, session_id: &str) -> bool {
        self.status(session_id) == Some(SessionStatus::Running)
    }

    pub fn iter(&self) -> impl Iterator<Item = &SessionSummary> {
        self.entries.values()
    }

    pub fn summaries(&self) -> Vec<&SessionSummary> {
        let mut summaries: Vec<&SessionSummary> = self.entries.values().collect();
        summaries.sort_by(|left, right| {
            right
                .updated
                .total_cmp(&left.updated)
                .then_with(|| left.id.cmp(&right.id))
        });
        summaries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub fn parse_model_slug(slug: &str) -> Option<ModelRef> {
    let (provider, rest) = slug.split_once('/')?;
    let (id, variant) = match rest.rsplit_once('#') {
        Some((_, "")) => return None,
        Some((id, variant)) => (id, Some(variant.to_string())),
        None => (rest, None),
    };
    (!provider.is_empty() && !id.is_empty()).then(|| ModelRef {
        id: id.to_string(),
        provider_id: provider.to_string(),
        variant,
    })
}

pub fn model_slug(model: &ModelRef) -> String {
    match &model.variant {
        Some(variant) => format!("{}/{}#{variant}", model.provider_id, model.id),
        None => format!("{}/{}", model.provider_id, model.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_model_slug_rejects_trailing_hash() {
        assert_eq!(parse_model_slug("openai/gpt-5#"), None);
        assert_eq!(parse_model_slug("openai/#high"), None);
        assert_eq!(
            parse_model_slug("openai/gpt-5#high"),
            Some(ModelRef {
                provider_id: "openai".to_owned(),
                id: "gpt-5".to_owned(),
                variant: Some("high".to_owned()),
            })
        );
        assert_eq!(
            parse_model_slug("openai/gpt-5"),
            Some(ModelRef {
                provider_id: "openai".to_owned(),
                id: "gpt-5".to_owned(),
                variant: None,
            })
        );
    }
}
