//! Event stream reduction and wire payload decoding.

use super::composer::apply_receipt;
use super::connected;
use super::session::{
    fetch_newest, fetch_task_requests, learn_parent, live_status, sync_attachment,
};
use crate::app::{AppState, Notice, RetryClock};
use crate::msg::Effect;
use crate::session::SessionStatus;
use crate::transcript::TranscriptMessage;
use crate::transcript::{MESSAGE_WINDOW, MessageKind, SkillLoadStatus, ToolInput, ToolStatus};
use plasma_protocol::{
    Event, FinishReason, FormInfo, ModelRef, PermissionRequest, StructuredError, TaskInfo,
    TaskStatus, TokenUsage, ToolContent,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn record_step_usage(
    state: &mut AppState,
    event: &Event,
    session_id: &str,
    tokens: Option<&TokenUsage>,
) {
    if let Some(durable) = event
        .durable
        .as_ref()
        .filter(|d| d.aggregate_id == session_id)
    {
        state.tasks.record_step(session_id, durable.seq, tokens);
    }
}

pub(super) fn reduce_event(state: &mut AppState, event: &Event) -> Vec<Effect> {
    match event.event_type.as_str() {
        "session.activity" => {
            if let Some(data) = decode::<ActivityNote>(state, event)
                && event.durable.is_none()
            {
                let text = data.text.trim();
                if text.is_empty() {
                    state.activity.remove(&data.session_id);
                } else {
                    state.activity.insert(data.session_id, text.to_owned());
                }
            }
            Vec::new()
        }
        "session.todo" => {
            if let Some(data) = decode::<TodoNote>(state, event) {
                if data.todos.is_empty() {
                    state.todos.remove(&data.session_id);
                } else {
                    state.todos.insert(data.session_id, data.todos);
                }
            }
            Vec::new()
        }
        "session.prompt.suggested" => {
            if let Some(data) = decode::<SuggestedPrompt>(state, event)
                && event.durable.is_none()
                && state.active_session() == Some(&data.session_id)
                && state
                    .suggestion_turn
                    .as_ref()
                    .is_some_and(|(turn, revision)| {
                        *turn == data.turn_id && *revision == state.composer.revision()
                    })
                && state.suggestion.is_none()
                && !data.text.trim().is_empty()
                && data.text.chars().count() <= 120
                && !data.text.chars().any(char::is_control)
                && !data.text.trim_start().starts_with(['/', '!', '@'])
            {
                state.suggestion = Some(data.text);
            }
            Vec::new()
        }
        "server.connected" => connected(state),
        "stream.reset" => {
            state.connection.lose_event();
            Vec::new()
        }
        "model.selected" => vec![Effect::FetchModelSelection],
        "session.model.updated" => match decode::<SessionRef>(state, event) {
            Some(data) if state.active_session() == Some(&data.session_id) => {
                vec![Effect::FetchSession {
                    session_id: data.session_id,
                }]
            }
            _ => Vec::new(),
        },
        "session.step.started" => match decode::<StepStarted>(state, event) {
            Some(data) => step_started(state, event, &data),
            None => Vec::new(),
        },
        "session.step.streamed" => match decode::<StepStreamed>(state, event) {
            Some(data) => {
                clear_retry_notice(state, &data.session_id, Some(&data.assistant_message_id));
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.streamed = Some(event.created);
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.step.ended" => match decode::<StepEnded>(state, event) {
            Some(data) => {
                clear_retry_notice(state, &data.session_id, Some(&data.assistant_message_id));
                if let Some(tokens) = &data.tokens {
                    state
                        .sessions
                        .add_usage(&data.session_id, data.cost, tokens);
                }
                record_step_usage(state, event, &data.session_id, data.tokens.as_ref());
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.completed = Some(event.created);
                        assistant.finish = Some(data.finish);
                        assistant.cost = Some(data.cost);
                        assistant.tokens = data.tokens;
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.step.failed" => match decode::<StepFailed>(state, event) {
            Some(data) => {
                clear_retry_notice(state, &data.session_id, Some(&data.assistant_message_id));
                record_step_usage(state, event, &data.session_id, data.tokens.as_ref());
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.completed = Some(event.created);
                        assistant.finish = Some(data.finish.unwrap_or(FinishReason::Error));
                        assistant.error = Some(data.error);
                        assistant.retry = None;
                        assistant.cost = data.cost;
                        assistant.tokens = data.tokens;
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.text.started" => match decode::<TextStarted>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.ensure_text(data.ordinal);
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.text.delta" => match decode::<TextDelta>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(text) = assistant.text_mut(Some(data.ordinal)) {
                            text.text.push_str(&data.delta);
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.text.ended" => match decode::<TextEnded>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(text) = assistant.ensure_text(data.ordinal) {
                            text.text = data.text;
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.reasoning.started" => match decode::<ReasoningStarted>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.ensure_reasoning(data.ordinal, event.created);
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.reasoning.delta" => match decode::<ReasoningDelta>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(reasoning) = assistant.reasoning_mut(Some(data.ordinal)) {
                            reasoning.text.push_str(&data.delta);
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.reasoning.ended" => match decode::<ReasoningEnded>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        let reasoning = if data.text.is_empty() {
                            assistant.reasoning_mut(Some(data.ordinal))
                        } else {
                            assistant.ensure_reasoning(data.ordinal, event.created)
                        };
                        if let Some(reasoning) = reasoning {
                            reasoning.text = data.text;
                            reasoning.completed = Some(event.created);
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.tool.input.started" => match decode::<ToolStarted>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.ensure_tool(&data.id, &data.name, event.created);
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.tool.input.ended" => match decode::<ToolText>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id)
                            && tool.status == ToolStatus::Streaming
                        {
                            tool.input = ToolInput::Streaming(data.text);
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.tool.called" => match decode::<ToolCalled>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id) {
                            tool.input = ToolInput::Ready(data.input);
                            tool.status = ToolStatus::Running;
                            tool.executed = data.executed;
                            tool.started = Some(event.created);
                            tool.metadata = None;
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.tool.progress" => match decode::<ToolProgress>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id)
                            && tool.status == ToolStatus::Running
                        {
                            tool.metadata = Some(data.metadata);
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.tool.success" => match decode::<ToolResult>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id) {
                            if tool.status != ToolStatus::Running {
                                return;
                            }
                            tool.status = ToolStatus::Completed;
                            tool.content = data.content;
                            tool.metadata = data.metadata;
                            tool.executed = data.executed || tool.executed;
                            tool.error = None;
                            tool.completed = Some(event.created);
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.tool.failed" => match decode::<ToolResult>(state, event) {
            Some(data) => {
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id) {
                            if !matches!(tool.status, ToolStatus::Streaming | ToolStatus::Running) {
                                return;
                            }
                            if matches!(tool.input, ToolInput::Streaming(_)) {
                                tool.input =
                                    ToolInput::Ready(Value::Object(serde_json::Map::new()));
                            }
                            tool.status = ToolStatus::Error;
                            tool.error = data.error.clone();
                            tool.content = data.content;
                            tool.metadata = data.metadata;
                            tool.executed = data.executed || tool.executed;
                            tool.completed = Some(event.created);
                        }
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.status" => match decode::<SessionStatusRef>(state, event) {
            Some(data) => {
                if let Some(mid) = data.status.message_id.as_deref() {
                    state
                        .transcript
                        .edit_assistant(&data.session_id, mid, |assistant| {
                            assistant.content.clear();
                            assistant.streamed = None;
                        });
                }
                if state.active_session() == Some(data.session_id.as_str()) {
                    if let Some((notice, clock)) = data.status.retry(state.connection.now()) {
                        state.retry_notice = Some((data.status.message_id.clone(), notice, clock));
                    } else {
                        clear_retry_notice(
                            state,
                            &data.session_id,
                            data.status.message_id.as_deref(),
                        );
                    }
                }
                state
                    .sessions
                    .set_retrying(&data.session_id, data.status.kind == "retry");
                live_status(
                    state,
                    &data.session_id,
                    if data.status.running() {
                        SessionStatus::Running
                    } else {
                        SessionStatus::Idle
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.input.updated" => match decode::<plasma_protocol::InputReceipt>(state, event) {
            Some(receipt) => apply_receipt(state, receipt),
            None => Vec::new(),
        },
        "session.inbox.enqueued" => match decode::<InboxEnqueued>(state, event) {
            Some(data) => {
                if state.active_session() == Some(&data.session_id) {
                    state.clear_suggestion();
                }
                let text = data.item.payload.get("text").and_then(Value::as_str);
                if let (Some(text), "user" | "synthetic") = (text, data.item.kind.as_str()) {
                    state.queued.insert(
                        data.inbox_id.clone(),
                        crate::app::QueuedItem {
                            created: event.created,
                            files: data
                                .item
                                .payload
                                .get("files")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .map(|file| {
                                    format!(
                                        "{} ({})",
                                        file.get("name")
                                            .and_then(Value::as_str)
                                            .unwrap_or("attachment"),
                                        file.get("mime")
                                            .and_then(Value::as_str)
                                            .unwrap_or("unknown type")
                                    )
                                })
                                .collect(),
                            session_id: data.session_id,
                            synthetic: data.item.kind == "synthetic",
                            text: text.to_string(),
                            description: data
                                .item
                                .payload
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            source: data
                                .item
                                .payload
                                .get("metadata")
                                .and_then(|metadata| metadata.get("source"))
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            status: data
                                .item
                                .payload
                                .get("metadata")
                                .and_then(crate::transcript::task_status),
                        },
                    );
                }
                if let Some(receipt) = state.input_receipts.get(&data.inbox_id).cloned() {
                    apply_receipt(state, receipt);
                }
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.inbox.cancelled" => match decode::<InboxRef>(state, event) {
            Some(data) => {
                if state
                    .queued
                    .get(&data.inbox_id)
                    .is_some_and(|item| !item.synthetic)
                    || state
                        .composer
                        .pending()
                        .any(|entry| entry.prompt_id == data.inbox_id)
                {
                    return Vec::new();
                }
                state.queued.remove(&data.inbox_id);
                state
                    .transcript
                    .forget_admitted(&data.session_id, &data.inbox_id);
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.inbox.delivered" => match decode::<InboxRef>(state, event) {
            Some(data) => inbox_delivered(state, event.created, &data),
            None => Vec::new(),
        },
        "skill.loading" | "skill.loaded" | "skill.failed" | "skill.canceled" => {
            let status = match event.event_type.as_str() {
                "skill.loading" => SkillLoadStatus::Loading,
                "skill.loaded" => SkillLoadStatus::Loaded,
                "skill.failed" => SkillLoadStatus::Failed,
                _ => SkillLoadStatus::Canceled,
            };
            let session_id = event
                .data
                .get("sessionID")
                .and_then(Value::as_str)
                .or_else(|| event.durable.as_ref().map(|e| e.aggregate_id.as_str()));
            if let Some(session_id) = session_id
                && in_transcript_scope(state, session_id)
                && let Some(name) = event.data.get("name").and_then(Value::as_str)
                && !name.trim().is_empty()
            {
                state
                    .transcript
                    .skill_load(session_id, &event.id, event.created, name, status);
            }
            Vec::new()
        }
        "session.hook.decided" => {
            if let Some(data) = decode::<HookDecided>(state, event)
                && in_transcript_scope(state, &data.session_id)
                && let Ok(message) =
                    serde_json::from_value::<plasma_protocol::SessionMessage>(data.message)
            {
                state
                    .transcript
                    .upsert(&data.session_id, TranscriptMessage::from_wire(&message));
            }
            Vec::new()
        }
        "session.hook.skipped" => {
            if let Some(data) = decode::<HookSkipped>(state, event)
                && in_transcript_scope(state, &data.session_id)
            {
                state.transcript.hook_failed(
                    &data.session_id,
                    event.created,
                    &data.actor,
                    &data.method,
                    &data.reason,
                );
            }
            Vec::new()
        }
        "session.mcp.failed" => {
            if let Some(data) = decode::<McpFailed>(state, event)
                && in_transcript_scope(state, &data.session_id)
            {
                state.transcript.mcp_failed(
                    &data.session_id,
                    event.created,
                    &data.server,
                    &data.error,
                );
            }
            Vec::new()
        }
        "session.updated" => match decode::<SessionMetadata>(state, event) {
            Some(data) => {
                state
                    .sessions
                    .update_metadata(&data.session_id, data.metadata, event.created);
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.idle" => match decode::<SessionRef>(state, event) {
            Some(data) => {
                clear_retry_notice(state, &data.session_id, None);
                live_status(state, &data.session_id, SessionStatus::Idle);
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.execution.started" => match decode::<SessionRef>(state, event) {
            Some(data) => {
                clear_retry_notice(state, &data.session_id, None);
                if state.active_session() == Some(&data.session_id) {
                    state.clear_suggestion();
                }
                live_status(state, &data.session_id, SessionStatus::Running);
                Vec::new()
            }
            None => Vec::new(),
        },
        "session.execution.succeeded"
        | "session.execution.failed"
        | "session.execution.interrupted" => match decode::<TurnEnded>(state, event) {
            Some(data) => {
                clear_retry_notice(state, &data.session_id, None);
                live_status(state, &data.session_id, SessionStatus::Idle);
                state.transcript.clear_active_retry(&data.session_id);
                if state.active_session() == Some(&data.session_id) {
                    state.clear_suggestion();
                    if event.event_type == "session.execution.succeeded" {
                        state.suggestion_turn =
                            data.turn_id.map(|id| (id, state.composer.revision()));
                    }
                }
                if let Some(err) = data.error {
                    let err = err.as_str().map_or_else(|| err.to_string(), str::to_owned);
                    state.transcript.append_notice(
                        &data.session_id,
                        event.created,
                        &format!("turn failed: {err}"),
                    );
                }
                Vec::new()
            }
            None => Vec::new(),
        },
        "permission.asked" => match decode::<PermissionRequest>(state, event) {
            Some(request) => {
                let effects = learn_parent(state, &request.session_id);
                state.requests.queue_permission(request);
                effects
            }
            None => Vec::new(),
        },
        "permission.replied" => match decode::<PermissionReplied>(state, event) {
            Some(data) => {
                state.requests.resolve_permission(&data.request_id);
                Vec::new()
            }
            None => Vec::new(),
        },
        "form.created" => match decode::<FormCreated>(state, event) {
            Some(data) => {
                let effects = learn_parent(state, &data.form.session_id);
                state.requests.queue_form(data.form);
                effects
            }
            None => Vec::new(),
        },
        "form.replied" | "form.cancelled" => match decode::<FormRef>(state, event) {
            Some(data) => {
                state.requests.resolve_form(&data.id);
                Vec::new()
            }
            None => Vec::new(),
        },
        "task.updated" => match decode::<TaskUpdated>(state, event) {
            Some(data) => {
                if data.task.kind.as_deref() == Some("resumed")
                    && let Some(id) = data.task.session_id.as_deref()
                {
                    let before_scope = state.request_scope();
                    state.tasks.apply_task(&data.task);
                    sync_attachment(state, &data.task.parent_id, id);
                    return fetch_task_requests(state, &before_scope, None);
                }
                state.tasks.apply_task(&data.task);
                let ended = matches!(
                    data.task.status,
                    TaskStatus::Completed
                        | TaskStatus::Failed
                        | TaskStatus::Cancelled
                        | TaskStatus::TimedOut
                );
                let asked =
                    data.task.session_id.as_deref().is_some_and(|id| {
                        state.requests.posted().any(|form| form.session_id == id)
                    });
                if ended && asked {
                    return vec![Effect::FetchQuestions];
                }
                Vec::new()
            }
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn clear_retry_notice(state: &mut AppState, session_id: &str, message_id: Option<&str>) {
    if state.active_session() == Some(session_id)
        && state.retry_notice.as_ref().is_none_or(|(retry_id, _, _)| {
            message_id.is_none()
                || retry_id.as_deref().is_none()
                || retry_id.as_deref() == message_id
        })
    {
        state.retry_notice = None;
        state.retry_feedback = None;
    }
}

/// Only a session in the transcript scope keeps a transcript: the stream
/// carries every session on the server, and a session opened later reads its
/// page.
fn step_started(state: &mut AppState, event: &Event, data: &StepStarted) -> Vec<Effect> {
    if !in_transcript_scope(state, &data.session_id) {
        return Vec::new();
    }
    state.transcript.close_active_assistant(
        &data.session_id,
        &data.assistant_message_id,
        event.created,
    );
    state.transcript.with_assistant(
        &data.session_id,
        &data.assistant_message_id,
        data.started,
        |assistant| {
            assistant.model = Some(data.model.clone());
            assistant.created = data.started;
            assistant.streamed = None;
            assistant.completed = None;
            assistant.finish = None;
            assistant.error = None;
            assistant.retry = None;
        },
    );
    Vec::new()
}

fn in_transcript_scope(state: &AppState, session_id: &str) -> bool {
    state.transcript.has_session(session_id)
        || state
            .transcript_scope()
            .iter()
            .any(|scoped| scoped == session_id)
}

/// Show a user or synthetic message admitted by another client, or by a resume,
/// when it is delivered, so it sits before the reply it
/// causes. This client's own prompts already have a row.
fn inbox_delivered(state: &mut AppState, created: f64, data: &InboxRef) -> Vec<Effect> {
    if state
        .queued
        .get(&data.inbox_id)
        .is_some_and(|item| !item.synthetic)
        || state
            .composer
            .pending()
            .any(|entry| entry.prompt_id == data.inbox_id)
    {
        return Vec::new();
    }
    let queued = state.queued.remove(&data.inbox_id);
    let session_id = &data.session_id;
    let ours = state
        .composer
        .pending()
        .any(|entry| entry.prompt_id == data.inbox_id);
    let known = state
        .transcript
        .message(session_id, &data.inbox_id)
        .is_some();
    if ours || known {
        state.transcript.delivered(session_id, &data.inbox_id);
        return Vec::new();
    }
    if !in_transcript_scope(state, session_id) {
        return Vec::new();
    }
    let Some(item) = queued else {
        // The enqueue happened before this client connected; read the page so
        // the message is placed by the server.
        if state.active_session() == Some(session_id.as_str()) {
            return vec![fetch_newest(state, session_id.clone(), MESSAGE_WINDOW)];
        }
        return Vec::new();
    };
    let goal = item.source.as_deref() == Some("goal");
    let kind = if item.synthetic {
        MessageKind::Synthetic {
            text: item.text,
            description: item.description,
            source: item.source,
            status: item.status,
        }
    } else {
        MessageKind::User { text: item.text }
    };
    state.transcript.upsert(
        session_id,
        TranscriptMessage {
            id: data.inbox_id.clone(),
            created,
            kind,
            local: false,
            revision: 0,
        },
    );
    if goal {
        return vec![Effect::FetchSession {
            session_id: session_id.clone(),
        }];
    }
    Vec::new()
}

/// A known event whose payload does not decode is dropped, not applied, and
/// counts as a lost event so retained history gets resynced.
fn decode<T: DeserializeOwned>(state: &mut AppState, event: &Event) -> Option<T> {
    let data = event.decode_data::<T>().ok();
    if data.is_none() {
        state.connection.lose_invalid_known_payload();
    }
    data
}

#[derive(Deserialize)]
struct InboxRef {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "inboxID")]
    inbox_id: String,
}

#[derive(Deserialize)]
struct InboxEnqueued {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "inboxID")]
    inbox_id: String,
    item: InboxItem,
}

#[derive(Deserialize)]
struct InboxItem {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    payload: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionRef {
    #[serde(rename = "sessionID")]
    session_id: String,
}

#[derive(Deserialize)]
struct ActivityNote {
    #[serde(rename = "sessionID")]
    session_id: String,
    text: String,
}

#[derive(Deserialize)]
struct SuggestedPrompt {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "turnID")]
    turn_id: String,
    text: String,
}

#[derive(Deserialize)]
struct TurnEnded {
    #[serde(rename = "turnID")]
    turn_id: Option<String>,
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct SessionMetadata {
    #[serde(rename = "sessionID")]
    session_id: String,
    metadata: serde_json::Value,
}

#[derive(Deserialize)]
struct HookDecided {
    #[serde(rename = "sessionID")]
    session_id: String,
    message: Value,
}

#[derive(Deserialize)]
struct McpFailed {
    #[serde(rename = "sessionID")]
    session_id: String,
    server: String,
    error: String,
}

#[derive(Deserialize)]
struct HookSkipped {
    #[serde(rename = "sessionID")]
    session_id: String,
    actor: String,
    method: String,
    reason: String,
}

#[derive(Deserialize)]
struct SessionStatusRef {
    #[serde(rename = "sessionID")]
    session_id: String,
    status: SessionStatusBody,
}

#[derive(Deserialize)]
struct SessionStatusBody {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "messageID")]
    message_id: Option<String>,
    attempt: Option<u32>,
    of: Option<u32>,
    message: Option<String>,
    next: Option<f64>,
    wait: Option<f64>,
}

impl SessionStatusBody {
    fn running(&self) -> bool {
        matches!(self.kind.as_str(), "busy" | "retry")
    }

    fn retry(&self, now: f64) -> Option<(Notice, RetryClock)> {
        if self.kind != "retry" {
            return None;
        }
        let why = self
            .message
            .as_deref()
            .filter(|message| !message.is_empty());
        let mut tail = String::new();
        if let Some(attempt) = self.attempt {
            tail.push_str(&format!(" · attempt {attempt}"));
            if let Some(total) = self.of {
                tail.push_str(&format!(" of {total}"));
            }
        }
        if let Some(why) = why {
            tail.push_str(&format!(": {why}"));
        }
        let deadline = self.wait.map(|wait| {
            let end = now + wait;
            self.next.map_or(end, |next| next.min(end))
        });
        let clock = RetryClock { deadline, tail };
        let text = clock.text(now);
        let notice = if why.is_some() {
            Notice::error(text)
        } else {
            Notice::info(text)
        };
        Some((notice, clock))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextStarted {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextDelta {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
    delta: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextEnded {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReasoningStarted {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReasoningDelta {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
    delta: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReasoningEnded {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepStarted {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    model: ModelRef,
    started: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepStreamed {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepEnded {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    finish: FinishReason,
    cost: f64,
    tokens: Option<TokenUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepFailed {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    error: StructuredError,
    #[serde(default)]
    finish: Option<FinishReason>,
    #[serde(default)]
    cost: Option<f64>,
    #[serde(default)]
    tokens: Option<TokenUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolStarted {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolText {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    id: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolCalled {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    id: String,
    input: Value,
    executed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolProgress {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    id: String,
    metadata: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolResult {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    id: String,
    #[serde(default)]
    content: Vec<ToolContent>,
    #[serde(default)]
    metadata: Option<Value>,
    #[serde(default)]
    executed: bool,
    #[serde(default)]
    error: Option<StructuredError>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PermissionReplied {
    #[serde(rename = "requestID")]
    request_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FormCreated {
    form: FormInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FormRef {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUpdated {
    task: TaskInfo,
}

#[derive(Deserialize)]
struct TodoNote {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(default)]
    todos: Vec<crate::todo::TodoItem>,
}
