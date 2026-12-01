//! Prompt submission, outbox admission, input receipts and history filtering.

use crate::app::{AppState, Notice};
use crate::composer::Mode;
use crate::msg::Effect;
use crate::overlay::Overlay;
use crate::slash::{self, tell};
use crate::transcript::{MessageKind, TranscriptMessage};
use plasma_protocol::{InboxUser, InputReceipt, InputState, SessionInfo, SessionMessage};

pub(super) fn session_create_failed(
    state: &mut AppState,
    text: String,
    message: &str,
) -> Vec<Effect> {
    state.creating = None;
    state.creating_intent = None;
    state.creating_since = None;
    let typed = state.composer.draft().to_owned();
    let restored = if typed.trim().is_empty() {
        text
    } else {
        format!("{text}\n{typed}")
    };
    state.composer.editor_mut().set_text(restored);
    state.set_notice(Notice::error(format!(
        "could not create a session: {message}"
    )));
    Vec::new()
}

pub(super) fn prompt_checking(state: &mut AppState, client_id: &str) -> Vec<Effect> {
    if let Some(entry) = state.composer.pending_mut(client_id) {
        entry.submission = crate::prompt::PromptSubmission::Checking;
    }
    Vec::new()
}

pub(super) fn submit_prompt(state: &mut AppState) -> Vec<Effect> {
    if state.composer.mode() == Mode::Prompt
        && let Some(effects) = slash::dispatch(state)
    {
        return effects;
    }
    let Some(session_id) = state.active_session.clone() else {
        // A fresh workspace has no session yet. Create one and admit the first
        // prompt into it; a shell command still needs the session's context,
        // so it keeps its draft and says so. The draft is
        // taken now, so a repeated Enter or text typed during the create can
        // neither create a second session nor resubmit the prompt.
        if state.creating.is_some() {
            return Vec::new();
        }
        let draft = state.composer.expand(state.composer.draft().trim());
        if draft.is_empty() {
            return Vec::new();
        }
        if state.composer.mode() == Mode::Shell {
            state.set_notice(Notice::info(
                "shell commands run in a session; send a prompt first".to_string(),
            ));
            return Vec::new();
        }
        state.composer.clear_draft();
        state.home_on = false;
        state.home_sel = None;
        state.home_return = None;
        state.home_return_rev = None;
        state.creating = Some(draft.clone());
        state.creating_intent = Some(state.composer.delivery());
        state.creating_since = Some(state.connection.now());
        state.notice = None;
        return vec![Effect::CreateSession {
            text: draft,
            agent: None,
            model: None,
        }];
    };
    if state.composer.mode() == Mode::Shell {
        let Some(command) = state.composer.take_for_command() else {
            return Vec::new();
        };
        let command = command.trim();
        let (command, background) = command
            .strip_prefix('&')
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map_or((command, false), |rest| (rest.trim_start(), true));
        if command.is_empty() {
            return Vec::new();
        }
        let now = state.connection.now();
        state
            .transcript
            .append_notice(&session_id, now, &format!("$ {command}"));
        return vec![Effect::RunShell {
            session_id,
            command: command.to_owned(),
            background,
        }];
    }
    let Some(submitted) = state.composer.submit(&session_id) else {
        return Vec::new();
    };
    state.clear_retry(&session_id);
    command_word_hint(state, &submitted.text);
    stamp_prompt(state, &submitted.client_id, state.connection.now());
    vec![Effect::AdmitPrompt {
        client_id: submitted.client_id,
        prompt_id: submitted.prompt_id,
        intent: submitted.intent,
        session_id,
        text: submitted.text,
        files: submitted.files,
    }]
}

/// Time a new prompt. With nothing running it skips the pending stack and
/// shows in the transcript at once.
fn stamp_prompt(state: &mut AppState, client_id: &str, now: f64) {
    let Some(entry) = state.composer.pending_mut(client_id) else {
        return;
    };
    entry.created = now;
    if state.sessions.is_running(&entry.session_id) {
        return;
    }
    entry.direct = true;
    let (session_id, id, text) = (
        entry.session_id.clone(),
        entry.prompt_id.clone(),
        entry.text.clone(),
    );
    state.transcript.admit(
        &session_id,
        TranscriptMessage {
            id,
            created: now,
            kind: MessageKind::User { text },
            local: false,
            revision: 0,
        },
    );
}

