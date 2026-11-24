//! The pure reducer.
//!
//! Every rule that changes state lives here. The only I/O this module knows
//! about is the list of [`Effect`] values it returns; it never reads a clock,
//! touches a file or emits a random value, so replaying a fixture twice yields
//! the same state.

use crate::app::{
    AnswerKind, AppState, CatalogPart, ConnectionStatus, Notice, RetryClock, StopAsk,
};
use crate::composer::Mode;
use crate::config::ScreenMode;
use crate::msg::{Effect, Msg};
use crate::overlay::{Overlay, RowKind, surface_rows};
use crate::session::SessionStatus;
use crate::settings::{Setting, step_theme};
use crate::slash::{self, tell, warn};
use crate::transcript::{MESSAGE_WINDOW, MessageKind, PAGE_SIZE, TranscriptMessage};
use crate::transcript::{SkillLoadStatus, ToolInput, ToolStatus};
use crate::workflow::{
    ApprovalDecision, ApprovalDialog, WorkflowDialog, script_digest, workflow_finished,
};
use plasma_protocol::SessionInfo;
use plasma_protocol::{
    Event, FinishReason, FormInfo, InboxUser, ModelRef, PermissionRequest, StructuredError,
    TaskInfo, TaskStatus, TokenUsage, ToolContent, WorkflowRun, WorkflowStatus, WorkflowStep,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashSet;

/// One line appended when a live stream drops.
pub const CONNECTION_LOST: &str = "connection lost; reconnecting";

/// The connection error, and the notice that replaces `CONNECTION_LOST`, when
/// there is no server registration to follow: it comes back when a server
/// starts, so this is not a wait to ride out silently.
pub const SERVER_GONE: &str = "server not running; run plasma";

/// Apply one message and return the work the I/O edge must perform.
pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    let mut effects = reduce(state, msg);
    effects.retain(|effect| {
        let (pending, session_id, generation) = match effect {
            Effect::FetchPermissions {
                session_id,
                generation,
            } => (
                &mut state.requests.pending_permissions,
                session_id,
                generation,
            ),
            Effect::FetchForms {
                session_id,
                generation,
            } => (&mut state.requests.pending_forms, session_id, generation),
            _ => return true,
        };
        if pending.get(session_id) == Some(generation) {
            return false;
        }
        pending.insert(session_id.clone(), *generation);
        true
    });
    hold_while_scrolled(state);
    if state.stop_ask.is_some()
        && state
            .requests
            .permission_in(&state.request_scope())
            .is_some()
    {
        state.stop_ask = None;
    }
    effects
}

/// Jump to the newest output and let go of the older pages the view held.
fn follow_transcript(state: &mut AppState) {
    state.older_fetches.clear();
    state.history_prepended = false;
    for session_id in std::mem::take(&mut state.history_holds) {
        state.transcript.release(&session_id);
    }
    state.scroll.follow();
}

/// Hold the active session's transcript while the view is scrolled up, and
/// release it once the view follows again or another session is shown.
/// [`crate::TranscriptScroll::measure`] keeps rows in view only when rows are
/// added below; a trim would remove rows above.
fn hold_while_scrolled(state: &mut AppState) {
    let wanted = (!state.scroll.following())
        .then(|| state.active_session.clone())
        .flatten();
    if state.scroll_hold == wanted {
        return;
    }
    if let Some(previous) = state.scroll_hold.take() {
        state.transcript.release(&previous);
    }
    if let Some(session_id) = &wanted {
        state.transcript.hold(session_id);
    }
    state.scroll_hold = wanted;
}

