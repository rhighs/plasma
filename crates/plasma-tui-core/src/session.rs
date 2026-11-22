//! Session summaries and their running state.
//!
//! Streaming transcripts are kept per session in [`crate::transcript`]; this
//! module holds the small facts the switcher and status line need even for
//! sessions whose transcript is not loaded.

use plasma_protocol::{ModelRef, SessionInfo, TokenUsage};
use std::collections::BTreeMap;

/// Whether a session has local execution in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    Idle,
    Running,
}

/// The read model for one session.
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
    /// When the current run started, as far as the client knows.
    pub running_since: Option<f64>,
    /// The provider call is being retried.
    pub retrying: bool,
    /// The session metadata, where `/goal` keeps the goal.
    pub metadata: Option<serde_json::Value>,
    metadata_event_time: Option<f64>,
    /// The model the session runs, as the server reported it.
    pub model_ref: Option<ModelRef>,
    /// The directory the session works in.
    pub directory: Option<String>,
    /// That directory no longer exists.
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

/// Every session summary the client has seen.
#[derive(Debug, Clone, Default)]
pub struct Sessions {
    entries: BTreeMap<String, SessionSummary>,
    /// The switcher lists only the current directory's sessions.
    pub here_only: bool,
    loaded: bool,
    loading: bool,
    error: Option<String>,
}

impl Sessions {
    pub fn get(&self, session_id: &str) -> Option<&SessionSummary> {
        self.entries.get(session_id)
    }

    /// Mark a list read as in flight.
    pub fn begin(&mut self) {
        self.loading = true;
        self.error = None;
    }

    /// Apply a successful list read and record that a read has completed.
    pub fn succeed(&mut self) {
        self.loaded = true;
        self.loading = false;
        self.error = None;
    }

    /// Record a failed list read without dropping known summaries.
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

    /// Show an optimistic model switch until the next session read confirms it.
    pub fn set_model(&mut self, session_id: &str, model: ModelRef) {
        let entry = self
            .entries
            .entry(session_id.to_string())
            .or_insert_with(|| SessionSummary::new(session_id));
        entry.model = Some(model_slug(&model));
        entry.model_ref = Some(model);
    }

    /// Show an optimistic metadata change until the next session read.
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

    /// Show an optimistic title change until the next session read.
    pub fn set_title(&mut self, session_id: &str, title: String) {
        let entry = self
            .entries
            .entry(session_id.to_string())
            .or_insert_with(|| SessionSummary::new(session_id));
        entry.title = Some(title);
    }

    /// Insert or refresh a summary without dropping the local running state.
    pub fn insert(&mut self, info: &SessionInfo) {
        let mut summary = SessionSummary::from_info(info);
        if let Some(existing) = self.entries.get(&info.id) {
            summary.status = existing.status;
            summary.running_since = existing.running_since;
            summary.retrying = existing.retrying;
            summary.resumed_parent_id = existing.resumed_parent_id.clone();
            summary.metadata_event_time = existing.metadata_event_time;
            // An equal millisecond cannot establish that the read includes the event.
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

    /// Update token and cost accounting from a session fact.
    pub fn apply_usage(&mut self, session_id: &str, cost: f64, tokens: &TokenUsage) {
        let entry = self
            .entries
            .entry(session_id.to_string())
            .or_insert_with(|| SessionSummary::new(session_id));
        entry.cost = cost;
        entry.tokens = tokens.clone();
    }

    /// Add one finished step to a known session's totals, so the footer moves
    /// during a turn. The next session read replaces them with the server's.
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

    /// Stamp the run clock after a status change: a run starts at `at`, or at
    /// the session's last write when the start was not seen, and idle clears
    /// it with the retry.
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

    /// Summaries newest first, with the ID as a deterministic tie-breaker.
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

    /// Remove one summary, used when the server reports deletion.
    pub fn remove(&mut self, session_id: &str) -> Option<SessionSummary> {
        self.entries.remove(session_id)
    }
}

/// `provider/model#variant` back into a model reference.
pub fn parse_model_slug(slug: &str) -> Option<ModelRef> {
    let (provider, rest) = slug.split_once('/')?;
    let (id, variant) = match rest.rsplit_once('#') {
        Some((id, variant)) if !variant.is_empty() => (id, Some(variant.to_string())),
        _ => (rest, None),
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