fn direct_prompt(state: &AppState, session_id: &str, id: &str) -> bool {
    state
        .composer
        .pending()
        .any(|entry| entry.direct && entry.session_id == session_id && entry.prompt_id == id)
}

/// A prompt of just `exit` stays a prompt, but the
/// operator most likely meant the command; say how to run it.
fn command_word_hint(state: &mut AppState, text: &str) {
    let word = text.trim();
    if word != "exit" {
        return;
    }
    tell(
        state,
        &format!("{word} was sent as a prompt; /{word} runs the command"),
    );
}

/// Select a freshly created session and admit the first prompt into it.
pub(super) fn session_created(
    state: &mut AppState,
    info: &SessionInfo,
    text: String,
) -> Vec<Effect> {
    state.sessions.insert(info);
    state.creating = None;
    let submitted_at = state
        .creating_since
        .take()
        .unwrap_or_else(|| state.connection.now());
    let intent = state
        .creating_intent
        .take()
        .unwrap_or_else(|| state.composer.delivery());
    state.notice = None;
    // The submitted prompt left the editor when the create was sent, so any
    // session-less draft is text typed while the create was in flight.
    let carried = state
        .active_session
        .is_none()
        .then(|| state.composer.editor().draft())
        .filter(|draft| !draft.is_empty());
    let mut effects = super::session::select_session(state, &info.id);
    if let Some(draft) = carried {
        state.composer.editor_mut().restore(draft);
    }
    if let Some((name, args)) = crate::composer::slash_command(&text).filter(|(name, _)| {
        crate::commands::find(name)
            .is_some_and(|spec| spec.scope == crate::commands::Scope::Kernel)
            || crate::composer::is_known_command(&state.catalog.commands.items, name)
            || crate::composer::is_known_skill(&state.catalog.skills.items, name)
    }) {
        effects.push(Effect::RunCommand {
            session_id: info.id.clone(),
            name: name.to_string(),
            text: args.to_string(),
        });
        return effects;
    }
    let mut submitted = state.composer.submit_text(&info.id, text);
    submitted.intent = intent;
    command_word_hint(state, &submitted.text);
    if let Some(entry) = state.composer.pending_mut(&submitted.client_id) {
        entry.intent = intent;
    }
    stamp_prompt(state, &submitted.client_id, submitted_at);
    effects.push(Effect::AdmitPrompt {
        client_id: submitted.client_id,
        prompt_id: submitted.prompt_id,
        intent: submitted.intent,
        session_id: info.id.clone(),
        text: submitted.text,
        files: submitted.files,
    });
    effects
}

pub(super) fn admit_prompt(state: &mut AppState, client_id: &str, item: &InboxUser) -> Vec<Effect> {
    if let Some(entry) = state.composer.pending_mut(client_id)
        && entry.session_id == item.session_id
        && entry.prompt_id == item.id
    {
        entry.submission = crate::prompt::PromptSubmission::Accepted;
    }
    Vec::new()
}

/// Maximum number of terminal input receipts retained for duplicate / race suppression.
const TERMINAL_RECEIPT_LIMIT: usize = 256;

fn receipt_terminal(receipt: &InputReceipt) -> bool {
    matches!(receipt.state, InputState::Cancelled | InputState::Rejected)
        || receipt.state == InputState::Consumed && receipt.first_step_id.is_some()
}

fn record_terminal_receipt(state: &mut AppState, id: String) {
    state.terminal_receipts.push_back(id);
    while state.terminal_receipts.len() > TERMINAL_RECEIPT_LIMIT {
        if let Some(oldest) = state.terminal_receipts.pop_front()
            && state
                .input_receipts
                .get(&oldest)
                .is_some_and(receipt_terminal)
        {
            state.input_receipts.remove(&oldest);
        }
    }
}

