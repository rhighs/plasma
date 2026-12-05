mod composer;
mod events;
mod overlay;
mod session;

use crate::app::{AppState, ConnectionStatus};
use crate::msg::{Effect, Msg};
use crate::slash::{tell, warn};

pub(crate) use overlay::push_overlay;
pub(crate) use session::{clear_active_session_state, fetch_active, select_session, switch_model};

pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    if state
        .home_return_rev
        .is_some_and(|rev| rev != state.composer.revision())
    {
        state.home_return = None;
        state.home_return_rev = None;
    }
    let had_form = state.requests.form_in(&state.request_scope()).is_some();
    let mut effects = reduce(state, msg);
    effects.retain(|effect| {
        let Effect::FetchForms {
            session_id,
            generation,
        } = effect
        else {
            return true;
        };
        let pending = &mut state.requests.pending_forms;
        if pending.get(session_id) == Some(generation) {
            return false;
        }
        pending.insert(session_id.clone(), *generation);
        true
    });
    hold_while_scrolled(state);
    if !had_form
        && state.overlays.is_empty()
        && state.stop_ask.is_some()
        && state.requests.form_in(&state.request_scope()).is_some()
    {
        state.stop_ask = None;
    }
    effects
}

pub(super) fn follow_transcript(state: &mut AppState) {
    state.older_fetches.clear();
    state.history_prepended = false;
    for session_id in std::mem::take(&mut state.history_holds) {
        state.transcript.release(&session_id);
    }
    state.scroll.follow();
}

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
        Msg::FormsLoaded {
            session_id,
            forms,
            generation,
        } => session::forms_loaded(state, session_id, forms, generation),
        Msg::FormSettled { form_id, cancelled } => {
            session::settle_form(state, &form_id, cancelled, state.connection.now());
            Vec::new()
        }
        Msg::FormFailed {
            session_id,
            form_id,
            message,
        } => {
            state.requests.fail_form(&form_id, message.clone());
            session::action_failed(state, Some(session_id), &message)
        }
        Msg::QuestionsLoaded {
            generation,
            questions,
        } => {
            if generation != state.requests.generation() {
                return vec![Effect::FetchQuestions {
                    generation: state.requests.generation(),
                }];
            }
            state.requests.replace_questions(questions);
            Vec::new()
        }
        Msg::QueueReadFailed {
            session_id,
            generation,
        } => session::queue_read_failed(state, &session_id, generation),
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
            overlay::preserve_settings_selection(state, |state| {
                let live_status = state
                    .resources_live_seen
                    .then(|| state.resource_status.clone())
                    .flatten();
                let live_resources = state
                    .resources_live_seen
                    .then(|| state.location.config.resources.clone())
                    .flatten();
                state.location.config.apply(&entries);
                if let Some(status) = live_status {
                    if let Some(res) = state.location.config.resources.as_mut() {
                        res.enabled = status.enabled;
                        res.status = Some(status.clone());
                    }
                    state.resource_status = Some(status);
                } else if let Some(prev) = live_resources {
                    if let Some(res) = state.location.config.resources.as_mut() {
                        res.enabled = prev.enabled;
                        res.memory = prev.memory;
                        res.cpu = prev.cpu;
                    }
                } else if let Some(status) = state
                    .location
                    .config
                    .resources
                    .as_ref()
                    .and_then(|r| r.status.clone())
                {
                    state.resource_status = Some(status);
                }
                if state
                    .overlays
                    .surface(crate::overlay::Overlay::Settings)
                    .is_some()
                {
                    overlay::capture_settings_custom_missing(state);
                }
            });
            Vec::new()
        }
        Msg::SessionsLoaded(sessions) => session::sessions_loaded(state, &sessions),
        Msg::ReplyForm { form_id } => session::reply_form(state, &form_id),
        Msg::CancelForm { form_id } => session::cancel_form(state, &form_id),
        Msg::OpenQuestion { form_id } => session::open_question(state, &form_id),
        Msg::DismissQuestion { form_id } => session::dismiss_question(state, &form_id),
        Msg::Interrupt => session::interrupt(state),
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
        Msg::DiffLoaded { session_id, text } => {
            state
                .transcript
                .append_notice(&session_id, state.connection.now(), &text);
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

pub(super) fn connected(state: &mut AppState) -> Vec<Effect> {
    if !state.connection.connect() {
        return Vec::new();
    }
    resync(state)
}

fn resync(state: &mut AppState) -> Vec<Effect> {
    state.requests.invalidate_reads();
    state.resources_live_seen = false;
    state.retry_notice = None;
    state.retry_feedback = None;
    state.retry_statuses.clear();
    state.retry_notices.clear();
    let mut effects = session::refetch_active(state);
    effects.push(Effect::FetchModelSelection);
    effects.extend(session::refetch_held_queues(state));
    effects.push(Effect::FetchQuestions {
        generation: state.requests.generation(),
    });
    effects.push(Effect::FetchConfig);
    effects
}
