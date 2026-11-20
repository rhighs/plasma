//! Pending prompts retained through admission until a receipt names their step.
//!
//! Rejection leaves the text on a retryable transcript line, independent of
//! what is currently in the editor.

use plasma_protocol::{InputIntent, InputReceipt, InputState};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PromptSubmission {
    #[default]
    Sending,
    Checking,
    Accepted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingPhase {
    Submitting,
    Checking,
    Steer,
    Queued,
    Preparing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPrompt {
    pub text: String,
    pub label: String,
    pub phase: PendingPhase,
    pub attachments: usize,
    pub intent: InputIntent,
}

pub(crate) fn intent(receipt: &InputReceipt) -> InputIntent {
    match receipt.actual_delivery {
        Some(plasma_protocol::InputDelivery::Steer) => InputIntent::Steer,
        Some(plasma_protocol::InputDelivery::NextTurn) => InputIntent::Queue,
        None => receipt.intent,
    }
}

pub(crate) fn phase(
    receipt: Option<&InputReceipt>,
    intent: InputIntent,
    submission: PromptSubmission,
) -> PendingPhase {
    match receipt.map(|receipt| receipt.state) {
        Some(InputState::Delivered) => PendingPhase::Preparing,
        Some(InputState::Consumed | InputState::Cancelled | InputState::Rejected) => {
            PendingPhase::Checking
        }
        Some(InputState::Admitted) | None
            if receipt.is_some() || submission == PromptSubmission::Accepted =>
        {
            if intent == InputIntent::Steer {
                PendingPhase::Steer
            } else {
                PendingPhase::Queued
            }
        }
        _ if submission == PromptSubmission::Sending => PendingPhase::Submitting,
        _ => PendingPhase::Checking,
    }
}

impl PendingPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Submitting => "submitting",
            Self::Checking => "checking delivery",
            Self::Steer => "steer next step",
            Self::Queued => "queued next turn",
            Self::Preparing => "preparing",
        }
    }
}

/// One prompt not yet consumed or rejected.
#[derive(Debug, Clone, PartialEq)]
pub struct OutboxEntry {
    pub client_id: String,
    /// The id the server records for the admitted prompt, unique across client
    /// processes.
    pub prompt_id: String,
    pub session_id: String,
    pub text: String,
    pub files: Vec<crate::AttachedFile>,
    /// Admission ordering. A completion naming an unknown client ID is stale.
    pub generation: u64,
    pub created: f64,
    pub intent: InputIntent,
    pub submission: PromptSubmission,
    /// Sent to an idle session: shown in the transcript, not the pending stack.
    pub direct: bool,
    pub(crate) saved_draft: bool,
}

/// Prompts waiting for a terminal delivery receipt.
#[derive(Debug, Clone, Default)]
pub struct Outbox {
    entries: BTreeMap<String, OutboxEntry>,
    next: u64,
    process: String,
}

/// The server id for one outbox entry. The server brands prompt ids as message
/// ids (`msg_`) and treats a reused id as a retry of the first admission, so the
/// id is stable for one entry. Client ids restart at 1 in every process, so the
/// process tag keeps two clients of one session apart.
pub fn prompt_id(process: &str, client_id: &str) -> String {
    format!("msg_tui{process}_{client_id}")
}

impl Outbox {
    /// Set the tag that makes this process's prompt ids unique.
    pub fn set_process(&mut self, process: String) {
        self.process = process;
    }

    pub fn enqueue(
        &mut self,
        session_id: &str,
        text: String,
        files: Vec<crate::AttachedFile>,
    ) -> OutboxEntry {
        self.next = self.next.saturating_add(1);
        let generation = self.next;
        let client_id = format!("local-{generation}");
        let entry = OutboxEntry {
            prompt_id: prompt_id(&self.process, &client_id),
            client_id: client_id.clone(),
            session_id: session_id.to_string(),
            text,
            files,
            generation,
            created: 0.0,
            intent: InputIntent::Steer,
            submission: PromptSubmission::Sending,
            direct: false,
            saved_draft: false,
        };
        self.entries.insert(client_id, entry.clone());
        entry
    }

    /// Acknowledge one admission. Returns `None` for an unknown (stale) ID.
    pub fn admit(&mut self, client_id: &str) -> Option<OutboxEntry> {
        self.entries.remove(client_id)
    }

    /// Roll back one admission.
    pub fn reject(&mut self, client_id: &str) -> Option<OutboxEntry> {
        self.entries.remove(client_id)
    }

    pub fn get_mut(&mut self, client_id: &str) -> Option<&mut OutboxEntry> {
        self.entries.get_mut(client_id)
    }

    pub fn pending(&self) -> impl Iterator<Item = &OutboxEntry> {
        self.entries.values()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, client_id: &str) -> bool {
        self.entries.contains_key(client_id)
    }
}
