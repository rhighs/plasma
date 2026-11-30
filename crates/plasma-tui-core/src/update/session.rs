//! Session selection, message paging, task tree tracking, and request replies.

use super::composer::{history_messages, retry_prompt};
use super::overlay::settle;
use crate::app::{AnswerKind, AppState, Notice, StopAsk};
use crate::msg::Effect;
use crate::overlay::Overlay;
use crate::session::SessionStatus;
use crate::slash::{tell, warn};
use crate::transcript::{MESSAGE_WINDOW, PAGE_SIZE};
use plasma_protocol::{
    FileEntry, FormInfo, ModelRef, ModelSelection, PermissionReply, PermissionRequest, SessionInfo,
    SessionMessage, TaskInfo, TaskStatus,
};
use std::collections::{BTreeMap, HashSet};

pub(super) fn files_found(
    state: &mut AppState,
    query: String,
    directory: String,
    entries: Vec<FileEntry>,
) -> Vec<Effect> {
    if state.catalog.files.requested.as_deref() != Some(query.as_str()) {
        return Vec::new();
    }
    state.catalog.files = crate::app::FileMatches {
        requested: Some(query.clone()),
        query,
        directory: Some(directory),
        entries,
    };
    Vec::new()
}

pub(super) fn session_loaded(state: &mut AppState, info: SessionInfo) -> Vec<Effect> {
    let before: Vec<_> = task_lineage(state).into_iter().map(str::to_owned).collect();
    state.sessions.insert(&info);
    state.tasks.apply_usage(&info.id, info.cost, &info.tokens);
    let mut effects = follow_directory(state, &info);
    if state.connection.is_connected() && before.contains(&info.id) {
        effects.extend(fetch_new_ancestors(state, &before));
    }
    effects
}

pub(super) fn messages_loaded(
    state: &mut AppState,
    session_id: &str,
    messages: &[SessionMessage],
    cursor: Option<String>,
    generation: u64,
) -> Vec<Effect> {
    if state
        .message_fetches
        .get(session_id)
        .is_some_and(|newest| generation < *newest)
    {
        return Vec::new();
    }
    let messages = history_messages(state, session_id, messages);
    state.transcript.replace_messages(
        session_id,
        messages,
        cursor.as_deref(),
        state
            .message_positions
            .remove(session_id)
            .unwrap_or_else(|| state.transcript.revision()),
    );
    Vec::new()
}

pub(super) fn older_messages_loaded(
    state: &mut AppState,
    session_id: &str,
    messages: &[SessionMessage],
    cursor: Option<String>,
) -> Vec<Effect> {
    if state.older_fetches.remove(session_id).is_none() {
        return Vec::new();
    }
    state.history_prepended |= state.active_session.as_deref() == Some(session_id);
    let messages = history_messages(state, session_id, messages);
    state
        .transcript
        .prepend_messages(session_id, messages, cursor.as_deref());
    Vec::new()
}

pub(super) fn older_messages_failed(
    state: &mut AppState,
    session_id: &str,
    message: &str,
) -> Vec<Effect> {
    if state.older_fetches.remove(session_id).is_some() {
        state.transcript.append_notice(
            session_id,
            state.connection.now(),
            &format!("history: {message}"),
        );
    }
    Vec::new()
}

pub(super) fn load_older(state: &mut AppState) -> Vec<Effect> {
    let Some(session_id) = state.active_session.clone() else {
        return Vec::new();
    };
    if state.older_fetches.contains_key(&session_id) {
        return Vec::new();
    }
    let Some(cursor) = state.transcript.cursor(&session_id).map(str::to_string) else {
        return Vec::new();
    };
    state
        .older_fetches
        .insert(session_id.clone(), cursor.clone());
    if state.history_holds.insert(session_id.clone()) {
        state.transcript.hold(&session_id);
    }
    vec![Effect::FetchMessages {
        session_id,
        limit: PAGE_SIZE as u32,
        cursor: Some(cursor),
        generation: 0,
    }]
}

