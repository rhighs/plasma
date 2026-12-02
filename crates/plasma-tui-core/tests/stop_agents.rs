mod common;

use common::ready;
use plasma_tui_core::{Effect, Msg, update};

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn ask(state: &mut plasma_tui_core::AppState, tasks: &[&str], label: &str) -> Vec<Effect> {
    update(
        state,
        Msg::AskStop {
            tasks: ids(tasks),
            label: label.to_owned(),
        },
    )
}

#[test]
fn a_stop_question_waits_and_only_a_yes_cancels_the_tasks() {
    let mut state = ready();
    assert!(ask(&mut state, &["tsk_1", "tsk_2"], "2 subagents").is_empty());
    let notice = state.displayed_notice().map(|notice| notice.text.clone());
    assert_eq!(notice.as_deref(), Some("stop 2 subagents? y/n"));
    assert_eq!(
        state.stop_ask.as_ref().map(|ask| ask.tasks.clone()),
        Some(ids(&["tsk_1", "tsk_2"]))
    );

    let effects = update(&mut state, Msg::AnswerStop { yes: true });
    assert_eq!(
        effects,
        vec![Effect::CancelTasks {
            task_ids: ids(&["tsk_1", "tsk_2"])
        }]
    );
    assert!(state.stop_ask.is_none());
    assert_eq!(
        state.displayed_notice().map(|notice| notice.text.as_str()),
        Some("stopping 2 subagents")
    );
}

#[test]
fn any_other_answer_keeps_the_agents_and_cancels_nothing() {
    let mut state = ready();
    ask(&mut state, &["tsk_1"], "scout");
    assert!(update(&mut state, Msg::AnswerStop { yes: false }).is_empty());
    assert!(state.stop_ask.is_none());
    assert_eq!(
        state.displayed_notice().map(|notice| notice.text.as_str()),
        Some("kept")
    );
    assert!(update(&mut state, Msg::AnswerStop { yes: true }).is_empty());
}

#[test]
fn nothing_to_stop_asks_no_question() {
    let mut state = ready();
    assert!(ask(&mut state, &[], "0 subagents").is_empty());
    assert!(state.stop_ask.is_none());
    assert_eq!(
        state.displayed_notice().map(|notice| notice.text.as_str()),
        Some("no running subagent to stop")
    );
}

#[test]
fn a_form_request_drops_a_pending_stop_question() -> Result<(), Box<dyn std::error::Error>> {
    let mut state = ready();
    ask(&mut state, &["tsk_1"], "scout");
    common::send_json(
        &mut state,
        "evt_form",
        "form.created",
        2.0,
        serde_json::json!({
            "form": {
                "id": "frm_1", "sessionID": "ses_1", "title": "Question",
                "fields": [{ "type": "string", "key": "q0", "title": "Proceed?" }]
            }
        }),
    )?;
    assert!(state.stop_ask.is_none());
    Ok(())
}

#[test]
fn switching_session_drops_a_pending_stop_question() {
    let mut state = ready();
    ask(&mut state, &["tsk_1"], "scout");
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_owned(),
        },
    );
    assert!(state.stop_ask.is_none());
}

#[test]
fn stop_confirmation_survives_an_already_pending_form() -> Result<(), Box<dyn std::error::Error>> {
    let mut state = ready();
    common::send_json(
        &mut state,
        "evt_form",
        "form.created",
        2.0,
        serde_json::json!({
            "form": {
                "id": "frm_1", "sessionID": "ses_1", "title": "Question",
                "fields": [{ "type": "string", "key": "q0", "title": "Proceed?" }]
            }
        }),
    )?;
    assert!(state.requests.form_in(&state.request_scope()).is_some());

    // Asking to stop a task (e.g. from `/tasks` or `ShellView`) while a form is
    // already waiting must keep `stop_ask` intact so `y` cancels the task.
    ask(&mut state, &["tsk_1"], "scout");
    assert!(
        state.stop_ask.is_some(),
        "pre-existing pending form must not wipe a new stop confirmation"
    );
    let effects = update(&mut state, Msg::AnswerStop { yes: true });
    assert_eq!(
        effects,
        vec![Effect::CancelTasks {
            task_ids: ids(&["tsk_1"])
        }]
    );
    Ok(())
}

#[test]
fn clearing_todos_on_root_never_resurrects_stale_child_checklist()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = ready();
    let mut child = common::session_info("ses_child", Some("ses_1"), "worker", 10.0, 0.0)?;
    child.todos = vec![plasma_protocol::TodoItem {
        id: "t1".into(),
        title: "step one".into(),
        status: plasma_protocol::TodoStatus::InProgress,
        owner: None,
    }];
    update(&mut state, Msg::SessionLoaded(Box::new(child)));
    assert!(
        !state.todos.contains_key("ses_child"),
        "child SessionInfo todos must be stored under the root session"
    );
    assert_eq!(state.active_todos().len(), 1);

    // Clearing todos on root clears the checklist for both root and child views.
    common::send_json(
        &mut state,
        "evt_todo_clear",
        "session.todo",
        20.0,
        serde_json::json!({ "sessionID": "ses_1", "todos": [] }),
    )?;
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_child".into(),
        },
    );
    assert!(
        state.active_todos().is_empty(),
        "cleared root checklist must stay empty when viewing a child session"
    );
    Ok(())
}
