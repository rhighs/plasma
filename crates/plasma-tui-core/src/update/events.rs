use super::composer::{apply_receipt, shell_started};
use super::connected;
use super::session::{fetch_newest, learn_parent, live_status};
use crate::app::{AppState, Notice, RetryClock, RetryStatus, TurnEnd};
use crate::msg::Effect;
use crate::overlay::Overlay;
use crate::session::SessionStatus;
use crate::transcript::TranscriptMessage;
use crate::transcript::{MESSAGE_WINDOW, MessageKind, SkillLoadStatus, ToolInput, ToolStatus};
use plasma_protocol::{
    Event, FinishReason, FormInfo, ModelRef, SessionMessage, StructuredError, TaskInfo, TaskStatus,
    TokenUsage, ToolContent,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn record_step_usage(
    state: &mut AppState,
    event: &Event,
    session_id: &str,
    tokens: Option<&TokenUsage>,
    billed: Option<&TokenUsage>,
) {
    if let Some(durable) = event
        .durable
        .as_ref()
        .filter(|d| d.aggregate_id == session_id)
    {
        state
            .tasks
            .record_step(session_id, durable.seq, tokens, billed);
    }
}

pub(super) fn reduce_event(state: &mut AppState, event: &Event) -> Vec<Effect> {
    match event.event_type.as_str() {
        "session.step.started"
        | "session.step.streamed"
        | "session.step.ended"
        | "session.step.failed" => reduce_step_event(state, event),
        "session.text.started"
        | "session.text.delta"
        | "session.text.ended"
        | "session.reasoning.started"
        | "session.reasoning.delta"
        | "session.reasoning.ended"
        | "session.tool.input.started"
        | "session.tool.input.ended"
        | "session.tool.called"
        | "session.tool.progress"
        | "session.tool.success"
        | "session.tool.failed" => reduce_part_event(state, event),
        "form.created" | "form.deferred" | "form.replied" | "form.cancelled" | "task.updated" => {
            reduce_request_or_task_event(state, event)
        }
        _ => reduce_session_or_inbox_event(state, event),
    }
}

fn reduce_step_event(state: &mut AppState, event: &Event) -> Vec<Effect> {
    match event.event_type.as_str() {
        "session.step.started" => match decode::<StepStarted>(state, event) {
            Some(data) => step_started(state, event, &data),
            None => Vec::new(),
        },
        "session.step.streamed" => {
            if let Some(data) = decode::<StepStreamed>(state, event) {
                state.record_progress(&data.session_id, event.created);
                clear_retry_notice(state, &data.session_id, Some(&data.assistant_message_id));
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.streamed = Some(event.created);
                    },
                );
            }
            Vec::new()
        }
        "session.step.ended" => {
            if let Some(data) = decode::<StepEnded>(state, event) {
                state.record_progress(&data.session_id, event.created);
                clear_retry_notice(state, &data.session_id, Some(&data.assistant_message_id));
                let billed = data.billed_tokens.as_ref().or(data.tokens.as_ref());
                if let Some(tokens) = billed {
                    state
                        .sessions
                        .add_usage(&data.session_id, data.cost, tokens);
                }
                record_step_usage(state, event, &data.session_id, data.tokens.as_ref(), billed);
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
            }
            Vec::new()
        }
        "session.step.failed" => {
            if let Some(data) = decode::<StepFailed>(state, event) {
                state.record_progress(&data.session_id, event.created);
                clear_retry_notice(state, &data.session_id, Some(&data.assistant_message_id));
                let billed = data.billed_tokens.as_ref().or(data.tokens.as_ref());
                if let Some(tokens) = billed {
                    state.sessions.add_usage(
                        &data.session_id,
                        data.cost.unwrap_or_default(),
                        tokens,
                    );
                }
                record_step_usage(state, event, &data.session_id, data.tokens.as_ref(), billed);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.completed = Some(event.created);
                        assistant.finish = Some(data.finish.unwrap_or(FinishReason::Error));
                        assistant.settle_open_tools(event.created, &data.error);
                        assistant.error = Some(data.error);
                        assistant.retry = None;
                        assistant.cost = data.cost;
                        assistant.tokens = data.tokens;
                    },
                );
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn reduce_part_event(state: &mut AppState, event: &Event) -> Vec<Effect> {
    match event.event_type.as_str() {
        "session.text.started" => {
            if let Some(data) = decode::<PartStarted>(state, event) {
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.ensure_text(data.ordinal);
                    },
                );
            }
        }
        "session.text.delta" => {
            if let Some(data) = decode::<PartDelta>(state, event) {
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(text) = assistant.text_mut(Some(data.ordinal)) {
                            text.text.push_str(&data.delta);
                        }
                    },
                );
            }
        }
        "session.text.ended" => {
            if let Some(data) = decode::<PartEnded>(state, event) {
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(text) = assistant.ensure_text(data.ordinal) {
                            text.text = data.text;
                        }
                    },
                );
            }
        }
        "session.reasoning.started" => {
            if let Some(data) = decode::<PartStarted>(state, event) {
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.ensure_reasoning(data.ordinal, event.created);
                    },
                );
            }
        }
        "session.reasoning.delta" => {
            if let Some(data) = decode::<PartDelta>(state, event) {
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(reasoning) = assistant.reasoning_mut(Some(data.ordinal)) {
                            reasoning.text.push_str(&data.delta);
                        }
                    },
                );
            }
        }
        "session.reasoning.ended" => {
            if let Some(data) = decode::<PartEnded>(state, event) {
                state.record_progress(&data.session_id, event.created);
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
            }
        }
        "session.tool.input.started" => {
            if let Some(data) = decode::<ToolStarted>(state, event) {
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        assistant.ensure_tool(&data.id, &data.name, event.created);
                    },
                );
            }
        }
        "session.tool.input.ended" => {
            if let Some(data) = decode::<ToolText>(state, event) {
                state.record_progress(&data.session_id, event.created);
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
            }
        }
        "session.tool.called" => {
            if let Some(data) = decode::<ToolCalled>(state, event) {
                state.record_progress(&data.session_id, event.created);
                if let Some(turn) = state.turns.get_mut(&data.session_id)
                    && turn.end.is_none()
                {
                    turn.calls
                        .insert((data.assistant_message_id.clone(), data.id.clone()));
                }
                if data.id.starts_with("shell_")
                    && let Some(command) = data.input.get("command").and_then(Value::as_str)
                {
                    shell_started(state, &data.session_id, command);
                }
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id)
                            && tool.status != ToolStatus::Error
                        {
                            tool.input = ToolInput::Ready(data.input);
                            tool.status = ToolStatus::Running;
                            tool.executed = data.executed;
                            tool.queued = false;
                            tool.queue_reason = None;
                            tool.started = Some(event.created);
                            tool.metadata = None;
                        }
                    },
                );
            }
        }
        "session.tool.progress" => {
            if let Some(data) = decode::<ToolProgress>(state, event) {
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id)
                            && tool.status == ToolStatus::Running
                        {
                            let facts =
                                plasma_protocol::ToolOutputMetadata::from_value(&data.metadata);
                            match facts.queued {
                                Some(true) => {
                                    tool.queued = true;
                                    tool.queue_reason = facts.queue_reason;
                                }
                                Some(false) => {
                                    tool.queued = false;
                                    tool.queue_reason = None;
                                }
                                None => {}
                            }
                            tool.metadata = Some(data.metadata);
                        }
                    },
                );
            }
        }
        "session.tool.success" => {
            if let Some(data) = decode::<ToolResult>(state, event) {
                let started = data.elapsed.map(|elapsed| event.created - elapsed);
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id) {
                            if tool.status != ToolStatus::Running {
                                return;
                            }
                            tool.status = ToolStatus::Completed;
                            tool.queued = false;
                            tool.queue_reason = None;
                            tool.started = started.or(tool.started);
                            tool.content = data.content;
                            tool.metadata = data.metadata;
                            tool.executed = data.executed || tool.executed;
                            tool.error = None;
                            tool.completed = Some(event.created);
                        }
                    },
                );
            }
        }
        "session.tool.failed" => {
            if let Some(data) = decode::<ToolResult>(state, event) {
                let started = data.elapsed.map(|elapsed| event.created - elapsed);
                state.record_progress(&data.session_id, event.created);
                state.transcript.edit_assistant(
                    &data.session_id,
                    &data.assistant_message_id,
                    |assistant| {
                        if let Some(tool) = assistant.tool_mut(&data.id) {
                            if !matches!(tool.status, ToolStatus::Streaming | ToolStatus::Running) {
                                return;
                            }
                            if let ToolInput::Streaming(raw) = &tool.input {
                                tool.input = ToolInput::Ready(
                                    crate::transcript::settle_streaming_input(&tool.name, raw),
                                );
                            }
                            tool.status = ToolStatus::Error;
                            tool.queued = false;
                            tool.queue_reason = None;
                            tool.started = started.or(tool.started);
                            tool.error = data.error.clone();
                            tool.content = data.content;
                            tool.metadata = data.metadata;
                            tool.executed = data.executed || tool.executed;
                            tool.completed = Some(event.created);
                        }
                    },
                );
            }
        }
        _ => {}
    }
    Vec::new()
}