pub(super) fn permissions_loaded(
    state: &mut AppState,
    session_id: String,
    requests: Vec<PermissionRequest>,
    generation: u64,
) -> Vec<Effect> {
    finish_queue_read(
        &mut state.requests.pending_permissions,
        &session_id,
        generation,
    );
    if generation != state.requests.generation() {
        if !state.request_scope().contains(&session_id) {
            return Vec::new();
        }
        return vec![Effect::FetchPermissions {
            session_id,
            generation: state.requests.generation(),
        }];
    }
    state.requests.replace_permissions(&session_id, requests);
    Vec::new()
}

pub(super) fn forms_loaded(
    state: &mut AppState,
    session_id: String,
    forms: Vec<FormInfo>,
    generation: u64,
) -> Vec<Effect> {
    finish_queue_read(&mut state.requests.pending_forms, &session_id, generation);
    if generation != state.requests.generation() {
        if !state.request_scope().contains(&session_id) {
            return Vec::new();
        }
        return vec![Effect::FetchForms {
            session_id,
            generation: state.requests.generation(),
        }];
    }
    state.requests.replace_forms(&session_id, forms);
    Vec::new()
}

pub(super) fn queue_read_failed(
    state: &mut AppState,
    session_id: &str,
    generation: u64,
    forms: bool,
) -> Vec<Effect> {
    let pending = if forms {
        &mut state.requests.pending_forms
    } else {
        &mut state.requests.pending_permissions
    };
    finish_queue_read(pending, session_id, generation);
    Vec::new()
}

pub(super) fn tasks_loaded(
    state: &mut AppState,
    session_id: String,
    tasks: Vec<TaskInfo>,
) -> Vec<Effect> {
    let before: Vec<_> = task_lineage(state).into_iter().map(str::to_owned).collect();
    let before_scope = state.request_scope();
    state.tasks.task_refresh_seen.insert(session_id.clone());
    state.tasks.replace_tasks(&session_id, tasks);
    let attachments: HashSet<_> = state
        .sessions
        .summaries()
        .into_iter()
        .filter(|summary| summary.resumed_parent_id.as_deref() == Some(session_id.as_str()))
        .map(|summary| summary.id.clone())
        .chain(
            state
                .tasks
                .tasks()
                .filter(|task| {
                    task.parent_id == session_id && task.kind.as_deref() == Some("resumed")
                })
                .filter_map(|task| task.session_id.clone()),
        )
        .collect();
    for id in attachments {
        sync_attachment(state, &session_id, &id);
    }
    let children: Vec<_> = state
        .tasks
        .tasks()
        .filter(|task| task.parent_id == session_id)
        .filter_map(|task| {
            let child = task.session_id.clone()?;
            let live = matches!(task.status, TaskStatus::Running | TaskStatus::Waiting);
            (live || state.tasks.tasks().any(|task| task.parent_id == child)).then_some(child)
        })
        .collect();
    let mut effects = if state.connection.is_connected() {
        fetch_new_ancestors(state, &before)
    } else {
        Vec::new()
    };
    let lineage = task_lineage(state)
        .into_iter()
        .map(str::to_owned)
        .collect::<HashSet<_>>();
    effects.extend(fetch_task_requests(state, &before_scope, Some(&session_id)));
    for child in children {
        if !lineage.contains(&child) && state.tasks.task_refresh_seen.insert(child.clone()) {
            effects.push(Effect::FetchTasks { session_id: child });
        }
    }
    effects
}

pub(super) fn ask_stop(state: &mut AppState, tasks: Vec<String>, label: String) -> Vec<Effect> {
    if tasks.is_empty() {
        tell(state, "no running subagent to stop");
        return Vec::new();
    }
    warn(state, &format!("stop {label}? y/n"));
    state.stop_ask = Some(StopAsk { tasks, label });
    Vec::new()
}

pub(super) fn answer_stop(state: &mut AppState, yes: bool) -> Vec<Effect> {
    let Some(ask) = state.stop_ask.take() else {
        return Vec::new();
    };
    if !yes {
        tell(state, "kept");
        return Vec::new();
    }
    tell(state, &format!("stopping {}", ask.label));
    vec![Effect::CancelTasks {
        task_ids: ask.tasks,
    }]
}

