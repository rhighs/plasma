//! Prompt admission: the optimistic outbox.
//!
//! Submitting inserts a stable client ID before the server acknowledges the
//! prompt. A rejection removes the optimistic row and leaves the text on the
//! rejection line, so retry never depends on what is currently in the editor.

use std::collections::BTreeMap;

/// One proposed prompt that the server has not acknowledged yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEntry {
    pub client_id: String,
    /// The id the server records for the admitted prompt, unique across client
    /// processes.
    pub prompt_id: String,
    pub session_id: String,
    pub text: String,
    /// Admission ordering. A completion naming an unknown client ID is stale.
    pub generation: u64,
}

/// Proposals waiting for an admission response.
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

    pub fn enqueue(&mut self, session_id: &str, text: String) -> OutboxEntry {
        self.next = self.next.saturating_add(1);
        let generation = self.next;
        let client_id = format!("local-{generation}");
        let entry = OutboxEntry {
            prompt_id: prompt_id(&self.process, &client_id),
            client_id: client_id.clone(),
            session_id: session_id.to_string(),
            text,
            generation,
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