pub(super) fn apply_receipt(state: &mut AppState, receipt: InputReceipt) -> Vec<Effect> {
    let id = receipt.request_id.clone();
    if let Some(previous) = state.input_receipts.get(&id) {
        if previous.session_id != receipt.session_id {
            return Vec::new();
        }
        if previous.revision > receipt.revision || receipt_terminal(previous) {
            return finish_receipt(state, previous.clone());
        }
    }
    if state
        .composer
        .pending()
        .any(|entry| entry.prompt_id == id && entry.session_id != receipt.session_id)
        || state
            .queued
            .get(&id)
            .is_some_and(|item| item.session_id != receipt.session_id)
    {
        return Vec::new();
    }
    let terminal = receipt_terminal(&receipt);
    state.input_receipts.insert(id.clone(), receipt.clone());
    if !terminal {
        if !direct_prompt(state, &receipt.session_id, &id)
            && let Some(message) = state.transcript.message(&receipt.session_id, &id)
            && let MessageKind::User { text } = &message.kind
        {
            state
                .queued
                .entry(id.clone())
                .or_insert_with(|| crate::app::QueuedItem {
                    created: message.created,
                    files: Vec::new(),
                    session_id: receipt.session_id.clone(),
                    synthetic: false,
                    text: text.clone(),
                    description: None,
                    source: None,
                    status: None,
                });
            state.transcript.hide(&receipt.session_id, &id);
        }
        return Vec::new();
    }
    record_terminal_receipt(state, id);
    // Consumption may race the admission response or even the enqueued event.
    finish_receipt(state, receipt)
}

fn finish_receipt(state: &mut AppState, receipt: InputReceipt) -> Vec<Effect> {
    if !receipt_terminal(&receipt) {
        return Vec::new();
    }
    let id = &receipt.request_id;
    let queued = state.queued.remove(id);
    let local = state
        .composer
        .pending()
        .find(|entry| entry.prompt_id == *id && entry.session_id == receipt.session_id)
        .cloned();
    let message_id = id;
    if let Some(entry) = local {
        if receipt.state == InputState::Consumed {
            state.composer.admit(&entry.client_id);
            if state
                .transcript
                .message(&entry.session_id, message_id)
                .is_none()
            {
                state.transcript.admit(
                    &entry.session_id,
                    TranscriptMessage {
                        id: message_id.clone(),
                        created: state.connection.now(),
                        kind: MessageKind::User { text: entry.text },
                        local: false,
                        revision: 0,
                    },
                );
            }
            state.transcript.delivered(&entry.session_id, message_id);
            if let Some(step) = &receipt.first_step_id {
                state
                    .transcript
                    .place_before(&entry.session_id, message_id, step);
            }
        } else {
            let label = if receipt.state == InputState::Cancelled {
                "withdrawn"
            } else {
                "rejected"
            };
            let reason = receipt.reason.as_ref().map_or(label.to_string(), |reason| {
                format!("{label}: {}", reason.message)
            });
            return reject_prompt(state, &entry.client_id, &reason);
        }
    } else if receipt.state == InputState::Consumed {
        if let Some(item) = queued {
            if state
                .transcript
                .message(&item.session_id, message_id)
                .is_none()
            {
                state.transcript.admit(
                    &item.session_id,
                    TranscriptMessage {
                        id: message_id.clone(),
                        created: item.created,
                        kind: MessageKind::User { text: item.text },
                        local: false,
                        revision: 0,
                    },
                );
            }
            state.transcript.delivered(&item.session_id, message_id);
            if let Some(step) = &receipt.first_step_id {
                state
                    .transcript
                    .place_before(&item.session_id, message_id, step);
            }
        }
    } else {
        let text = queued.map(|item| item.text).or_else(|| {
            state
                .transcript
                .message(&receipt.session_id, id)
                .and_then(|message| {
                    if let MessageKind::User { text } = &message.kind {
                        Some(text.clone())
                    } else {
                        None
                    }
                })
        });
        if let Some(text) = text {
            state.transcript.remove(&receipt.session_id, id);
            let label = if receipt.state == InputState::Cancelled {
                "withdrawn"
            } else {
                "rejected"
            };
            let reason = receipt.reason.as_ref().map_or(label.to_string(), |reason| {
                format!("{label}: {}", reason.message)
            });
            state.transcript.append_rejection(
                &receipt.session_id,
                state.connection.now(),
                &text,
                &reason,
                Vec::new(),
                receipt.request_id,
            );
        }
    }
    Vec::new()
}