pub(super) fn sessions_loaded(state: &mut AppState, sessions: &[SessionInfo]) -> Vec<Effect> {
    let before: Vec<_> = task_lineage(state).into_iter().map(str::to_owned).collect();
    let before_scope = state.request_scope();
    for info in sessions {
        state.sessions.insert(info);
        let parent = state
            .tasks
            .attachment_hint(&info.id, info.resumed_parent_id.as_deref())
            .map(str::to_owned);
        state.sessions.set_attachment(&info.id, parent);
        state.tasks.apply_usage(&info.id, info.cost, &info.tokens);
    }
    state.sessions.succeed();
    settle(state, Overlay::Sessions);
    settle(state, Overlay::Agents);
    if state.connection.is_connected() {
        let mut effects = fetch_new_ancestors(state, &before);
        effects.extend(fetch_task_requests(state, &before_scope, None));
        effects
    } else {
        Vec::new()
    }
}

pub(super) fn model_selection_saved(
    state: &mut AppState,
    session_id: Option<String>,
    result: Result<ModelSelection, String>,
) -> Vec<Effect> {
    match result {
        Ok(selection) => {
            if let Some(session_id) = &session_id {
                if let Some(model) = selection.model {
                    state.sessions.set_model(session_id, model);
                }
            } else {
                apply_model_selection(state, selection);
            }
            if session_id.as_deref() == state.active_session()
                && let Some(rejection_id) = state.model_retry.take()
            {
                return retry_prompt(state, &rejection_id);
            }
            Vec::new()
        }
        Err(error) => {
            warn(state, &error);
            Vec::new()
        }
    }
}

pub(super) fn action_failed(
    state: &mut AppState,
    session_id: Option<String>,
    message: &str,
) -> Vec<Effect> {
    let Some(session_id) = session_id.or_else(|| state.active_session.clone()) else {
        return Vec::new();
    };
    let now = state.connection.now();
    state
        .transcript
        .append_notice(&session_id, now, &format!("failed: {message}"));
    // A reply that never reached the server leaves the request pending
    // there; refetch so the queue shows the truth instead of a guess.
    vec![
        Effect::FetchPermissions {
            generation: state.requests.generation(),
            session_id: session_id.clone(),
        },
        Effect::FetchForms {
            session_id,
            generation: state.requests.generation(),
        },
        Effect::FetchQuestions,
        fetch_active(state),
    ]
}

pub(super) fn retry_finished(
    state: &mut AppState,
    session_id: String,
    result: Result<bool, String>,
) -> Vec<Effect> {
    if state.active_session() == Some(session_id.as_str()) {
        let notice = match result {
            Ok(true) => None, // The next provider attempt clears the backoff.
            Ok(false) => Some(Notice::info("nothing to retry: the turn did not fail")),
            Err(error) => Some(Notice::error(format!("retry failed: {error}"))),
        };
        state.retry_feedback =
            notice.map(|notice| (session_id, notice, state.connection.now() + 4_000.0));
    }
    Vec::new()
}

/// The location follows the active session: a session picked from another
/// directory, or moved with `/cd`, brings the client with it.
fn follow_directory(state: &mut AppState, info: &SessionInfo) -> Vec<Effect> {
    let dir = &info.location.directory;
    if state.active_session.as_deref() != Some(info.id.as_str())
        || info.missing
        || state.location.directory() == Some(dir.as_str())
        || state.location.synced.as_deref() == Some(dir.as_str())
    {
        return Vec::new();
    }
    state.location.synced = Some(dir.clone());
    vec![Effect::ChangeLocation {
        directory: dir.clone(),
    }]
}

pub(crate) fn clear_active_session_state(state: &mut AppState) {
    state.retry_notice = None;
    state.retry_feedback = None;
    state.model_retry = None;
    state.stop_ask = None;
    state.older_fetches.clear();
    state.history_prepended = false;
    for held in std::mem::take(&mut state.history_holds) {
        state.transcript.release(&held);
    }
}

