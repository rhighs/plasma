//! The pure reducer.
//!
//! Every rule that changes state lives here. The only I/O this module knows
//! about is the list of [`Effect`] values it returns; it never reads a clock,
//! touches a file or emits a random value, so replaying a fixture twice yields
//! the same state.

mod composer;
mod events;
mod overlay;
mod session;

use crate::app::{AppState, ConnectionStatus};
use crate::msg::{Effect, Msg};
use crate::slash::{tell, warn};

pub(crate) use overlay::push_overlay;
pub(crate) use session::{fetch_active, select_session, switch_model};

/// Apply one message and return the work the I/O edge must perform.
pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    if state
        .home_return_rev
        .is_some_and(|rev| rev != state.composer.revision())
    {
        state.home_return = None;
        state.home_return_rev = None;
    }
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
pub(super) fn follow_transcript(state: &mut AppState) {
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
            let mut effects = events::reduce_event(state, &event);
            if state.connection.take_resync() {
                effects.extend(resync(state));
            }
            effects
        }
        Msg::Connection { status } => apply_connection(state, status),
        Msg::Tick { now } => tick(state, now),
        Msg::Shutdown => {
            state.connection.shutdown();
            Vec::new()
        }

        Msg::SubmitPrompt => {
            follow_transcript(state);
            composer::submit_prompt(state)
        }
        Msg::PromptAdmitted { client_id, item } => composer::admit_prompt(state, &client_id, &item),
        Msg::PromptRejected { client_id, reason } => {
            composer::reject_prompt(state, &client_id, &reason)
        }
        Msg::SessionCreated { info, text } => composer::session_created(state, &info, text),
        Msg::SessionCreateFailed { text, message } => {
            composer::session_create_failed(state, text, &message)
        }
        Msg::PromptChecking { client_id } => composer::prompt_checking(state, &client_id),
        Msg::InputReceiptLoaded(receipt) => composer::apply_receipt(state, receipt),
        Msg::RetryPrompt { rejection_id } => composer::retry_prompt(state, &rejection_id),

        Msg::FilesFound {
            query,
            directory,
            entries,
        } => session::files_found(state, query, directory, entries),
        Msg::SessionLoaded(info) => session::session_loaded(state, *info),
        Msg::MessagesLoaded {
            session_id,
            messages,
            cursor,
            generation,
        } => session::messages_loaded(state, &session_id, &messages, cursor, generation),
        Msg::ActiveLoaded {
            sessions,
            generation,
        } => {
            session::apply_active(state, &sessions, generation);
            Vec::new()
        }
        Msg::OlderMessagesLoaded {
            session_id,
            messages,
            cursor,
        } => session::older_messages_loaded(state, &session_id, &messages, cursor),
        Msg::OlderMessagesFailed {
            session_id,
            message,
        } => session::older_messages_failed(state, &session_id, &message),
        Msg::LoadOlder => session::load_older(state),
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
        } => session::permissions_loaded(state, session_id, requests, generation),
        Msg::FormsLoaded {
            session_id,
            forms,
            generation,
        } => session::forms_loaded(state, session_id, forms, generation),
        Msg::QuestionsLoaded(questions) => {
            state.requests.replace_questions(questions);
            Vec::new()
        }
        Msg::QueueReadFailed {
            session_id,
            generation,
            forms,
        } => session::queue_read_failed(state, &session_id, generation, forms),
        Msg::TasksLoaded { session_id, tasks } => session::tasks_loaded(state, session_id, tasks),
        Msg::AskStop { tasks, label } => session::ask_stop(state, tasks, label),
        Msg::AnswerStop { yes } => session::answer_stop(state, yes),
        Msg::LocationLoaded(info) => {
            if state.location.directory() != Some(info.directory.as_str()) {
                state.catalog.commands = Default::default();
                state.catalog.skills = Default::default();
            }
            state.location.info = Some(*info);
            vec![Effect::FetchVcs]
        }
        Msg::VcsLoaded { branch } => {
            state.location.branch = branch;
            Vec::new()
        }
        Msg::ConfigLoaded(entries) => {
            state.location.config.apply(&entries);
            Vec::new()
        }
        Msg::SessionsLoaded(sessions) => session::sessions_loaded(state, &sessions),
        Msg::ReplyPermission {
            request_id,
            decision,
        } => session::reply_permission(state, &request_id, decision),
        Msg::ReplyForm { form_id } => session::reply_form(state, &form_id),
        Msg::CancelForm { form_id } => session::cancel_form(state, &form_id),
        Msg::OpenQuestion { form_id } => session::open_question(state, &form_id),
        Msg::DismissQuestion { form_id } => session::dismiss_question(state, &form_id),
        Msg::Interrupt => session::interrupt(state),
        Msg::ModelSelected {
            provider_id,
            model_id,
            variant,
        } => session::switch_model(state, &provider_id, &model_id, variant),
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
            state.home_return_rev = None;
            if let Some(session_id) = state.home_return.take() {
                return session::select_session(state, &session_id);
            }
            Vec::new()
        }
        Msg::ActionCompleted => Vec::new(),
        Msg::ModelSelectionLoaded(selection) => {
            session::apply_model_selection(state, selection);
            Vec::new()
        }
        Msg::ModelSelectionSaved { session_id, result } => {
            session::model_selection_saved(state, session_id, result)
        }
        Msg::ActionFailed {
            session_id,
            message,
        } => session::action_failed(state, session_id, &message),
        Msg::SelectSession { session_id } => session::select_session(state, &session_id),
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
        Msg::ScrollRequests { delta, total_rows } => {
            state.requests.scroll_by(delta, total_rows);
            Vec::new()
        }
        Msg::ScrollTranscript { delta } => {
            state.scroll.scroll(delta);
            if delta > 0 && state.scroll.following() {
                follow_transcript(state);
            }
            Vec::new()
        }
        Msg::FollowTranscript => {
            follow_transcript(state);
            Vec::new()
        }
        Msg::SessionPatched { session_id } => vec![Effect::FetchSession { session_id }],
        Msg::RetryFinished { session_id, result } => {
            session::retry_finished(state, session_id, result)
        }
        Msg::SystemStatsLoaded {
            directory,
            stats,
            sampled_at,
        } => {
            if !directory.is_empty() && sampled_at.is_finite() {
                let stale = state
                    .system_stats
                    .as_ref()
                    .is_some_and(|(prev_dir, _, prev_at)| {
                        prev_dir == &directory && sampled_at < *prev_at
                    });
                if !stale {
                    let clean = crate::footer::SystemStats {
                        cpu_percent: stats.cpu_percent.filter(|p| *p <= 100),
                        memory_percent: stats.memory_percent.filter(|p| *p <= 100),
                        disk_available: stats.disk_available,
                        disk_total: stats.disk_total.filter(|t| *t > 0),
                    };
                    state.system_stats = Some((directory, clean, sampled_at));
                }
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

        msg => overlay::reduce_overlay(state, msg),
    }
}

fn tick(state: &mut AppState, now: f64) -> Vec<Effect> {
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
    if state.connection.take_resync() {
        resync(state)
    } else {
        Vec::new()
    }
}

fn apply_connection(state: &mut AppState, status: ConnectionStatus) -> Vec<Effect> {
    if status == ConnectionStatus::Connected {
        return connected(state);
    }
    state.connection.disconnect(status);
    Vec::new()
}

/// A live stream: refetch everything the missed events could have changed.
pub(super) fn connected(state: &mut AppState) -> Vec<Effect> {
    if !state.connection.connect() {
        return Vec::new();
    }
    resync(state)
}

/// Events were lost (`stream.reset`, or initial connection): refetch everything
/// they could have changed.
fn resync(state: &mut AppState) -> Vec<Effect> {
    state.requests.invalidate_reads();
    state.retry_notice = None;
    state.retry_feedback = None;
    let mut effects = session::refetch_active(state);
    effects.push(Effect::FetchModelSelection);
    effects.extend(session::refetch_held_queues(state));
    effects.push(Effect::FetchQuestions);
    effects
}