pub(super) fn history_messages(
    state: &mut AppState,
    session_id: &str,
    messages: &[SessionMessage],
) -> Vec<TranscriptMessage> {
    messages
        .iter()
        .filter_map(|wire| {
            let message = TranscriptMessage::from_wire(wire);
            let receipt = state
                .input_receipts
                .get(&message.id)
                .filter(|receipt| receipt.session_id == session_id);
            if receipt.is_some_and(|receipt| {
                matches!(receipt.state, InputState::Cancelled | InputState::Rejected)
            }) {
                return None;
            }
            let receipt = receipt.filter(|receipt| !receipt_terminal(receipt));
            let local = state
                .composer
                .pending()
                .find(|entry| entry.session_id == session_id && entry.prompt_id == message.id);
            let id = receipt
                .map(|receipt| receipt.request_id.clone())
                .or_else(|| local.map(|entry| entry.prompt_id.clone()))
                .or_else(|| {
                    state
                        .queued
                        .get(&message.id)
                        .filter(|item| !item.synthetic)
                        .map(|_| message.id.clone())
                });
            if let Some(id) = id
                && !direct_prompt(state, session_id, &id)
                && let MessageKind::User { text } = &message.kind
            {
                state.transcript.hide(session_id, &id);
                state
                    .queued
                    .entry(id)
                    .or_insert_with(|| crate::app::QueuedItem {
                        created: message.created,
                        files: Vec::new(),
                        session_id: session_id.to_string(),
                        synthetic: false,
                        text: text.clone(),
                        description: None,
                        source: None,
                        status: None,
                    });
            }
            Some(message)
        })
        .collect()
}

pub(super) fn reject_prompt(state: &mut AppState, client_id: &str, reason: &str) -> Vec<Effect> {
    let Some(entry) = state.composer.reject(client_id) else {
        return Vec::new();
    };
    state.queued.remove(&entry.prompt_id);
    state.transcript.remove(&entry.session_id, &entry.client_id);
    state.transcript.remove(&entry.session_id, &entry.prompt_id);
    let now = state.connection.now();
    let rejection = state.transcript.append_rejection(
        &entry.session_id,
        now,
        &entry.text,
        reason,
        entry.files,
        entry.prompt_id,
    );
    if !reason.contains("no model selected") {
        return Vec::new();
    }
    if state.catalog.models.loaded && !state.catalog.models.items.iter().any(|m| m.enabled) {
        state.set_notice(Notice::error(
            "no provider is connected: /connect chatgpt, or /connect <provider> <key>, then retry"
                .to_string(),
        ));
        return Vec::new();
    }
    state.model_retry = Some(rejection);
    state.set_notice(Notice::info("no model: /models".to_string()));
    super::overlay::push_overlay(state, Overlay::Models)
}

pub(super) fn retry_prompt(state: &mut AppState, rejection_id: &str) -> Vec<Effect> {
    let Some(session_id) = state.active_session.clone() else {
        return Vec::new();
    };
    let Some(message) = state.transcript.message(&session_id, rejection_id) else {
        return Vec::new();
    };
    let MessageKind::Rejected {
        text,
        files,
        prompt_id,
        ..
    } = &message.kind
    else {
        return Vec::new();
    };
    let submitted = state
        .composer
        .retry(&session_id, prompt_id, text.clone(), files.clone());
    state.transcript.remove(&session_id, rejection_id);
    stamp_prompt(state, &submitted.client_id, state.connection.now());
    vec![Effect::AdmitPrompt {
        client_id: submitted.client_id,
        prompt_id: submitted.prompt_id,
        intent: submitted.intent,
        session_id,
        text: submitted.text,
        files: submitted.files,
    }]
}