pub(crate) fn select_session(state: &mut AppState, session_id: &str) -> Vec<Effect> {
    if state.active_session.as_deref() != Some(session_id) {
        clear_active_session_state(state);
        state.scroll.reset();
    } else {
        state.stop_ask = None;
    }
    // The session left keeps its scope until the next switch: going back
    // shows its page at once, and a child's parent may not be known yet.
    let mut scope = state.transcript_scope();
    state.home_on = false;
    state.home_sel = None;
    state.home_return = None;
    state.home_return_rev = None;
    state.active_session = Some(session_id.to_string());
    state.composer.select_session(session_id);
    scope.extend(state.transcript_scope());
    state
        .transcript
        .retain(|kept| scope.iter().any(|scoped| scoped == kept));
    state.transcript.ensure(session_id);
    state.overlays.close(Overlay::Sessions);
    state.overlays.close(Overlay::Agents);
    if !state.connection.is_connected() {
        return Vec::new();
    }
    refetch_active(state)
}

pub(super) fn reply_permission(
    state: &mut AppState,
    request_id: &str,
    decision: PermissionReply,
) -> Vec<Effect> {
    let Some(request) = state.requests.resolve_permission(request_id) else {
        return Vec::new();
    };
    state.requests.reset_scroll();
    if state.active_session.as_deref() == Some(request.session_id.as_str()) {
        let now = state.connection.now();
        let record = permission_record(&request, AnswerKind::from(decision));
        state
            .transcript
            .append_notice(&request.session_id, now, &record);
    }
    vec![Effect::ReplyPermission {
        session_id: request.session_id,
        request_id: request.id,
        decision,
    }]
}

fn permission_record(request: &PermissionRequest, answer: AnswerKind) -> String {
    let resources = request
        .resources
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    if resources.is_empty() {
        return format!("{} {}", answer.verb(), request.action);
    }
    format!("{} {} {}", answer.verb(), request.action, resources)
}

/// A request from a session this client has not read yet: read it, so its
/// parent is known and a descendant's request reaches the parent's view.
pub(super) fn learn_parent(state: &AppState, session_id: &str) -> Vec<Effect> {
    if state.active_session.as_deref() == Some(session_id)
        || state.sessions.get(session_id).is_some()
    {
        return Vec::new();
    }
    vec![Effect::FetchSession {
        session_id: session_id.to_string(),
    }]
}

pub(super) fn reply_form(state: &mut AppState, form_id: &str) -> Vec<Effect> {
    match state.requests.form_answer(form_id) {
        Ok(answer) => {
            let Some(form) = state.requests.resolve_form(form_id) else {
                return Vec::new();
            };
            state.requests.reset_scroll();
            // A question's tool row shows its answers; other forms have no row.
            let question = form
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("kind"))
                .and_then(serde_json::Value::as_str)
                == Some("question");
            if !question {
                let now = state.connection.now();
                state.transcript.append_notice(
                    &form.session_id,
                    now,
                    &format!("answered {}", form.title),
                );
            }
            vec![Effect::ReplyForm {
                session_id: form.session_id,
                form_id: form.id,
                answer,
            }]
        }
        Err(message) => {
            if let Some(input) = state.requests.form_input_mut(form_id) {
                input.set_error(Some(message));
            }
            Vec::new()
        }
    }
}

pub(super) fn open_question(state: &mut AppState, form_id: &str) -> Vec<Effect> {
    if state.requests.open_question(form_id) {
        state.overlays.close(Overlay::Questions);
        return Vec::new();
    }
    if state.requests.forms().iter().any(|form| form.id == form_id) {
        tell(
            state,
            "the agent that asked has finished; d dismisses this question",
        );
    }
    Vec::new()
}

pub(super) fn dismiss_question(state: &mut AppState, form_id: &str) -> Vec<Effect> {
    let Some(form) = state.requests.resolve_form(form_id) else {
        return Vec::new();
    };
    state.requests.reset_scroll();
    vec![Effect::CancelForm {
        session_id: form.session_id,
        form_id: form.id,
    }]
}