fn reduce(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Event(event) => {
            if !state
                .connection
                .record_event(&event.id, event.durable.is_some())
            {
                return Vec::new();
            }
            let mut effects = reduce_event(state, &event);
            if state.connection.take_resync() {
                effects.extend(resync(state));
            }
            effects
        }
        Msg::Connection {
            status,
            attempt,
            error,
        } => apply_connection(state, status, attempt, error),
        Msg::Tick { now } => {
            state.connection.tick(now);
            if let Some((_, notice, clock)) = &mut state.retry_notice {
                let text = clock.text(now);
                if notice.text != text {
                    notice.text = text;
                }
            }
            if state.notice.as_ref().is_some_and(|notice| !notice.error)
                && now >= *state.notice_until.get_or_insert(now + 3_000.0)
            {
                state.notice = None;
                state.notice_until = None;
            }
            if let Some(checking) = &mut state.saved_input_notice
                && now >= *checking.until.get_or_insert(now + 3_000.0)
            {
                state.saved_input_notice = None;
            }
            if state
                .system_stats
                .as_ref()
                .is_some_and(|(directory, _, sampled_at)| {
                    state.location.directory() != Some(directory.as_str())
                        || now - sampled_at > 15_000.0
                })
            {
                state.system_stats = None;
            }
            let mut effects = stem_poll(state, now);
            if state.connection.take_resync() {
                effects.extend(resync(state));
            } else {
                if state.connection.take_reread() {
                    effects.extend(reread(state));
                }
                effects.extend(reconcile_inputs(state, false));
            }
            effects
        }
        Msg::Shutdown => {
            state.connection.shutdown();
            state.workflow.clear_live();
            Vec::new()
        }
        Msg::AcceptPromptSuggestion => {
            if let Some(text) = state.prompt_suggestion().map(str::to_owned) {
                state.clear_suggestion();
                state.composer.set_draft(text);
            }
            Vec::new()
        }
        Msg::RestoreDraft {
            session_id,
            revision,
            snapshot,
        } => {
            if state.active_session() == Some(session_id.as_str())
                && state.composer.revision() == revision
            {
                state.composer.recover(snapshot);
            }
            Vec::new()
        }
        Msg::SubmitPrompt => {
            state.clear_suggestion();
            if !slash::keeps_place(state) {
                follow_transcript(state);
            }
            submit_prompt(state)
        }
        Msg::PromptAdmitted { client_id, item } => {
            retire_input_notice(state, &item.session_id, &item.id);
            resolve_saved_input_check(state, &item.session_id, &item.id);
            admit_prompt(state, &client_id, &item)
        }
        Msg::PromptRejected { client_id, reason } => reject_prompt(state, &client_id, &reason),
        Msg::SessionCreated { info, text } => session_created(state, &info, text),
        Msg::SessionCreateFailed { text, message } => {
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
        Msg::PromptChecking { client_id } => {
            if let Some(entry) = state.composer.pending_mut(&client_id) {
                entry.submission = crate::prompt::PromptSubmission::Checking;
            }
            reconcile_inputs(state, false)
        }
        Msg::CheckSavedInputs {
            session_id,
            input_ids,
        } => {
            state
                .saved_input_checks
                .retain(|_, owner| owner != &session_id);
            let mut registered = false;
            for id in input_ids {
                if !state.input_receipts.contains_key(&id)
                    && !state.composer.pending().any(|entry| entry.prompt_id == id)
                {
                    state.saved_input_checks.insert(id, session_id.clone());
                    registered = true;
                }
            }
            if registered {
                reconcile_inputs(state, false)
            } else {
                Vec::new()
            }
        }
        Msg::InputReceiptLoaded(receipt) => apply_receipt(state, receipt),
        Msg::InputReceiptFetched { token, receipt } => {
            if release_obsolete_input_lookup(state, &receipt.session_id, &receipt.request_id, token)
            {
                return reconcile_inputs(state, false);
            }
            if !state.owns_input_lookup(&receipt.session_id, &receipt.request_id, token) {
                return Vec::new();
            }
            state.input_fetches.remove(&receipt.request_id);
            apply_receipt(state, receipt)
        }
        Msg::InputReceiptFailed {
            token,
            session_id,
            input_id,
            error,
        } => {
            if release_obsolete_input_lookup(state, &session_id, &input_id, token) {
                return reconcile_inputs(state, false);
            }
            let Some(foreground) = complete_input_lookup(state, &session_id, &input_id, token)
            else {
                return Vec::new();
            };
            if foreground && matches!(error, plasma_protocol::Error::NotFound(_)) {
                if let Some(checking) = &state.saved_input_notice {
                    if checking.session_id != session_id || !checking.input_ids.contains(&input_id)
                    {
                        return Vec::new();
                    }
                    state.saved_input_notice = None;
                }
                state.input_notice =
                    Some((session_id, input_id, Notice::error("session not found")));
            }
            Vec::new()
        }
        Msg::InputReceiptAbsent {
            token,
            session_id,
            input_id,
        } => {
            if release_obsolete_input_lookup(state, &session_id, &input_id, token) {
                return reconcile_inputs(state, false);
            }
            if complete_input_lookup(state, &session_id, &input_id, token).is_none() {
                return Vec::new();
            }
            retire_input_notice(state, &session_id, &input_id);
            resolve_saved_input_check(state, &session_id, &input_id);
            // The server never got a prompt whose admission failed in transit;
            // send it again under the same id, which the server deduplicates.
            let resend = state
                .composer
                .pending()
                .find(|entry| {
                    entry.prompt_id == input_id
                        && entry.session_id == session_id
                        && entry.submission == crate::prompt::PromptSubmission::Checking
                })
                .cloned();
            if let Some(entry) = resend {
                if let Some(pending) = state.composer.pending_mut(&entry.client_id) {
                    pending.submission = crate::prompt::PromptSubmission::Sending;
                }
                return vec![Effect::AdmitPrompt {
                    client_id: entry.client_id,
                    prompt_id: entry.prompt_id,
                    intent: entry.intent,
                    session_id: entry.session_id,
                    text: entry.text,
                    files: entry.files,
                }];
            }
            let known = state.queued.contains_key(&input_id)
                || state
                    .composer
                    .pending()
                    .any(|entry| entry.prompt_id == input_id && entry.session_id == session_id);
            if !known {
                state.input_missing.insert(input_id);
            }
            Vec::new()
        }
        Msg::RetryPrompt { rejection_id } => retry_prompt(state, &rejection_id),
        Msg::FilesFound {
            query,
            directory,
            entries,
        } => {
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
        Msg::SessionLoaded(info) => {
            let before: Vec<_> = task_lineage(state).into_iter().map(str::to_owned).collect();
            state.sessions.insert(&info);
            state
                .workflow
                .apply_usage(&info.id, info.cost, &info.tokens);
            let mut effects = follow_directory(state, &info);
            if state.connection.is_connected() && before.contains(&info.id) {
                effects.extend(fetch_new_ancestors(state, &before));
            }
            effects
        }
        Msg::MessagesLoaded {
            session_id,
            messages,
            cursor,
            generation,
        } => {
            if state
                .message_fetches
                .get(&session_id)
                .is_some_and(|newest| generation < *newest)
            {
                return Vec::new();
            }
            let messages = history_messages(state, &session_id, &messages);
            state.transcript.replace_messages(
                &session_id,
                messages,
                cursor.as_deref(),
                state
                    .message_positions
                    .remove(&session_id)
                    .unwrap_or_else(|| state.transcript.revision()),
            );
            reconcile_inputs(state, false)
        }
        Msg::ActiveLoaded {
            sessions,
            generation,
        } => {
            apply_active(state, &sessions, generation);
            Vec::new()
        }
        Msg::OlderMessagesLoaded {
            session_id,
            messages,
            cursor,
        } => {
            if state.older_fetches.remove(&session_id).is_none() {
                return Vec::new();
            }
            state.history_prepended |= state.active_session.as_deref() == Some(&session_id);
            let messages = history_messages(state, &session_id, &messages);
            state
                .transcript
                .prepend_messages(&session_id, messages, cursor.as_deref());
            reconcile_inputs(state, false)
        }
        Msg::OlderMessagesFailed {
            session_id,
            message,
        } => {
            if state.older_fetches.remove(&session_id).is_some() {
                state.transcript.append_notice(
                    &session_id,
                    state.connection.now(),
                    &format!("history: {message}"),
                );
            }
            Vec::new()
        }
        Msg::LoadOlder => {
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
        Msg::HoldTranscript { session_id } => {
            state.transcript.hold(&session_id);
            Vec::new()
        }
        Msg::ReleaseTranscript { session_id } => {
            state.transcript.release(&session_id);
            Vec::new()
        }
        Msg::PermissionsLoaded {
            session_id,
            requests,
            generation,
        } => {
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
        Msg::FormsLoaded {
            session_id,
            forms,
            generation,
        } => {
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
        Msg::QuestionsLoaded(questions) => {
            state.requests.replace_questions(questions);
            Vec::new()
        }
        Msg::QueueReadFailed {
            session_id,
            generation,
            forms,
            retryable,
        } => {
            let pending = if forms {
                &mut state.requests.pending_forms
            } else {
                &mut state.requests.pending_permissions
            };
            finish_queue_read(pending, &session_id, generation);
            if retryable {
                state.connection.lose_read();
            }
            Vec::new()
        }
        Msg::ReadRetry => {
            state.connection.lose_read();
            Vec::new()
        }
        Msg::TasksLoaded { session_id, tasks } => {
            let before: Vec<_> = task_lineage(state).into_iter().map(str::to_owned).collect();
            let before_scope = state.request_scope();
            state.workflow.task_refresh_seen.insert(session_id.clone());
            state.workflow.replace_tasks(&session_id, tasks);
            let attachments: HashSet<_> = state
                .sessions
                .summaries()
                .into_iter()
                .filter(|summary| summary.resumed_parent_id.as_deref() == Some(session_id.as_str()))
                .map(|summary| summary.id.clone())
                .chain(
                    state
                        .workflow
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
                .workflow
                .tasks()
                .filter(|task| task.parent_id == session_id)
                .filter_map(|task| {
                    let child = task.session_id.clone()?;
                    let live = matches!(task.status, TaskStatus::Running | TaskStatus::Waiting);
                    (live || state.workflow.tasks().any(|task| task.parent_id == child))
                        .then_some(child)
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
                if !lineage.contains(&child)
                    && state.workflow.task_refresh_seen.insert(child.clone())
                {
                    effects.push(Effect::FetchTasks { session_id: child });
                }
            }
            effects
        }
        Msg::WorkflowsLoaded { session_id, runs } => {
            settle(state, Overlay::Workflows);
            match state.workflow.apply_runs(&session_id, &runs) {
                Some(run_id) => vec![Effect::FetchWorkflow { run_id }],
                None => Vec::new(),
            }
        }
        Msg::WorkflowLoaded(detail) => {
            let active_session = state.active_session.clone();
            state
                .workflow
                .apply_detail(&detail, active_session.as_deref());
            settle(state, Overlay::Workflows);
            Vec::new()
        }
        Msg::WorkflowRecentLoaded(runs) => {
            state.workflow.apply_recent(&runs);
            settle(state, Overlay::Workflows);
            Vec::new()
        }
        Msg::WorkflowDefinitionsLoaded {
            session_id,
            definitions,
        } => {
            state.workflow.apply_definitions(&session_id, definitions);
            Vec::new()
        }
        Msg::WorkflowScriptLoaded {
            session_id,
            workflow,
            input,
            script,
        } => launch(state, &session_id, &workflow, input, Some(script), None),
        Msg::WorkflowScriptFailed {
            session_id,
            workflow,
            input,
            message,
        } => launch(state, &session_id, &workflow, input, None, Some(message)),
        Msg::WorkflowStarted(run) => {
            let active_session = state.active_session.clone();
            state.workflow.set_dialog(None);
            state.workflow.apply_run(&run, active_session.as_deref());
            note(state, &format!("started workflow {}", run.workflow));
            vec![
                Effect::FetchWorkflow {
                    run_id: run.id.clone(),
                },
                Effect::FetchWorkflowDefinitions {
                    session_id: run.session_id.clone(),
                },
            ]
        }
        Msg::WorkflowSaved(definition) => {
            let scope = match state.workflow.dialog() {
                Some(WorkflowDialog::Save(dialog)) => dialog.scope,
                _ => Default::default(),
            };
            state.workflow.set_dialog(None);
            note(
                state,
                &format!("saved workflow {} ({})", definition.name, scope.label()),
            );
            state.active_session().map_or_else(Vec::new, |session_id| {
                vec![Effect::FetchWorkflowDefinitions {
                    session_id: session_id.to_string(),
                }]
            })
        }
        Msg::WorkflowActionFailed { message } => {
            if matches!(state.workflow.dialog(), Some(WorkflowDialog::Save(_))) {
                state.workflow.save_error(message);
                return Vec::new();
            }
            note(state, &format!("workflow: {message}"));
            Vec::new()
        }
        Msg::AskStop { tasks, label } => {
            if tasks.is_empty() {
                tell(state, "no running subagent to stop");
                return Vec::new();
            }
            warn(
                state,
                &format!("stop {label}? y confirms, any other key keeps it"),
            );
            state.stop_ask = Some(StopAsk { tasks, label });
            Vec::new()
        }
        Msg::AnswerStop { yes } => {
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
        Msg::WorkflowOpen { run_id } => open_workflow(state, run_id),
        Msg::WorkflowMove { delta } => match state.workflow.move_selection(delta) {
            Some(session_id) => vec![fetch_newest(state, session_id, PAGE_SIZE)],
            None => Vec::new(),
        },
        Msg::WorkflowDrill => workflow_drill(state),
        Msg::WorkflowScroll { delta, max } => {
            state.workflow.scroll(delta, max);
            Vec::new()
        }
        Msg::WorkflowBack => {
            let had_view = state.workflow.view().is_some();
            if state.workflow.back() {
                return Vec::new();
            }
            if !had_view {
                state.overlays.pop();
            }
            Vec::new()
        }
        Msg::WorkflowCycleFilter => {
            state.workflow.cycle_filter();
            Vec::new()
        }
        Msg::WorkflowClose => {
            state.workflow.close_view();
            if state.overlays.top() == Some(Overlay::Workflows) {
                state.overlays.pop();
            }
            Vec::new()
        }
        Msg::WorkflowPause => workflow_pause(state),
        Msg::WorkflowStop { run_id } => workflow_stop(state, run_id),
        Msg::WorkflowRestart => {
            let Some(task_id) = state.workflow.restart_target() else {
                note(state, "workflow: select an agent to restart");
                return Vec::new();
            };
            vec![Effect::RestartTask { task_id }]
        }
        Msg::WorkflowSaveOpen => {
            if state
                .unsupported
                .blocks(plasma_protocol::client::WORKFLOW_SAVE.id)
            {
                note(state, "saving a workflow is not available in this build");
                return Vec::new();
            }
            state.workflow.open_save();
            Vec::new()
        }
        Msg::WorkflowSaveName { value } => {
            state.workflow.save_name_push(value);
            Vec::new()
        }
        Msg::WorkflowSaveBackspace => {
            state.workflow.save_name_pop();
            Vec::new()
        }
        Msg::WorkflowSaveScope => {
            state.workflow.toggle_save_scope();
            Vec::new()
        }
        Msg::WorkflowSaveSubmit => workflow_save_submit(state),
        Msg::WorkflowApproval { decision } => workflow_approval(state, decision),
        Msg::WorkflowApprovals => push_overlay(state, Overlay::Approvals),
        Msg::WorkflowRevoke { workflow } => {
            let Some(project) = state.location.directory().map(str::to_string) else {
                return Vec::new();
            };
            if !state.workflow.revoke_approval(&project, &workflow) {
                return Vec::new();
            }
            settle(state, Overlay::Approvals);
            note(state, &format!("revoked the saved approval for {workflow}"));
            vec![Effect::PersistApprovals(state.workflow.approvals().clone())]
        }
        Msg::StateLoaded(approvals) => {
            state.workflow.set_approvals(approvals);
            Vec::new()
        }
        Msg::LocationLoaded(info) => {
            if state.location.directory() != Some(info.directory.as_str()) {
                state.catalog.commands = Default::default();
                state.catalog.skills = Default::default();
            }
            state.location.info = Some(*info);
            vec![Effect::FetchVcs]
        }
        Msg::MermaidRendered { .. } => Vec::new(),
        Msg::VcsLoaded { branch } => {
            state.location.branch = branch;
            Vec::new()
        }
        Msg::ConfigLoaded(entries) => {
            state.location.config.apply(&entries);
            Vec::new()
        }
        Msg::SessionsLoaded(sessions) => {
            let before: Vec<_> = task_lineage(state).into_iter().map(str::to_owned).collect();
            let before_scope = state.request_scope();
            for info in &sessions {
                state.sessions.insert(info);
                let parent = state
                    .workflow
                    .attachment_hint(&info.id, info.resumed_parent_id.as_deref())
                    .map(str::to_owned);
                state.sessions.set_attachment(&info.id, parent);
                state
                    .workflow
                    .apply_usage(&info.id, info.cost, &info.tokens);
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
        Msg::ModelsLoaded(models) => {
            state.catalog.models.succeed(models);
            settle(state, Overlay::Models);
            settle(state, Overlay::Effort);
            Vec::new()
        }
        Msg::AgentsLoaded(agents) => {
            state.catalog.agents.succeed(agents);
            Vec::new()
        }
        Msg::CommandsLoaded(commands) => {
            state.catalog.commands.succeed(commands);
            settle(state, Overlay::Palette);
            Vec::new()
        }
        Msg::ReferencesLoaded(references) => {
            state.catalog.references.succeed(references);
            settle(state, Overlay::Palette);
            Vec::new()
        }
        Msg::CatalogFailed { part, error } => {
            match part {
                CatalogPart::Sessions => state.sessions.fail(error.clone()),
                CatalogPart::Models => state.catalog.models.fail(error.clone()),
                CatalogPart::Agents => state.catalog.agents.fail(error.clone()),
                CatalogPart::Commands => state.catalog.commands.fail(error.clone()),
                CatalogPart::References => state.catalog.references.fail(error.clone()),
                CatalogPart::Skills => state.catalog.skills.fail(error.clone()),
                CatalogPart::Mcp => state.catalog.mcp.fail(error.clone()),
                CatalogPart::Stems => state.catalog.stems.fail(error.clone()),
                CatalogPart::Aclp => state.catalog.aclp.fail(error.clone()),
                CatalogPart::Integrations => state.catalog.integrations.fail(error.clone()),
                CatalogPart::Workflows => {}
            }
            if let Some(surface) = state.overlays.surface_mut(part.overlay()) {
                surface.fail(error);
            }
            Vec::new()
        }
        Msg::ReplyPermission {
            request_id,
            decision,
        } => reply_permission(state, &request_id, decision),
        Msg::ReplyForm { form_id } => reply_form(state, &form_id),
        Msg::CancelForm { form_id } => cancel_form(state, &form_id),
        Msg::OpenQuestion { form_id } => open_question(state, &form_id),
        Msg::DismissQuestion { form_id } => dismiss_question(state, &form_id),
        Msg::Interrupt => interrupt(state),
        Msg::Background => state
            .active_session
            .clone()
            .map(|session_id| vec![Effect::Background { session_id }])
            .unwrap_or_default(),
        Msg::ModelSelected {
            provider_id,
            model_id,
            variant,
        } => switch_model(state, &provider_id, &model_id, variant),
        Msg::CommandSubmitted {
            session_id,
            name,
            text,
        } => {
            let now = state.connection.now();
            let detail = if text.trim().is_empty() {
                format!("/{name}")
            } else {
                format!("/{name} {}", text.trim())
            };
            state.transcript.append_notice(&session_id, now, &detail);
            Vec::new()
        }
        Msg::HomeMove { delta } => {
            crate::home::step(state, delta);
            Vec::new()
        }
        Msg::HomeOpen => crate::home::open(state),
        Msg::HomeClear => {
            state.home_sel = None;
            state.home_on = false;
            Vec::new()
        }
        Msg::ActionCompleted => Vec::new(),
        Msg::ModelSelectionLoaded(selection) => {
            apply_model_selection(state, selection);
            Vec::new()
        }
        Msg::ModelSelectionSaved {
            session_id,
            result: Ok(selection),
        } => {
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
        Msg::ModelSelectionSaved {
            result: Err(error), ..
        } => {
            warn(state, &error);
            Vec::new()
        }
        Msg::ActionFailed {
            session_id,
            message,
        } => {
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
        Msg::SelectSession { session_id } => select_session(state, &session_id),
        Msg::ResolvePermission { request_id } => {
            if state.requests.resolve_permission(&request_id).is_some() {
                state.requests.reset_scroll();
            }
            Vec::new()
        }
        Msg::ResolveForm { form_id } => {
            if state.requests.resolve_form(&form_id).is_some() {
                state.requests.reset_scroll();
            }
            Vec::new()
        }
        Msg::ToggleReasoning => {
            if let Some(session_id) = state.active_session.clone() {
                state.overlays.toggle_reasoning(&session_id);
            }
            Vec::new()
        }
        Msg::PushOverlay { overlay } => push_overlay(state, overlay),
        Msg::PopOverlay => {
            state.overlays.pop();
            Vec::new()
        }
        Msg::OverlayFilter { filter } => {
            if state.overlays.top() == Some(Overlay::Search)
                && let Some(search) = &mut state.search
            {
                search.query(&filter);
            }
            if let Some(surface) = state.overlays.top_surface_mut() {
                surface.set_filter(filter);
            }
            Vec::new()
        }
        Msg::InspectRefresh => {
            if state.overlays.top() != Some(Overlay::Inspect) {
                return Vec::new();
            }
            state.catalog.mcp.begin();
            let mut effects = vec![Effect::FetchMcp];
            if let Some(session_id) = state.active_session.clone() {
                state.inspect_context = None;
                state.inspect_tools = None;
                effects.push(Effect::FetchInspectContext {
                    session_id: session_id.clone(),
                });
                effects.push(Effect::FetchInspectTools { session_id });
            }
            effects
        }
        Msg::SearchScroll { delta } => {
            if let Some(search) = &mut state.search {
                search.scroll(delta);
            }
            Vec::new()
        }
        Msg::InspectScroll { delta } => {
            let Some(surface) = state
                .overlays
                .top_surface()
                .filter(|surface| surface.kind() == Overlay::Inspect && surface.inspect_tab() == 1)
            else {
                return Vec::new();
            };
            let items = state
                .inspect_context
                .as_ref()
                .filter(|(id, _)| Some(id.as_str()) == state.active_session())
                .and_then(|(_, result)| result.as_ref().ok())
                .and_then(|context| {
                    context
                        .categories
                        .iter()
                        .filter(|category| category.tokens > 0)
                        .nth(surface.selected())
                })
                .map_or(0, |category| category.items.len());
            if let Some(surface) = state.overlays.top_surface_mut() {
                surface.scroll_inspect_items(delta, items);
            }
            Vec::new()
        }
        Msg::OverlayMove { delta } => {
            if state.overlays.top() == Some(Overlay::Search) {
                if let Some(search) = &mut state.search {
                    search.navigate(delta);
                }
                return Vec::new();
            }
            let rows = state
                .overlays
                .top_surface()
                .map(|surface| {
                    if surface.kind() == Overlay::Inspect {
                        match surface.inspect_tab() {
                            1 => state
                                .inspect_context
                                .as_ref()
                                .filter(|(id, _)| Some(id.as_str()) == state.active_session())
                                .and_then(|(_, result)| result.as_ref().ok())
                                .map_or(0, |context| {
                                    context
                                        .categories
                                        .iter()
                                        .filter(|category| category.tokens > 0)
                                        .count()
                                }),
                            2 => state
                                .inspect_tools
                                .as_ref()
                                .filter(|(id, _)| Some(id.as_str()) == state.active_session())
                                .and_then(|(_, result)| result.as_ref().ok())
                                .map_or(0, |tools| tools.tools.len()),
                            3 => state.catalog.mcp.items.len(),
                            _ => 0,
                        }
                    } else {
                        surface_rows(state, surface).len()
                    }
                })
                .unwrap_or(0);
            if let Some(surface) = state.overlays.top_surface_mut() {
                surface.move_selection(delta, rows);
                if surface.kind() == Overlay::Inspect {
                    surface.scroll_inspect_items(0, 0);
                }
            }
            skip_titles(state, delta, rows);
            Vec::new()
        }
        Msg::OverlayAccept => overlay_accept(state, false),
        Msg::OverlaySideways { delta } => match state.overlays.top() {
            Some(Overlay::Inspect) => {
                if let Some(surface) = state.overlays.top_surface_mut() {
                    surface.move_inspect_tab(delta);
                }
                Vec::new()
            }
            Some(Overlay::Settings) => {
                let setting = state
                    .overlays
                    .top_surface()
                    .and_then(|s| surface_rows(state, s).items().get(s.selected()).cloned())
                    .and_then(|row| Setting::from_id(&row.id));
                let id = state
                    .overlays
                    .top_surface()
                    .and_then(|s| surface_rows(state, s).items().get(s.selected()).cloned())
                    .map(|row| row.id);
                match (setting, id.as_deref()) {
                    (Some(setting), _) => change_setting(state, setting, delta.signum()),
                    (None, Some(id @ ("info:fast" | "info:reasoning here"))) => {
                        session_setting(state, id)
                    }
                    (None, Some(id)) if id.starts_with("skill:") => session_setting(state, id),
                    (None, Some("compact:at")) => {
                        let cur = state.location.config.compaction.and_then(|c| c.at);
                        vec![Effect::SetCompactionAt(crate::settings::step_compact_at(
                            cur,
                            delta.signum(),
                        ))]
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        },
        Msg::SessionsScope => {
            if state
                .overlays
                .top_surface()
                .is_some_and(|surface| surface.kind() == Overlay::Sessions)
            {
                state.sessions.here_only = !state.sessions.here_only;
                if let Some(surface) = state.overlays.surface_mut(Overlay::Sessions) {
                    let filter = surface.filter().to_string();
                    surface.set_filter(filter);
                }
            }
            Vec::new()
        }
        Msg::ScrollRequests { delta, total_rows } => {
            state.requests.scroll_by(delta, total_rows);
            Vec::new()
        }
        Msg::ScrollTranscript { delta } => {
            state.scroll.scroll(delta);
            if delta > 0 && state.scroll.following() {
                state.older_fetches.clear();
                state.history_prepended = false;
                for session_id in std::mem::take(&mut state.history_holds) {
                    state.transcript.release(&session_id);
                }
            }
            Vec::new()
        }
        Msg::FollowTranscript => {
            follow_transcript(state);
            Vec::new()
        }
        Msg::SettingsLoaded(settings) => {
            state.settings = settings;
            Vec::new()
        }
        Msg::SkillsLoaded(skills) => {
            state.catalog.skills.succeed(skills);
            settle(state, Overlay::Skills);
            Vec::new()
        }
        Msg::AclpLoaded(servers) => {
            state.catalog.aclp.succeed(servers);
            settle(state, Overlay::Aclp);
            Vec::new()
        }
        Msg::CompactionAtSaved(at) => {
            let mut c = state.location.config.compaction.unwrap_or_default();
            c.at = Some(at);
            state.location.config.compaction = Some(c);
            tell(state, &format!("compacts at {at}% of the window"));
            Vec::new()
        }
        Msg::SkillSettingsLoaded { settings, saved } => {
            state.skill_settings = Some(settings);
            if !saved {
                return Vec::new();
            }
            let onoff = |on: bool| if on { "on" } else { "off" };
            tell(
                state,
                &format!(
                    "skills {}, model loading {}",
                    onoff(settings.enabled),
                    onoff(settings.model)
                ),
            );
            state.catalog.commands.begin();
            vec![Effect::FetchCommands]
        }
        Msg::AclpChanged => {
            if let Some(surface) = state.overlays.surface_mut(Overlay::Aclp) {
                surface.begin();
            }
            state.catalog.aclp.begin();
            vec![Effect::FetchAclp]
        }
        Msg::AclpTested { name, result } => {
            let text = match result {
                Ok(p) => {
                    let mut lines = vec![format!(
                        "{name}: handshake {}",
                        p.handshake
                            .map_or_else(|| format!("ok, {} ms", p.ms), |e| format!("failed: {e}"))
                    )];
                    lines.push(match p.discovery {
                        None => format!(
                            "discovery ok{}",
                            p.name.map_or(String::new(), |n| format!(" ({n})"))
                        ),
                        Some(e) => format!("no discovery document ({e})"),
                    });
                    if !p.missing.is_empty() {
                        lines.push(format!(
                            "the server does not list: {}",
                            p.missing.join(", ")
                        ));
                    }
                    lines.join("\n")
                }
                Err(e) => format!("{name}: {e}"),
            };
            tell(state, &text);
            Vec::new()
        }
        Msg::McpLoaded(servers) => {
            state.catalog.mcp.succeed(servers);
            settle(state, Overlay::Mcp);
            Vec::new()
        }
        Msg::StemsLoaded(stems) => {
            state.catalog.stems.succeed(stems);
            settle(state, Overlay::Stems);
            Vec::new()
        }
        Msg::StemsChanged => {
            if let Some(surface) = state.overlays.surface_mut(Overlay::Stems) {
                surface.begin();
            }
            state.catalog.stems.begin();
            vec![Effect::FetchStems]
        }
        Msg::IntegrationsLoaded(integrations) => {
            state.catalog.integrations.succeed(integrations);
            settle(state, Overlay::Connect);
            Vec::new()
        }
        Msg::BtwAnswered { question, answer } => {
            // A newer question replaced this one; its answer is still coming.
            if state.btw.as_ref().map(|(asked, _)| asked) != Some(&question) {
                return Vec::new();
            }
            match answer {
                Ok(text) => {
                    state.btw = Some((question, Some(text)));
                    settle(state, Overlay::Answer);
                }
                Err(message) => {
                    state.btw = None;
                    state.overlays.close(Overlay::Answer);
                    warn(state, &format!("btw failed: {message}"));
                }
            }
            Vec::new()
        }
        Msg::SessionForked(info) => {
            state.sessions.insert(&info);
            let title = info.title.clone().unwrap_or_else(|| info.id.clone());
            tell(state, &format!("forked into {title}"));
            select_session(state, &info.id)
        }
        Msg::SessionPatched { session_id } => vec![Effect::FetchSession { session_id }],
        Msg::Undone {
            session_id,
            message_id,
            text,
        } => {
            state.queued.remove(&message_id);
            state.transcript.truncate_from(&session_id, &message_id);
            if state.active_session.as_deref() == Some(session_id.as_str())
                && state.composer.draft().is_empty()
            {
                state.composer.set_draft(text);
            }
            tell(state, "took back the last prompt; /redo restores it");
            Vec::new()
        }
        Msg::Redone { session_id } => {
            tell(state, "undo dropped; the history is back");
            vec![fetch_newest(state, session_id, MESSAGE_WINDOW)]
        }
        Msg::McpConfigLoaded(cfg) => crate::manage::open_mcp(state, Some(&cfg)),
        Msg::McpCandidates(cands) => {
            state.manage.cands = cands;
            settle(state, Overlay::Import);
            Vec::new()
        }
        Msg::McpImported(done) => {
            let ok = done.iter().filter(|d| d.error.is_none()).count();
            let mut text = format!("imported {ok} server{}", if ok == 1 { "" } else { "s" });
            for d in done.iter().filter(|d| d.error.is_some()) {
                text.push_str(&format!(
                    "; {}: {}",
                    d.id,
                    d.error.clone().unwrap_or_default()
                ));
            }
            tell(state, &text);
            state.overlays.close(Overlay::Import);
            state.manage.picks.clear();
            if let Some(surface) = state.overlays.surface_mut(Overlay::Mcp) {
                surface.begin();
            }
            state.catalog.mcp.begin();
            vec![Effect::FetchMcp, Effect::FetchMcpCandidates]
        }
        Msg::McpSaved { name, edit } => {
            state.overlays.close(Overlay::Form);
            state.manage.form = None;
            tell(
                state,
                &format!("{} {name}", if edit { "updated" } else { "added" }),
            );
            if let Some(surface) = state.overlays.surface_mut(Overlay::Mcp) {
                surface.begin();
            }
            state.catalog.mcp.begin();
            vec![Effect::FetchMcp]
        }
        Msg::AclpAdded { name } => {
            state.overlays.close(Overlay::Form);
            state.manage.form = None;
            tell(state, &format!("added {name}"));
            if let Some(surface) = state.overlays.surface_mut(Overlay::Aclp) {
                surface.begin();
            }
            state.catalog.aclp.begin();
            vec![Effect::FetchAclp]
        }
        Msg::ManageFailed { message } => {
            settle(state, Overlay::Import);
            crate::manage::failed(state, message)
        }
        Msg::FormInsert { value } => {
            let row = state
                .overlays
                .top_surface()
                .map_or(0, crate::overlay::Surface::selected);
            if let Some(form) = state.manage.form.as_mut() {
                form.insert(row, value);
            }
            Vec::new()
        }
        Msg::FormBackspace => {
            let row = state
                .overlays
                .top_surface()
                .map_or(0, crate::overlay::Surface::selected);
            if let Some(form) = state.manage.form.as_mut() {
                form.backspace(row);
            }
            Vec::new()
        }
        Msg::OverlayKey { key } => match state.overlays.top() {
            Some(Overlay::Sessions) if key == 'r' => overlay_accept(state, true),
            Some(overlay) => crate::manage::key(state, overlay, key),
            None => Vec::new(),
        },
        Msg::McpChanged => {
            if let Some(surface) = state.overlays.surface_mut(Overlay::Mcp) {
                surface.begin();
            }
            state.catalog.mcp.begin();
            vec![Effect::FetchMcp]
        }
        Msg::OAuthStarted {
            integration,
            attempt,
        } => {
            let mut message = format!("open {} to connect {integration}", attempt.url);
            if !attempt.instructions.trim().is_empty() {
                message.push_str(&format!("; {}", attempt.instructions));
            }
            if attempt.mode == "code" {
                message.push_str(&format!(
                    "; or paste the code or redirect URL: /connect {integration} <code>"
                ));
                state.oauth = Some(crate::app::OAuthCode {
                    integration: integration.clone(),
                    attempt: attempt.attempt_id.clone(),
                    expires: attempt.time.expires,
                });
            }
            tell(state, &message);
            vec![Effect::AwaitOAuth {
                integration,
                attempt: attempt.attempt_id,
            }]
        }
        Msg::IntegrationConnected { integration } => {
            // However it connected, a code attempt left open for it is spent.
            if state
                .oauth
                .as_ref()
                .is_some_and(|pending| pending.integration == integration)
            {
                state.oauth = None;
            }
            tell(state, &format!("connected {integration}"));
            state.catalog.integrations.begin();
            state.catalog.models.begin();
            state.catalog.models.loaded = false;
            vec![Effect::FetchIntegrations, Effect::FetchModels]
        }
        Msg::SystemStatsLoaded {
            directory,
            stats,
            sampled_at,
        } => {
            if state.location.directory() == Some(directory.as_str())
                && sampled_at.is_finite()
                && state
                    .system_stats
                    .as_ref()
                    .is_none_or(|(_, _, previous)| sampled_at >= *previous)
            {
                state.system_stats = Some((directory, stats, sampled_at));
            }
            Vec::new()
        }
        Msg::InspectContextLoaded { session_id, result } => {
            if state.active_session() == Some(session_id.as_str()) {
                state.inspect_context = Some((session_id, result));
            }
            Vec::new()
        }
        Msg::InspectToolsLoaded { session_id, result } => {
            if state.active_session() == Some(session_id.as_str()) {
                state.inspect_tools = Some((session_id, result));
            }
            Vec::new()
        }
        Msg::RetryFinished { session_id, result } => {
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
        Msg::Notice { text, error } => {
            if error {
                warn(state, &text);
            } else {
                tell(state, &text);
            }
            Vec::new()
        }
    }
}

/// Store a theme choice; the runtime applies it with the save.
pub(crate) fn set_theme(state: &mut AppState, name: &str) -> Vec<Effect> {
    state.settings.theme = Some(name.to_string());
    tell(state, &format!("theme {name}"));
    vec![Effect::PersistSettings(state.settings.clone())]
}

/// Change one setting and store the result.
/// A `/settings` row below the client settings: it opens what changes it,
/// toggles it in place, or says where it is set.
fn session_setting(state: &mut AppState, id: &str) -> Vec<Effect> {
    let draft = |state: &mut AppState, text: &str| {
        state.overlays.close(Overlay::Settings);
        state.composer.set_draft(text);
        Vec::new()
    };
    match id {
        "info:model" => slash::run_named(state, "models"),
        "info:effort" => slash::run_named(state, "effort"),
        "info:agent" => slash::run_named(state, "agents"),
        "info:fast" => slash::run_named(state, "fast"),
        "info:reasoning here" => {
            if let Some(session_id) = state.active_session.clone() {
                state.overlays.toggle_reasoning(&session_id);
            }
            Vec::new()
        }
        "info:goal" => draft(state, "/goal "),
        "info:directory" => draft(state, "/cd "),
        "info:branch" => {
            tell(state, "switch branches with git; the status line follows");
            Vec::new()
        }
        "info:configured model" => {
            tell(
                state,
                "set it with plasma config set model <cell>/<model>, then plasma stop and plasma",
            );
            Vec::new()
        }
        "info:connection" => {
            tell(
                state,
                "the client reconnects on its own; plasma stop and plasma restart the server",
            );
            Vec::new()
        }
        "skill:enabled" | "skill:model" => {
            let Some(cur) = state.skill_settings else {
                return Vec::new();
            };
            let patch = if id == "skill:enabled" {
                plasma_protocol::SkillSettingsPatch {
                    enabled: Some(!cur.enabled),
                    model: None,
                }
            } else {
                plasma_protocol::SkillSettingsPatch {
                    enabled: None,
                    model: Some(!cur.model),
                }
            };
            vec![Effect::SetSkillSettings(patch)]
        }
        "compact:at" => {
            let cur = state.location.config.compaction.and_then(|c| c.at);
            vec![Effect::SetCompactionAt(crate::settings::step_compact_at(
                cur, 1,
            ))]
        }
        id if id.starts_with("key:") => {
            tell(
                state,
                "rebind keys under [tui.keybinds] in ~/.plasma/config.toml",
            );
            Vec::new()
        }
        _ => Vec::new(),
    }
}

/// Moves on past a section title of `/settings`, which only names the rows
/// under it.
fn skip_titles(state: &mut AppState, delta: isize, rows: usize) {
    for _ in 0..rows {
        let title = state
            .overlays
            .top_surface()
            .filter(|s| s.kind() == Overlay::Settings)
            .and_then(|s| surface_rows(state, s).items().get(s.selected()).cloned())
            .is_some_and(|row| row.kind == RowKind::Header);
        if !title {
            return;
        }
        if let Some(surface) = state.overlays.top_surface_mut() {
            surface.move_selection(delta.signum(), rows);
        }
    }
}

fn change_setting(state: &mut AppState, setting: Setting, delta: isize) -> Vec<Effect> {
    match setting {
        Setting::Screen => {
            let next = match state.screen {
                ScreenMode::Fullscreen => ScreenMode::Inline,
                ScreenMode::Inline => ScreenMode::Fullscreen,
            };
            state.settings.screen = Some(crate::settings::screen_label(next).to_string());
            vec![
                Effect::SetScreen { mode: Some(next) },
                Effect::PersistSettings(state.settings.clone()),
            ]
        }
        Setting::Thinking => {
            let visible = !state.settings.thinking.unwrap_or(true);
            state.settings.thinking = Some(visible);
            if let Some(session_id) = state.active_session.clone() {
                state.overlays.set_reasoning_visible(&session_id, visible);
            }
            vec![Effect::PersistSettings(state.settings.clone())]
        }
        Setting::Theme => {
            let next = step_theme(state.settings.theme_name(), delta);
            set_theme(state, next)
        }
        Setting::Tools => {
            let next = if state.settings.compact_tools() {
                "full"
            } else {
                "compact"
            };
            state.settings.tools = Some(next.to_string());
            vec![Effect::PersistSettings(state.settings.clone())]
        }
    }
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

/// Rereads the stems every 30 s while `/stem` is open, so run states stay live.
fn stem_poll(state: &mut AppState, now: f64) -> Vec<Effect> {
    let live = state.connection.is_connected() && state.overlays.surface(Overlay::Stems).is_some();
    if !live || now - state.stem_polled < 30_000.0 {
        return Vec::new();
    }
    state.stem_polled = now;
    vec![Effect::FetchStems]
}

pub(crate) fn select_session(state: &mut AppState, session_id: &str) -> Vec<Effect> {
    if state.active_session.as_deref() != Some(session_id) {
        state.input_notice = None;
        state.saved_input_notice = None;
        for (_, _, foreground) in state.input_fetches.values_mut() {
            *foreground = false;
        }
        state.retry_notice = None;
        state.retry_feedback = None;
        state.older_fetches.clear();
        state.history_prepended = false;
        for held in std::mem::take(&mut state.history_holds) {
            state.transcript.release(&held);
        }
        state.scroll.reset();
        state.reading.clear();
        state.jump = None;
    }
    // The session left keeps its scope until the next switch: going back
    // shows its page at once, and a child's parent may not be known yet.
    let mut scope = state.transcript_scope();
    state.clear_suggestion();
    state.stop_ask = None;
    state.active_session = Some(session_id.to_string());
    state.composer.select_session(session_id);
    scope.extend(state.transcript_scope());
    state
        .transcript
        .retain(|kept| scope.iter().any(|scoped| scoped == kept));
    state.transcript.ensure(session_id);
    state.overlays.close(Overlay::Sessions);
    state.overlays.close(Overlay::Agents);
    state.workflow.close_view();
    state.workflow.select_for_session(session_id);
    if !state.connection.is_connected() {
        return Vec::new();
    }
    let mut effects = refetch_active(state);
    effects.extend(reconcile_inputs(state, true));
    effects
}

pub(crate) fn push_overlay(state: &mut AppState, overlay: Overlay) -> Vec<Effect> {
    state.manage.confirm = None;
    state.overlays.push(overlay);
    let mut effects = Vec::new();
    match overlay {
        Overlay::Sessions => {
            if !state.sessions.loading() {
                if !state.sessions.loaded()
                    && let Some(surface) = state.overlays.surface_mut(overlay)
                {
                    surface.begin();
                }
                state.sessions.begin();
                effects.push(Effect::FetchSessions { limit: 50 });
                effects.push(fetch_active(state));
            }
        }
        Overlay::Models | Overlay::Effort => {
            if overlay == Overlay::Models || !state.catalog.models.loaded {
                if !state.catalog.models.loaded {
                    state.catalog.models.begin();
                    if let Some(surface) = state.overlays.surface_mut(overlay) {
                        surface.begin();
                    }
                }
                effects.push(Effect::FetchModels);
            }
        }
        Overlay::Search => {
            state.search = Some(crate::search::Search::retained(
                &state.transcript,
                state.active_session().unwrap_or_default(),
                &state.shaped(),
            ));
        }
        Overlay::Agents => {
            if !state.sessions.loaded() {
                state.sessions.begin();
                if let Some(surface) = state.overlays.surface_mut(overlay) {
                    surface.begin();
                }
                effects.push(Effect::FetchSessions { limit: 50 });
            }
        }
        Overlay::Palette => {
            if !state.catalog.commands.loaded {
                state.catalog.commands.begin();
                if let Some(surface) = state.overlays.surface_mut(overlay) {
                    surface.begin();
                }
                effects.push(Effect::FetchCommands);
            }
            if !state.catalog.references.loaded {
                state.catalog.references.begin();
                effects.push(Effect::FetchReferences);
            }
        }
        Overlay::Workflows => {
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchWorkflowRecent);
            if let Some(session_id) = state.active_session.clone() {
                effects.push(Effect::FetchWorkflows {
                    session_id: session_id.clone(),
                });
                effects.push(Effect::FetchWorkflowDefinitions { session_id });
            }
        }
        Overlay::Approvals => {
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.complete();
            }
        }
        Overlay::Skills => {
            state.catalog.skills.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchSkills);
            state.catalog.commands.begin();
            effects.push(Effect::FetchCommands);
        }
        Overlay::Inspect => {
            state.inspect_context = None;
            state.inspect_tools = None;
            if let Some(session_id) = state.active_session.clone() {
                effects.push(Effect::FetchInspectContext {
                    session_id: session_id.clone(),
                });
                effects.push(Effect::FetchInspectTools { session_id });
            }
            state.catalog.mcp.begin();
            effects.push(Effect::FetchMcp);
        }
        Overlay::Mcp => {
            state.catalog.mcp.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchMcp);
            effects.push(Effect::FetchMcpCandidates);
        }
        Overlay::Stems => {
            state.catalog.stems.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchStems);
        }
        Overlay::Aclp => {
            state.catalog.aclp.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchAclp);
            effects.push(Effect::FetchMcpCandidates);
        }
        Overlay::Connect => {
            state.catalog.integrations.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchIntegrations);
        }
        Overlay::Help => {
            if !state.catalog.commands.loaded && !state.catalog.commands.loading {
                state.catalog.commands.begin();
                effects.push(Effect::FetchCommands);
            }
        }
        Overlay::Settings => {
            if !state
                .unsupported
                .blocks(plasma_protocol::client::SKILL_SETTINGS_GET.id)
            {
                effects.push(Effect::FetchSkillSettings);
            }
        }
        Overlay::Questions => effects.push(Effect::FetchQuestions),
        Overlay::Themes | Overlay::Answer | Overlay::Goal | Overlay::Form | Overlay::Import => {}
    }
    effects
}

fn settle(state: &mut AppState, overlay: Overlay) {
    if let Some(surface) = state.overlays.surface_mut(overlay) {
        surface.complete();
    }
}

/// Close the search and scroll the fullscreen transcript to the selected hit.
/// Inline scrollback is the terminal's own, so the read-only view stays.
fn jump_to_match(state: &mut AppState) -> Vec<Effect> {
    if state.screen != crate::config::ScreenMode::Fullscreen {
        return Vec::new();
    }
    let Some(block) = state
        .search
        .as_ref()
        .and_then(|search| search.current())
        .map(|anchor| anchor.block.clone())
    else {
        return Vec::new();
    };
    state.overlays.pop();
    state.jump = Some(crate::search::Jump::Hit(block));
    Vec::new()
}

/// Scroll back to where the last search jump started.
pub(crate) fn return_to_reading(state: &mut AppState) -> Vec<Effect> {
    match state.reading.pop() {
        Some(reading) => state.jump = Some(crate::search::Jump::Return(reading)),
        None => state.set_notice(Notice::info("no reading position to return to")),
    }
    Vec::new()
}

fn overlay_accept(state: &mut AppState, resume: bool) -> Vec<Effect> {
    if state.overlays.top() == Some(Overlay::Search) {
        return jump_to_match(state);
    }
    let Some(surface) = state.overlays.top_surface() else {
        return Vec::new();
    };
    let kind = surface.kind();
    let selected = surface.selected();
    let row = surface_rows(state, surface).items().get(selected).cloned();
    let Some(row) = row else {
        return Vec::new();
    };
    match kind {
        Overlay::Inspect => Vec::new(),
        Overlay::Sessions if row.missing => {
            state.set_notice(Notice::error(
                "that session's directory no longer exists; /cd to another directory first"
                    .to_string(),
            ));
            Vec::new()
        }
        Overlay::Sessions | Overlay::Agents => {
            let mut effects = select_session(state, &row.id);
            if resume && state.connection.is_connected() {
                effects.push(Effect::RetryNow { session_id: row.id });
            }
            effects
        }
        Overlay::Models => {
            let Some(model) = state
                .catalog
                .models
                .items
                .iter()
                .find(|model| crate::overlay::model_key(model) == row.id)
                .cloned()
            else {
                return Vec::new();
            };
            state.overlays.pop();
            let stem = state.stem_model.take();
            if let Some(name) = stem.filter(|_| state.overlays.surface(Overlay::Stems).is_some()) {
                let model = format!("{}/{}", model.provider_id, model.model_id);
                tell(state, &format!("{name} now runs on {model}"));
                return vec![Effect::SetStem {
                    name,
                    enabled: None,
                    model: Some(model),
                }];
            }
            switch_model(state, &model.provider_id, &model.model_id, None)
        }
        Overlay::Palette | Overlay::Help if row.id == "latest" => {
            state.overlays.pop();
            update(state, Msg::FollowTranscript)
        }
        Overlay::Palette => {
            state.composer.set_draft(format!("/{} ", row.id));
            state.overlays.pop();
            Vec::new()
        }
        Overlay::Search => Vec::new(),
        Overlay::Help => {
            if row.kind == RowKind::Command {
                state.composer.set_draft(format!("/{} ", row.id));
                state.overlays.pop();
            }
            Vec::new()
        }
        Overlay::Skills => {
            state.overlays.pop();
            state.composer.set_draft(format!("/{} ", row.id));
            Vec::new()
        }
        Overlay::Questions => open_question(state, &row.id),
        Overlay::Form => crate::manage::accept_form(state, selected),
        Overlay::Import => crate::manage::import_accept(state),
        Overlay::Mcp if row.id.starts_with('@') => match row.id.as_str() {
            "@add" => crate::manage::open_mcp(state, None),
            "@import" => crate::manage::open_import(state),
            _ => {
                tell(state, "connecting Endurance");
                vec![Effect::ImportMcp {
                    ids: vec!["endurance:endurance".to_owned()],
                }]
            }
        },
        Overlay::Stems if row.id.starts_with('@') => {
            state.overlays.close(Overlay::Stems);
            slash::germinate(state)
        }
        Overlay::Stems => {
            let id = state
                .catalog
                .stems
                .items
                .iter()
                .find(|stem| stem.name == row.id)
                .and_then(|stem| stem.last.as_ref())
                .and_then(|run| run.session_id.clone());
            match id {
                Some(id) => {
                    state.overlays.close(Overlay::Stems);
                    select_session(state, &id)
                }
                None => {
                    tell(state, "no run to open yet; r runs it");
                    Vec::new()
                }
            }
        }
        Overlay::Aclp if row.id == "@endurance" => {
            tell(state, "connecting Endurance");
            vec![Effect::AddAclp {
                save: crate::manage::AclpSave {
                    name: "endurance".to_owned(),
                    url: String::new(),
                    events: Vec::new(),
                    delivery: String::new(),
                    token: None,
                    global: true,
                    preset: Some("endurance".to_owned()),
                },
            }]
        }
        Overlay::Aclp if row.id.starts_with('@') => crate::manage::open_aclp(state),
        Overlay::Mcp => {
            let Some(server) = state
                .catalog
                .mcp
                .items
                .iter()
                .find(|server| server.name == row.id)
            else {
                return Vec::new();
            };
            let connect = server.status.status != "connected";
            let name = server.name.clone();
            tell(
                state,
                &format!(
                    "{} {name}",
                    if connect {
                        "connecting"
                    } else {
                        "disconnecting"
                    }
                ),
            );
            vec![Effect::ToggleMcp { name, connect }]
        }
        Overlay::Aclp => {
            let Some(server) = state
                .catalog
                .aclp
                .items
                .iter()
                .find(|server| server.name == row.id)
            else {
                return Vec::new();
            };
            let name = server.name.clone();
            let head = format!(
                "{name}: {} {} {}",
                server.state,
                server.delivery,
                server.events.join(", ")
            );
            crate::slash::aclp_recent(state, Some(&name), &head);
            Vec::new()
        }
        Overlay::Connect => {
            state.overlays.pop();
            let interactive = state
                .catalog
                .integrations
                .items
                .iter()
                .find(|item| item.id == row.id)
                .is_some_and(|item| {
                    item.methods
                        .iter()
                        .any(|method| matches!(method.kind.as_str(), "oauth" | "command"))
                });
            if interactive {
                return slash::connect_interactive(state, &row.id);
            }
            state.composer.set_draft(format!("/connect {} ", row.id));
            Vec::new()
        }
        Overlay::Themes => {
            state.overlays.pop();
            set_theme(state, &row.id)
        }
        Overlay::Effort => {
            state.overlays.pop();
            crate::slash::effort(state, &row.id)
        }
        Overlay::Settings => match Setting::from_id(&row.id) {
            Some(setting) => change_setting(state, setting, 1),
            None => session_setting(state, &row.id),
        },
        Overlay::Answer | Overlay::Goal => {
            state.overlays.pop();
            Vec::new()
        }
        Overlay::Workflows => {
            if row.kind == RowKind::WorkflowDefinition {
                let Some(session_id) = state.active_session().map(str::to_string) else {
                    return Vec::new();
                };
                return launch_definition(state, &session_id, &row.id, None);
            }
            open_workflow(state, row.id)
        }
        Overlay::Approvals => {
            state.overlays.pop();
            Vec::new()
        }
    }
}

/// Read the script through the server before asking, so the dialog shows the
/// bytes the digest covers. The start carries that digest and the server
/// refuses it when the file changed, so an edited file cannot slip through an
/// older approval or the open dialog.
pub(crate) fn launch_definition(
    state: &mut AppState,
    session_id: &str,
    workflow: &str,
    input: Option<String>,
) -> Vec<Effect> {
    if state.workflow.definition(session_id, workflow).is_none() {
        return Vec::new();
    }
    vec![Effect::ReadWorkflowScript {
        session_id: session_id.to_string(),
        workflow: workflow.to_string(),
        input,
    }]
}

fn workflow_run_in_view(state: &AppState) -> Option<String> {
    state
        .workflow
        .view()
        .map(|view| view.run_id.clone())
        .or_else(|| state.workflow.current().map(str::to_string))
}

/// Open a run's view. A run another session owns reports its agents' tasks
/// to that session, so read them for restarts and agent transcripts.
pub(crate) fn open_workflow(state: &mut AppState, run_id: String) -> Vec<Effect> {
    state.workflow.open_run(&run_id);
    let owner = state
        .workflow
        .run(&run_id)
        .map(|run| run.session_id.clone())
        .filter(|session_id| state.active_session.as_deref() != Some(session_id.as_str()));
    let mut effects = vec![Effect::FetchWorkflow { run_id }];
    effects.extend(owner.map(|session_id| Effect::FetchTasks { session_id }));
    effects
}

fn workflow_drill(state: &mut AppState) -> Vec<Effect> {
    if state.workflow.view().is_none() {
        return overlay_accept(state, false);
    }
    // A card's tool calls live in the child transcript; read its newest page
    // when the card opens.
    match state.workflow.drill() {
        Some(session_id) => vec![fetch_newest(state, session_id, PAGE_SIZE)],
        None => Vec::new(),
    }
}

/// `x`: the list row's run, the run in view at the phase list, or the
/// selected running agent.
fn workflow_stop(state: &mut AppState, run_id: Option<String>) -> Vec<Effect> {
    if let Some(run_id) = run_id {
        return vec![Effect::CancelWorkflow { run_id }];
    }
    let Some(view) = state.workflow.view() else {
        return state
            .workflow
            .current()
            .map(|run_id| {
                vec![Effect::CancelWorkflow {
                    run_id: run_id.to_string(),
                }]
            })
            .unwrap_or_default();
    };
    if view.level != crate::workflow::WorkflowLevel::Phases {
        if state
            .unsupported
            .blocks(plasma_protocol::client::WORKFLOW_SKIP.id)
        {
            note(state, "skipping a step is not available in this build");
            return Vec::new();
        }
        return state
            .workflow
            .skip_target()
            .map(|(run_id, step_id)| vec![Effect::SkipWorkflowStep { run_id, step_id }])
            .unwrap_or_default();
    }
    let run_id = view.run_id.clone();
    if state
        .workflow
        .run(&run_id)
        .is_none_or(|run| workflow_finished(run.status))
    {
        return Vec::new();
    }
    vec![Effect::CancelWorkflow { run_id }]
}

fn workflow_pause(state: &mut AppState) -> Vec<Effect> {
    let Some(run_id) = workflow_run_in_view(state) else {
        return Vec::new();
    };
    let Some(run) = state.workflow.run(&run_id) else {
        return Vec::new();
    };
    // A waiting run is held on a person, not stopped: `p` pauses it like a
    // running one.
    match run.status {
        WorkflowStatus::Paused => vec![Effect::ResumeWorkflow { run_id }],
        _ => vec![Effect::PauseWorkflow { run_id }],
    }
}

fn workflow_save_submit(state: &mut AppState) -> Vec<Effect> {
    let Some(WorkflowDialog::Save(dialog)) = state.workflow.dialog().cloned() else {
        return Vec::new();
    };
    let name = crate::workflow::slug(dialog.name.trim());
    vec![Effect::SaveWorkflow {
        run_id: dialog.run_id,
        name,
        scope: dialog.scope,
    }]
}

fn workflow_approval(state: &mut AppState, decision: ApprovalDecision) -> Vec<Effect> {
    let Some(WorkflowDialog::Approval(dialog)) = state.workflow.dialog().cloned() else {
        return Vec::new();
    };
    if decision == ApprovalDecision::Deny {
        state.workflow.set_dialog(None);
        note(state, &format!("launch of {} denied", dialog.workflow));
        return Vec::new();
    }
    // Consent covers bytes the operator saw; a script the server could not
    // read has none to approve.
    if dialog.script.is_none() {
        state.workflow.set_dialog(None);
        note(
            state,
            &format!(
                "launch of {} not started: its script could not be read",
                dialog.workflow
            ),
        );
        return Vec::new();
    }
    let mut effects = Vec::new();
    if decision == ApprovalDecision::Always {
        state.workflow.grant_open_approval();
        effects.push(Effect::PersistApprovals(state.workflow.approvals().clone()));
    }
    state.workflow.set_dialog(None);
    effects.push(Effect::StartWorkflow {
        digest: Some(dialog.digest),
        session_id: dialog.session_id,
        workflow: dialog.workflow,
        input: dialog.input,
    });
    effects
}

/// Check consent for one definition, then either start it or open the dialog.
fn launch(
    state: &mut AppState,
    session_id: &str,
    workflow: &str,
    input: Option<String>,
    script: Option<String>,
    script_error: Option<String>,
) -> Vec<Effect> {
    if state.active_session() != Some(session_id) {
        return Vec::new();
    }
    let Some(definition) = state.workflow.definition(session_id, workflow).cloned() else {
        state.workflow.set_dialog(None);
        note(
            state,
            &format!("workflow: {workflow} is no longer available"),
        );
        return Vec::new();
    };
    let project = state.location.directory().unwrap_or_default().to_string();
    let digest = script.as_deref().map(script_digest).unwrap_or_default();
    if script.is_some()
        && state
            .workflow
            .approvals()
            .allows(&project, workflow, &digest)
    {
        return vec![Effect::StartWorkflow {
            session_id: session_id.to_string(),
            workflow: workflow.to_string(),
            input,
            digest: Some(digest),
        }];
    }
    if state.overlays.top() != Some(Overlay::Workflows) {
        state.overlays.push(Overlay::Workflows);
    }
    state
        .workflow
        .set_dialog(Some(WorkflowDialog::Approval(ApprovalDialog {
            session_id: session_id.to_string(),
            workflow: workflow.to_string(),
            project,
            input,
            phases: definition.phases.clone(),
            script,
            script_error,
            digest,
            scroll: 0,
        })));
    Vec::new()
}

fn note(state: &mut AppState, text: &str) {
    let Some(session_id) = state.active_session.clone() else {
        return;
    };
    let now = state.connection.now();
    state.transcript.append_notice(&session_id, now, text);
}

fn reply_permission(
    state: &mut AppState,
    request_id: &str,
    decision: plasma_protocol::PermissionReply,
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
fn learn_parent(state: &AppState, session_id: &str) -> Vec<Effect> {
    if state.active_session.as_deref() == Some(session_id)
        || state.sessions.get(session_id).is_some()
    {
        return Vec::new();
    }
    vec![Effect::FetchSession {
        session_id: session_id.to_string(),
    }]
}

fn reply_form(state: &mut AppState, form_id: &str) -> Vec<Effect> {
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

fn open_question(state: &mut AppState, form_id: &str) -> Vec<Effect> {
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

fn dismiss_question(state: &mut AppState, form_id: &str) -> Vec<Effect> {
    let Some(form) = state.requests.resolve_form(form_id) else {
        return Vec::new();
    };
    state.requests.reset_scroll();
    vec![Effect::CancelForm {
        session_id: form.session_id,
        form_id: form.id,
    }]
}

fn cancel_form(state: &mut AppState, form_id: &str) -> Vec<Effect> {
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

fn interrupt(state: &mut AppState) -> Vec<Effect> {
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

fn apply_model_selection(state: &mut AppState, selection: plasma_protocol::ModelSelection) {
    if state
        .model_selection
        .as_ref()
        .is_none_or(|old| old.revision <= selection.revision)
    {
        state.model_selection = Some(selection);
    }
}

fn apply_connection(
    state: &mut AppState,
    status: ConnectionStatus,
    attempt: u32,
    error: Option<String>,
) -> Vec<Effect> {
    if status == ConnectionStatus::Connected {
        return connected(state);
    }
    state.clear_suggestion();
    let gone = error.as_deref() == Some(SERVER_GONE);
    let changed = gone != (state.connection.error() == Some(SERVER_GONE));
    let lost = state.connection.disconnect(status, attempt, error);
    state.obsolete_input_lookup_through = state.input_lookup_token;
    state.workflow.clear_live();
    if !lost && !changed {
        return Vec::new();
    }
    let Some(session_id) = state.active_session.clone() else {
        return Vec::new();
    };
    let now = state.connection.now();
    if changed {
        state.transcript.remove_notices(CONNECTION_LOST);
        state.transcript.remove_notices(SERVER_GONE);
    }
    state.transcript.append_notice(
        &session_id,
        now,
        if gone { SERVER_GONE } else { CONNECTION_LOST },
    );
    Vec::new()
}

/// A live stream: refetch everything the missed events could have changed.
/// The first connection loads the same set, so startup and reconnect share one
/// path.
fn connected(state: &mut AppState) -> Vec<Effect> {
    if !state.connection.connect() {
        return Vec::new();
    }
    state.transcript.remove_notices(CONNECTION_LOST);
    state.transcript.remove_notices(SERVER_GONE);
    resync(state)
}

/// Events were lost (`stream.reset`, or a reconnect): refetch everything they
/// could have changed.
fn resync(state: &mut AppState) -> Vec<Effect> {
    state.obsolete_input_lookup_through = state.input_lookup_token;
    state.requests.invalidate_reads();
    state.retry_notice = None;
    state.input_notice = None;
    state.clear_suggestion();
    state.workflow.clear_live();
    state.retry_feedback = None;
    let mut effects = refetch_active(state);
    effects.push(Effect::FetchModelSelection);
    effects.extend(reconcile_inputs(state, true));
    effects.extend(refetch_held_queues(state));
    effects.push(Effect::FetchQuestions);
    effects
}

/// A background read failed: read what the active session shows again, without
/// the resets a lost event warrants.
fn reread(state: &mut AppState) -> Vec<Effect> {
    state.requests.invalidate_reads();
    let mut effects = refetch_active(state);
    effects.extend(refetch_held_queues(state));
    effects
}

/// A request in another session may have been answered while the stream was
/// down; its reply event is lost, so re-read every queue still held.
fn refetch_held_queues(state: &AppState) -> Vec<Effect> {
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
fn fetch_newest(state: &mut AppState, session_id: String, limit: usize) -> Effect {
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
fn apply_active(state: &mut AppState, sessions: &[String], generation: u64) {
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
fn live_status(state: &mut AppState, session_id: &str, status: SessionStatus) {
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
        if state.workflow.task_refresh_seen.insert(id.clone()) {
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

fn refetch_active(state: &mut AppState) -> Vec<Effect> {
    let Some(session_id) = state.active_session.clone() else {
        return Vec::new();
    };
    state.workflow.task_refresh_seen.clear();
    state.workflow.task_refresh_seen.insert(session_id.clone());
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
        Effect::FetchWorkflowDefinitions {
            session_id: session_id.clone(),
        },
    ];
    match state.workflow.current() {
        Some(run_id) => effects.push(Effect::FetchWorkflow {
            run_id: run_id.to_string(),
        }),
        None => effects.push(Effect::FetchWorkflows { session_id }),
    }
    effects.push(fetch_active(state));
    effects.extend(fetch_new_ancestors(state, &[]));
    effects
}

/// Refresh live queues from this listing and any cached task branch that
/// just entered scope. Task traversal has its own deduplication.
fn fetch_task_requests(
    state: &AppState,
    before_scope: &[String],
    refreshed_parent: Option<&str>,
) -> Vec<Effect> {
    let scope = state.request_scope();
    let generation = state.requests.generation();
    let mut seen = HashSet::new();
    let mut effects = Vec::new();
    for task in state.workflow.tasks() {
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

fn sync_attachment(state: &mut AppState, parent: &str, child: &str) {
    state.workflow.reconcile_attachment(parent, child);
    let hint = state
        .sessions
        .get(child)
        .and_then(|summary| summary.resumed_parent_id.as_deref());
    if hint == Some(parent) && state.workflow.attachment_hint(child, hint).is_none() {
        state.sessions.set_attachment(child, None);
    }
}

fn finish_queue_read(
    pending: &mut std::collections::BTreeMap<String, u64>,
    session_id: &str,
    generation: u64,
) {
    if pending.get(session_id) == Some(&generation) {
        pending.remove(session_id);
    }
}

fn submit_prompt(state: &mut AppState) -> Vec<Effect> {
    if state.composer.mode() == Mode::Prompt
        && let Some(effects) = slash::dispatch(state)
    {
        return effects;
    }
    if state.stem_run() {
        state.set_notice(Notice::info("read-only run".to_string()));
        return Vec::new();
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
    state.clear_suggestion();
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
fn session_created(state: &mut AppState, info: &SessionInfo, text: String) -> Vec<Effect> {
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
    let mut effects = select_session(state, &info.id);
    if let Some(draft) = carried {
        state.composer.editor_mut().restore(draft);
    }
    if let Some((name, args)) = crate::composer::slash_command(&text)
        .filter(|(name, _)| crate::composer::is_known_command(&state.catalog.commands.items, name))
    {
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

fn admit_prompt(state: &mut AppState, client_id: &str, item: &InboxUser) -> Vec<Effect> {
    if let Some(entry) = state.composer.pending_mut(client_id)
        && entry.session_id == item.session_id
        && entry.prompt_id == item.id
    {
        entry.submission = crate::prompt::PromptSubmission::Accepted;
    }
    reconcile_inputs(state, false)
}

fn retire_input_notice(state: &mut AppState, session: &str, id: &str) {
    if state
        .input_notice
        .as_ref()
        .is_some_and(|(owner, input, _)| owner == session && input == id)
    {
        state.input_notice = None;
    }
}

fn resolve_saved_input_check(state: &mut AppState, session: &str, id: &str) {
    if state
        .saved_input_checks
        .get(id)
        .is_some_and(|owner| owner == session)
    {
        state.saved_input_checks.remove(id);
    }
    if let Some(checking) = &mut state.saved_input_notice
        && checking.session_id == session
    {
        checking.input_ids.retain(|owned| owned != id);
        if checking.input_ids.is_empty() {
            state.saved_input_notice = None;
        }
    }
}

// Invalidated work still occupies a slot until the ordered worker replies.
fn release_obsolete_input_lookup(
    state: &mut AppState,
    session: &str,
    id: &str,
    token: u64,
) -> bool {
    if token > state.obsolete_input_lookup_through
        || !state.reserves_input_lookup(session, id, token)
    {
        return false;
    }
    state.input_fetches.remove(id);
    state.input_checks.remove(id);
    true
}

fn complete_input_lookup(
    state: &mut AppState,
    session: &str,
    id: &str,
    token: u64,
) -> Option<bool> {
    if !state.owns_input_lookup(session, id, token) {
        return None;
    }
    let foreground = state.input_fetches[id].2 && state.active_session() == Some(session);
    state.input_fetches.remove(id);
    if state
        .input_receipts
        .get(id)
        .is_some_and(|receipt| receipt.session_id == session)
    {
        return None;
    }
    state
        .input_checks
        .insert(id.to_string(), state.connection.now());
    Some(foreground)
}

fn reconcile_inputs(state: &mut AppState, force: bool) -> Vec<Effect> {
    if !state.connection.is_connected() {
        return Vec::new();
    }
    let mut pending = state.saved_input_checks.clone();
    pending.extend(
        state
            .composer
            .pending()
            .map(|entry| (entry.prompt_id.clone(), entry.session_id.clone())),
    );
    pending.extend(
        state
            .queued
            .iter()
            .filter(|(_, item)| !item.synthetic)
            .map(|(id, item)| (id.clone(), item.session_id.clone())),
    );
    pending.extend(state.transcript.user_ids().into_iter().filter(|(id, _)| {
        !state.input_receipts.contains_key(id) && !state.input_missing.contains(id)
    }));
    state.input_checks.retain(|id, _| pending.contains_key(id));
    let now = state.connection.now();
    let mut pending: Vec<_> = pending
        .into_iter()
        .filter(|(id, _)| {
            !state.input_fetches.contains_key(id)
                && (force
                    || state
                        .input_checks
                        .get(id)
                        .is_none_or(|last| now - last >= 2_000.0))
        })
        .collect();
    pending.sort_by(|(left, _), (right, _)| {
        state
            .input_checks
            .get(left)
            .copied()
            .unwrap_or_default()
            .total_cmp(&state.input_checks.get(right).copied().unwrap_or_default())
    });
    pending
        .into_iter()
        .take(16_usize.saturating_sub(state.input_fetches.len()))
        .map(|(input_id, session_id)| {
            let foreground = state.active_session() == Some(session_id.as_str());
            state.input_lookup_token += 1;
            let token = state.input_lookup_token;
            state
                .input_fetches
                .insert(input_id.clone(), (session_id.clone(), token, foreground));
            state.input_checks.insert(input_id.clone(), now);
            Effect::FetchInput {
                token,
                session_id,
                input_id,
            }
        })
        .collect()
}

fn receipt_terminal(receipt: &plasma_protocol::InputReceipt) -> bool {
    use plasma_protocol::InputState;
    matches!(receipt.state, InputState::Cancelled | InputState::Rejected)
        || receipt.state == InputState::Consumed && receipt.first_step_id.is_some()
}

fn apply_receipt(state: &mut AppState, receipt: plasma_protocol::InputReceipt) -> Vec<Effect> {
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
    resolve_saved_input_check(state, &receipt.session_id, &id);
    retire_input_notice(state, &receipt.session_id, &id);
    state.input_receipts.insert(id.clone(), receipt.clone());
    if !receipt_terminal(&receipt) {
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
    // Consumption may race the admission response or even the enqueued event.
    finish_receipt(state, receipt)
}

fn finish_receipt(state: &mut AppState, receipt: plasma_protocol::InputReceipt) -> Vec<Effect> {
    use plasma_protocol::InputState;
    if !receipt_terminal(&receipt) {
        return Vec::new();
    }
    let id = &receipt.request_id;
    state.input_checks.remove(id);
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

fn history_messages(
    state: &mut AppState,
    session_id: &str,
    messages: &[plasma_protocol::SessionMessage],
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
                matches!(
                    receipt.state,
                    plasma_protocol::InputState::Cancelled | plasma_protocol::InputState::Rejected
                )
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

fn reject_prompt(state: &mut AppState, client_id: &str, reason: &str) -> Vec<Effect> {
    let Some(entry) = state.composer.reject(client_id) else {
        return Vec::new();
    };
    state.queued.remove(&entry.prompt_id);
    state.input_checks.remove(&entry.prompt_id);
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
            "no provider is connected: /connect chatgpt, or /connect <cell> <key>, then retry"
                .to_string(),
        ));
        return Vec::new();
    }
    state.model_retry = Some(rejection);
    state.set_notice(Notice::info("no model: /model".to_string()));
    push_overlay(state, Overlay::Models)
}

fn retry_prompt(state: &mut AppState, rejection_id: &str) -> Vec<Effect> {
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
        state.workflow.record_step(session_id, durable.seq, tokens);
    }
}

fn reduce_event(state: &mut AppState, event: &Event) -> Vec<Effect> {
    match event.event_type.as_str() {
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
        "server.connected" => {
            state.resources.clear();
            connected(state)
        }
        "server.resources" => {
            if let Some(data) = decode::<ResourcesLow>(state, event) {
                state.resources = data.low.into_iter().map(|l| l.text).collect();
            }
            Vec::new()
        }
        "stream.reset" => {
            state.obsolete_input_lookup_through = state.input_lookup_token;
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
                reconcile_inputs(state, false)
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
                    return reconcile_inputs(state, false);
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
                    state.workflow.apply_task(&data.task);
                    sync_attachment(state, &data.task.parent_id, id);
                    return fetch_task_requests(state, &before_scope, None);
                }
                state.workflow.apply_task(&data.task);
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
        "workflow.run.updated" => match decode::<RunUpdated>(state, event) {
            Some(data) => {
                let active_session = state.active_session.clone();
                state
                    .workflow
                    .apply_run(&data.run, active_session.as_deref());
                Vec::new()
            }
            None => Vec::new(),
        },
        "workflow.step.updated" => match decode::<StepUpdated>(state, event) {
            Some(data) => {
                state.workflow.apply_step(&data.step);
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

/// Show a user or synthetic message admitted by another client (the GUI, a
/// workflow, a resume) when it is delivered, so it sits before the reply it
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
        return reconcile_inputs(state, false);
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
struct SuggestedPrompt {
    #[serde(rename = "sessionID")]
    session_id: String,
    #[serde(rename = "turnID")]
    turn_id: String,
    text: String,
}

#[derive(Deserialize)]
struct ResourcesLow {
    low: Vec<ResourceLow>,
}

#[derive(Deserialize)]
struct ResourceLow {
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
#[serde(rename_all = "camelCase")]
struct RunUpdated {
    run: WorkflowRun,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepUpdated {
    step: WorkflowStep,
}