fn reduce_session_or_inbox_event(state: &mut AppState, event: &Event) -> Vec<Effect> {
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
        "resources.updated" => {
            if event.durable.is_none()
                && let Some(status) = decode::<plasma_protocol::ResourceStatus>(state, event)
            {
                super::overlay::preserve_settings_selection(state, |state| {
                    if let Some(res) = state.location.config.resources.as_mut() {
                        res.enabled = status.enabled;
                        res.status = Some(status.clone());
                    }
                    state.resource_status = Some(status);
                    state.resources_live_seen = true;
                });
            }
            Vec::new()
        }
        "mcp.changed" if state.overlays.surface(Overlay::Mcp).is_some() => {
            vec![Effect::FetchMcp]
        }
        "session.todo" => {
            if let Some(data) = decode::<TodoNote>(state, event) {
                state.record_progress(&data.session_id, event.created);
                let root = crate::overlay::task_tree_root(state, &data.session_id).to_owned();
                if root != data.session_id {
                    state.todos.remove(&data.session_id);
                }
                if data.todos.is_empty() {
                    state.todos.remove(&root);
                } else {
                    state.todos.insert(root, data.todos);
                }
            }
            Vec::new()
        }
        "kernel.ready" => connected(state),
        "stream.reset" => {
            state.connection.lose_event();
            Vec::new()
        }
        "model.selected" => vec![Effect::FetchModelSelection],
        "session.model.updated" | "session.usage.updated" => {
            match decode::<SessionRef>(state, event) {
                Some(data) if state.active_session() == Some(&data.session_id) => {
                    vec![Effect::FetchSession {
                        session_id: data.session_id,
                    }]
                }
                _ => Vec::new(),
            }
        }
        "session.status" => {
            if let Some(data) = decode::<SessionStatusRef>(state, event) {
                if let Some(mid) = data.status.message_id.as_deref() {
                    state
                        .transcript
                        .edit_assistant(&data.session_id, mid, |assistant| {
                            assistant.content.clear();
                            assistant.streamed = None;
                        });
                }
                let now = state.connection.now();
                let was_retrying = state.retry_statuses.contains_key(&data.session_id);
                live_status(
                    state,
                    &data.session_id,
                    if data.status.running() {
                        SessionStatus::Running
                    } else {
                        SessionStatus::Idle
                    },
                );
                if let Some(status) = data.status.retry_status(now) {
                    state.set_retry_status(&data.session_id, status);
                    state.sessions.set_retrying(&data.session_id, true);
                    if let Some((notice, clock)) = data.status.retry(now) {
                        state.set_retry_notice(
                            &data.session_id,
                            (data.status.message_id.clone(), notice, clock),
                        );
                    }
                } else {
                    clear_retry_notice(state, &data.session_id, data.status.message_id.as_deref());
                    state.clear_retry_status(&data.session_id, None);
                    state.sessions.set_retrying(&data.session_id, false);
                    if data.status.running() && was_retrying {
                        state.record_progress(&data.session_id, event.created);
                    }
                }
            }
            Vec::new()
        }
        "session.input.updated" => match decode::<plasma_protocol::InputReceipt>(state, event) {
            Some(receipt) => apply_receipt(state, receipt),
            None => Vec::new(),
        },
        "session.inbox.enqueued" => {
            if let Some(data) = decode::<InboxEnqueued>(state, event) {
                inbox_enqueued(state, event.created, data);
            }
            Vec::new()
        }
        "session.inbox.cancelled" => {
            if let Some(data) = decode::<InboxRef>(state, event)
                && state
                    .queued
                    .get(&data.inbox_id)
                    .is_none_or(|item| item.synthetic)
                && !state
                    .composer
                    .pending()
                    .any(|entry| entry.prompt_id == data.inbox_id)
            {
                state.queued.remove(&data.inbox_id);
                state
                    .transcript
                    .forget_admitted(&data.session_id, &data.inbox_id);
            }
            Vec::new()
        }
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
            if let Some(session_id) = session_id {
                state.record_progress(session_id, event.created);
                if in_transcript_scope(state, session_id)
                    && let Some(name) = event.data.get("name").and_then(Value::as_str)
                    && !name.trim().is_empty()
                {
                    state
                        .transcript
                        .skill_load(session_id, &event.id, event.created, name, status);
                }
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
        "session.updated" => {
            if let Some(data) = decode::<SessionUpdated>(state, event) {
                state
                    .sessions
                    .update(&data.session_id, data.title, data.metadata, event.created);
            }
            Vec::new()
        }
        "session.idle" => {
            if let Some(data) = decode::<SessionRef>(state, event) {
                clear_retry_notice(state, &data.session_id, None);
                live_status(state, &data.session_id, SessionStatus::Idle);
            }
            Vec::new()
        }
        "session.execution.started" => {
            if let Some(data) = decode::<SessionRef>(state, event) {
                clear_retry_notice(state, &data.session_id, None);
                live_status(state, &data.session_id, SessionStatus::Running);
                state.record_progress(&data.session_id, event.created);
                state.start_turn(&data.session_id, event.created);
            }
            Vec::new()
        }
        "session.compaction.updated" => {
            if let Some(data) = decode::<CompactionUpdated>(state, event) {
                state.record_progress(&data.session_id, event.created);
                if in_transcript_scope(state, &data.session_id) {
                    state.transcript.upsert(
                        &data.session_id,
                        TranscriptMessage::from_wire(&data.message),
                    );
                }
            }
            Vec::new()
        }
        "session.execution.succeeded"
        | "session.execution.failed"
        | "session.execution.interrupted" => {
            if let Some(data) = decode::<TurnEnded>(state, event) {
                let refresh = state.requests.forms().iter().any(|form| {
                    form.session_id == data.session_id
                        && crate::is_question(form)
                        && !crate::is_posted(form)
                });
                turn_ended(state, event, data);
                if refresh {
                    state.requests.invalidate_reads();
                    return vec![Effect::FetchQuestions {
                        generation: state.requests.generation(),
                    }];
                }
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn inbox_enqueued(state: &mut AppState, created: f64, data: InboxEnqueued) {
    let text = data.item.payload.get("text").and_then(Value::as_str);
    if let (Some(text), "user" | "synthetic") = (text, data.item.kind.as_str()) {
        state.queued.insert(
            data.inbox_id.clone(),
            crate::app::QueuedItem {
                created,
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
}

fn turn_ended(state: &mut AppState, event: &Event, data: TurnEnded) {
    clear_retry_notice(state, &data.session_id, None);
    if let Some(turn) = state.turns.get_mut(&data.session_id) {
        turn.end = Some(TurnEnd {
            at: event.created,
            succeeded: event.event_type == "session.execution.succeeded",
        });
    }
    live_status(state, &data.session_id, SessionStatus::Idle);
    state.transcript.clear_active_retry(&data.session_id);
    let err_text = data
        .error
        .as_ref()
        .map(|err| err.as_str().map_or_else(|| err.to_string(), str::to_owned));
    if event.event_type != "session.execution.succeeded" {
        let message = err_text.clone().unwrap_or_else(|| {
            if event.event_type == "session.execution.interrupted" {
                "cancelled".to_string()
            } else {
                "turn failed".to_string()
            }
        });
        let kind = if event.event_type == "session.execution.interrupted" {
            "cancelled"
        } else {
            "execution_error"
        };
        let err = StructuredError {
            kind: kind.to_string(),
            message,
            status: None,
        };
        state
            .transcript
            .settle_open_tools(&data.session_id, event.created, &err);
    }
    if let Some(err) = err_text {
        state.transcript.append_notice(
            &data.session_id,
            event.created,
            &format!("turn failed: {err}"),
        );
    }
}

fn reduce_request_or_task_event(state: &mut AppState, event: &Event) -> Vec<Effect> {
    match event.event_type.as_str() {
        "form.created" => match decode::<FormCreated>(state, event) {
            Some(data) => {
                let effects = learn_parent(state, &data.form.session_id);
                state.requests.queue_form(data.form);
                effects
            }
            None => Vec::new(),
        },
        "form.deferred" => {
            if let Some(data) = decode::<FormRef>(state, event) {
                state.requests.defer_question(&data.id);
            }
            Vec::new()
        }
        "form.replied" | "form.cancelled" => {
            if let Some(data) = decode::<FormRef>(state, event) {
                super::session::settle_form(
                    state,
                    &data.id,
                    event.event_type == "form.cancelled",
                    event.created,
                );
            }
            Vec::new()
        }
        "task.updated" => match decode::<TaskUpdated>(state, event) {
            Some(data) => {
                let ended = data.task.status.is_terminal();
                if let Some(id) = data.task.session_id.as_deref() {
                    if data.task.status == TaskStatus::Running {
                        let at = if event.created.is_finite() && event.created > 0.0 {
                            event.created
                        } else {
                            data.task.time.started.unwrap_or(event.created)
                        };
                        state.record_progress(id, at);
                    } else if ended {
                        state.clear_progress(id);
                        state.clear_retry(id);
                    }
                }
                state.tasks.apply_task(&data.task);
                let asked =
                    data.task.session_id.as_deref().is_some_and(|id| {
                        state.requests.posted().any(|form| form.session_id == id)
                    });
                if ended && asked {
                    return vec![Effect::FetchQuestions {
                        generation: state.requests.generation(),
                    }];
                }
                Vec::new()
            }
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn clear_retry_notice(state: &mut AppState, session_id: &str, message_id: Option<&str>) {
    state.clear_retry_status(session_id, message_id);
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

fn step_started(state: &mut AppState, event: &Event, data: &StepStarted) -> Vec<Effect> {
    state.record_progress(&data.session_id, event.created);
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
    let known = state
        .transcript
        .message(session_id, &data.inbox_id)
        .is_some();
    if known {
        state.transcript.delivered(session_id, &data.inbox_id);
        return Vec::new();
    }
    if !in_transcript_scope(state, session_id) {
        return Vec::new();
    }
    let Some(item) = queued else {
        if state.active_session() == Some(session_id.as_str()) {
            return vec![fetch_newest(state, session_id.clone(), MESSAGE_WINDOW)];
        }
        return Vec::new();
    };
    let goal = item.source.as_deref() == Some("goal");
    let kind = MessageKind::Synthetic {
        text: item.text,
        description: item.description,
        source: item.source,
        status: item.status,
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
struct CompactionUpdated {
    #[serde(rename = "sessionID")]
    session_id: String,
    message: SessionMessage,
}

#[derive(Deserialize)]
struct ActivityNote {
    #[serde(rename = "sessionID")]
    session_id: String,
    text: String,
}

#[derive(Deserialize)]
struct TurnEnded {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct SessionUpdated {
    #[serde(rename = "sessionID")]
    session_id: String,
    title: Option<String>,
    metadata: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct McpFailed {
    #[serde(rename = "sessionID")]
    session_id: String,
    server: String,
    error: String,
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

    fn retry_deadline(&self, now: f64) -> Option<f64> {
        self.wait
            .map(|wait| {
                let end = now + wait;
                self.next.map_or(end, |next| next.min(end))
            })
            .or(self.next)
    }

    fn retry_status(&self, now: f64) -> Option<RetryStatus> {
        if self.kind != "retry" {
            return None;
        }
        Some(RetryStatus {
            attempt: self.attempt,
            of: self.of,
            next_at: self.retry_deadline(now),
            message_id: self.message_id.clone(),
        })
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
        let deadline = self.retry_deadline(now);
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
struct PartStarted {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartDelta {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "assistantMessageID")]
    assistant_message_id: String,
    ordinal: u64,
    delta: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartEnded {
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
    billed_tokens: Option<TokenUsage>,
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
    billed_tokens: Option<TokenUsage>,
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
    elapsed: Option<f64>,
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