pub(super) fn cancel_form(state: &mut AppState, form_id: &str) -> Vec<Effect> {
    if state.requests.opened() == Some(form_id) {
        state.requests.close_open();
        return Vec::new();
    }
    let Some(form) = state.requests.resolve_form(form_id) else {
        return Vec::new();
    };
    state.requests.reset_scroll();
    let now = state.connection.now();
    state
        .transcript
        .append_notice(&form.session_id, now, &format!("cancelled {}", form.title));
    vec![Effect::CancelForm {
        session_id: form.session_id,
        form_id: form.id,
    }]
}

pub(super) fn interrupt(state: &mut AppState) -> Vec<Effect> {
    let Some(session_id) = state.active_session.clone() else {
        return Vec::new();
    };
    // The key layer already decided the turn is running; the server is the
    // authority on an idle session and treats the interrupt as a no-op.
    vec![Effect::Interrupt { session_id }]
}

pub(crate) fn switch_model(
    state: &mut AppState,
    provider_id: &str,
    model_id: &str,
    variant: Option<String>,
) -> Vec<Effect> {
    let model = ModelRef {
        id: model_id.to_string(),
        provider_id: provider_id.to_string(),
        variant,
    };
    vec![Effect::SelectModel(plasma_protocol::ModelSelectionUpdate {
        session_id: state.active_session.clone(),
        model: Some(model),
        effort: None,
    })]
}

pub(super) fn apply_model_selection(state: &mut AppState, selection: ModelSelection) {
    if state
        .model_selection
        .as_ref()
        .is_none_or(|old| old.revision <= selection.revision)
    {
        state.model_selection = Some(selection);
    }
}

/// A request in another session may have been answered while the stream lagged;
/// re-read every queue still held.
pub(super) fn refetch_held_queues(state: &AppState) -> Vec<Effect> {
    let active = state.active_session.as_deref();
    let mut effects = Vec::new();
    for session_id in state.requests.sessions() {
        if Some(session_id) == active {
            continue;
        }
        effects.push(Effect::FetchPermissions {
            generation: state.requests.generation(),
            session_id: session_id.to_string(),
        });
        effects.push(Effect::FetchForms {
            session_id: session_id.to_string(),
            generation: state.requests.generation(),
        });
    }
    effects
}

/// A newest-page read tagged with the next generation for its session.
pub(super) fn fetch_newest(state: &mut AppState, session_id: String, limit: usize) -> Effect {
    let generation = state
        .message_fetches
        .get(&session_id)
        .map_or(1, |newest| newest.saturating_add(1));
    state.message_fetches.insert(session_id.clone(), generation);
    state
        .message_positions
        .insert(session_id.clone(), state.transcript.revision());
    Effect::FetchMessages {
        session_id,
        limit: limit as u32,
        cursor: None,
        generation,
    }
}

/// Overwrite every known running state with the server's executing set. Live
/// execution events keep it current afterwards, so a session with an event
/// since the request was sent keeps the event's state.
pub(super) fn apply_active(state: &mut AppState, sessions: &[String], generation: u64) {
    if generation < state.active_fetch {
        return;
    }
    let known: Vec<String> = state
        .sessions
        .summaries()
        .into_iter()
        .map(|summary| summary.id.clone())
        .chain(state.active_session.clone())
        .collect();
    for session_id in known.iter().chain(sessions) {
        if state
            .status_events
            .get(session_id)
            .is_some_and(|seen| *seen >= generation)
        {
            continue;
        }
        let status = if sessions.contains(session_id) {
            SessionStatus::Running
        } else {
            state.clear_retry(session_id);
            state.transcript.settle_skill_loads(session_id);
            SessionStatus::Idle
        };
        state.sessions.set_status(session_id, status);
        state.sessions.track_run(session_id, None);
    }
}

/// A running state from a live event, recorded so an older snapshot cannot
/// overwrite it.
pub(super) fn live_status(state: &mut AppState, session_id: &str, status: SessionStatus) {
    if status == SessionStatus::Idle {
        state.clear_retry(session_id);
    }
    state.sessions.set_status(session_id, status);
    state
        .sessions
        .track_run(session_id, Some(state.connection.now()));
    state
        .status_events
        .insert(session_id.to_string(), state.active_fetch);
}

pub(crate) fn fetch_active(state: &mut AppState) -> Effect {
    state.active_fetch = state.active_fetch.saturating_add(1);
    Effect::FetchActive {
        generation: state.active_fetch,
    }
}

fn task_lineage(state: &AppState) -> Vec<&str> {
    let mut lineage = Vec::new();
    let mut next = state.active_session();
    while let Some(id) = next.filter(|id| !lineage.contains(id)) {
        lineage.push(id);
        next = state.task_parent(id);
    }
    lineage
}

fn fetch_new_ancestors(state: &mut AppState, before: &[String]) -> Vec<Effect> {
    let ancestors: Vec<_> = task_lineage(state)
        .into_iter()
        .skip(1)
        .map(str::to_owned)
        .filter(|id| !before.contains(id))
        .collect();
    let mut effects = Vec::new();
    for id in ancestors {
        if state.tasks.task_refresh_seen.insert(id.clone()) {
            effects.push(Effect::FetchTasks {
                session_id: id.clone(),
            });
        }
        if state
            .sessions
            .get(&id)
            .is_none_or(|summary| summary.directory.is_none())
        {
            effects.push(Effect::FetchSession { session_id: id });
        }
    }
    effects
}

pub(super) fn refetch_active(state: &mut AppState) -> Vec<Effect> {
    let Some(session_id) = state.active_session.clone() else {
        return Vec::new();
    };
    state.tasks.task_refresh_seen.clear();
    state.tasks.task_refresh_seen.insert(session_id.clone());
    let messages = fetch_newest(state, session_id.clone(), MESSAGE_WINDOW);
    let mut effects = vec![
        Effect::FetchSession {
            session_id: session_id.clone(),
        },
        messages,
        Effect::FetchPermissions {
            generation: state.requests.generation(),
            session_id: session_id.clone(),
        },
        Effect::FetchForms {
            generation: state.requests.generation(),
            session_id: session_id.clone(),
        },
        Effect::FetchTasks {
            session_id: session_id.clone(),
        },
    ];
    effects.push(fetch_active(state));
    effects.extend(fetch_new_ancestors(state, &[]));
    effects
}

/// Refresh live queues from this listing and any cached task branch that
/// just entered scope. Task traversal has its own deduplication.
pub(super) fn fetch_task_requests(
    state: &AppState,
    before_scope: &[String],
    refreshed_parent: Option<&str>,
) -> Vec<Effect> {
    let scope = state.request_scope();
    let generation = state.requests.generation();
    let mut seen = HashSet::new();
    let mut effects = Vec::new();
    for task in state.tasks.tasks() {
        if !matches!(task.status, TaskStatus::Running | TaskStatus::Waiting) {
            continue;
        }
        let Some(id) = task.session_id.as_ref() else {
            continue;
        };
        if state.active_session() != Some(id.as_str())
            && scope.contains(id)
            && (refreshed_parent == Some(task.parent_id.as_str()) || !before_scope.contains(id))
            && seen.insert(id)
        {
            effects.push(Effect::FetchPermissions {
                session_id: id.clone(),
                generation,
            });
            effects.push(Effect::FetchForms {
                session_id: id.clone(),
                generation,
            });
        }
    }
    effects
}

pub(super) fn sync_attachment(state: &mut AppState, parent: &str, child: &str) {
    state.tasks.reconcile_attachment(parent, child);
    let hint = state
        .sessions
        .get(child)
        .and_then(|summary| summary.resumed_parent_id.as_deref());
    if hint == Some(parent) && state.tasks.attachment_hint(child, hint).is_none() {
        state.sessions.set_attachment(child, None);
    }
}

fn finish_queue_read(pending: &mut BTreeMap<String, u64>, session_id: &str, generation: u64) {
    if pending.get(session_id) == Some(&generation) {
        pending.remove(session_id);
    }
}
