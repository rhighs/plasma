//! Question forms record a choice, and a subagent's requests are answered from
//! the parent view.

mod common;

use common::{Test, form, permission, ready, send_json, session_info};
use plasma_protocol::{FormAnswer, FormValue, TaskInfo};
use plasma_tui_core::{AppState, Effect, Msg, update};
use serde_json::json;

fn queued(state: &mut AppState, field: serde_json::Value) -> Test {
    let pending = form("frm_q", "ses_1", "Questions", field)?;
    update(
        state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![pending],
        },
    );
    Ok(())
}

fn submit(state: &mut AppState) -> Option<FormAnswer> {
    match update(
        state,
        Msg::ReplyForm {
            form_id: "frm_q".to_string(),
        },
    )
    .as_slice()
    {
        [Effect::ReplyForm { answer, .. }] => Some(answer.clone()),
        _ => None,
    }
}

fn picks(state: &AppState) -> Vec<String> {
    state
        .requests
        .form_input("frm_q")
        .map(|input| input.picks("q0").to_vec())
        .unwrap_or_default()
}

fn queued_fields(state: &mut AppState, fields: serde_json::Value) -> Test {
    let pending = serde_json::from_value(json!({
        "id": "frm_q",
        "sessionID": "ses_1",
        "title": "Questions",
        "fields": fields
    }))?;
    update(
        state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![pending],
        },
    );
    Ok(())
}

fn value(state: &AppState) -> Option<String> {
    state
        .requests
        .form_input("frm_q")
        .and_then(|input| input.value("q0"))
        .map(str::to_string)
}

/// The field the question tool sends for a choice (`Question.toField`).
fn choice() -> serde_json::Value {
    json!({
        "type": "string",
        "key": "q0",
        "title": "Plan",
        "description": "Which plan?",
        "custom": true,
        "options": [
            { "value": "Small", "label": "Small", "description": "one file" },
            { "value": "Large", "label": "Large", "description": "everything" }
        ]
    })
}

#[test]
fn space_picks_then_cycles_a_choice_and_the_answer_carries_it() -> Test {
    let mut state = ready();
    queued(&mut state, choice())?;
    assert_eq!(value(&state).as_deref(), Some(""));

    state.requests.toggle_form("frm_q");
    assert_eq!(value(&state).as_deref(), Some("Small"));
    state.requests.toggle_form("frm_q");
    assert_eq!(value(&state).as_deref(), Some("Large"));
    state.requests.toggle_form("frm_q");
    assert_eq!(
        value(&state).as_deref(),
        Some("Small"),
        "space wraps around"
    );

    let answer = submit(&mut state).ok_or("a picked choice submits")?;
    assert_eq!(
        answer,
        FormAnswer::from([("q0".to_string(), FormValue::String("Small".to_string()))])
    );
    Ok(())
}

#[test]
fn arrows_select_a_confirm_option_and_typing_cannot_replace_it() -> Test {
    let mut state = ready();
    queued(
        &mut state,
        json!({
            "type": "string",
            "key": "q0",
            "title": "Ship",
            "custom": false,
            "options": [
                { "value": "Yes", "label": "Yes" },
                { "value": "No", "label": "No" }
            ]
        }),
    )?;
    assert_eq!(value(&state).as_deref(), Some("Yes"));
    state.requests.insert_form("frm_q", 'x');
    assert_eq!(value(&state).as_deref(), Some("Yes"), "no typed answer");
    state.requests.move_form_option("frm_q", 1);
    assert_eq!(value(&state).as_deref(), Some("No"));
    assert_eq!(
        state
            .requests
            .form_input("frm_q")
            .map(|input| input.option()),
        Some(1)
    );
    let answer = submit(&mut state).ok_or("the confirm submits")?;
    assert_eq!(answer.get("q0"), Some(&FormValue::String("No".to_string())));
    Ok(())
}

#[test]
fn typing_over_a_picked_choice_starts_a_custom_answer_with_spaces() -> Test {
    let mut state = ready();
    queued(&mut state, choice())?;
    state.requests.toggle_form("frm_q");
    assert_eq!(value(&state).as_deref(), Some("Small"));
    state.requests.insert_form("frm_q", 'a');
    state.requests.toggle_form("frm_q");
    state.requests.insert_form("frm_q", 'b');
    assert_eq!(
        value(&state).as_deref(),
        Some("a b"),
        "space types into a custom answer"
    );
    Ok(())
}

#[test]
fn the_arrow_reaches_a_typed_answer_row_after_the_choices() -> Test {
    let mut state = ready();
    queued(&mut state, choice())?;
    state.requests.move_form_option("frm_q", -1);
    assert_eq!(
        state
            .requests
            .form_input("frm_q")
            .map(|input| input.option()),
        Some(2),
        "up from the first choice wraps to the typed row"
    );
    assert!(
        submit(&mut state).is_none(),
        "an empty typed row submits nothing"
    );
    for value in "go big".chars() {
        match value {
            ' ' => state.requests.toggle_form("frm_q"),
            value => state.requests.insert_form("frm_q", value),
        }
    }
    assert_eq!(value(&state).as_deref(), Some("go big"));
    let answer = submit(&mut state).ok_or("the typed answer submits")?;
    assert_eq!(
        answer.get("q0"),
        Some(&FormValue::String("go big".to_string()))
    );
    Ok(())
}

#[test]
fn space_types_into_free_text() -> Test {
    let mut state = ready();
    queued(
        &mut state,
        json!({ "type": "string", "key": "q0", "title": "Why", "custom": true, "options": [] }),
    )?;
    for value in "two".chars() {
        state.requests.insert_form("frm_q", value);
    }
    state.requests.toggle_form("frm_q");
    for value in "words".chars() {
        state.requests.insert_form("frm_q", value);
    }
    let answer = submit(&mut state).ok_or("free text submits")?;
    assert_eq!(
        answer.get("q0"),
        Some(&FormValue::String("two words".to_string()))
    );
    Ok(())
}

#[test]
fn space_adds_and_removes_the_highlighted_multiselect_option() -> Test {
    let mut state = ready();
    queued(
        &mut state,
        json!({
            "type": "multiselect",
            "key": "q0",
            "title": "Areas",
            "options": [
                { "value": "core", "label": "core" },
                { "value": "tui", "label": "tui" },
                { "value": "cli", "label": "cli" }
            ]
        }),
    )?;
    state.requests.move_form_option("frm_q", 2);
    state.requests.toggle_form("frm_q");
    state.requests.move_form_option("frm_q", -2);
    state.requests.toggle_form("frm_q");
    assert_eq!(picks(&state), ["core", "cli"], "declared order");
    state.requests.move_form_option("frm_q", 1);
    state.requests.toggle_form("frm_q");
    state.requests.toggle_form("frm_q");
    assert_eq!(picks(&state), ["core", "cli"], "a second space removes");
    let answer = submit(&mut state).ok_or("a multiselect submits")?;
    assert_eq!(
        answer.get("q0"),
        Some(&FormValue::Strings(vec![
            "core".to_string(),
            "cli".to_string()
        ]))
    );
    Ok(())
}

#[test]
fn a_subagent_form_is_answered_from_the_parent_view() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session_info(
            "ses_child",
            Some("ses_1"),
            "child",
            1.0,
            0.0,
        )?)),
    );
    send_json(
        &mut state,
        "evt_form",
        "form.created",
        2.0,
        json!({
            "form": {
                "id": "frm_child",
                "sessionID": "ses_child",
                "title": "Child asks",
                "fields": [{ "type": "string", "key": "q0", "title": "Name" }]
            }
        }),
    )?;
    let scope = state.request_scope();
    assert_eq!(scope, vec!["ses_1".to_string(), "ses_child".to_string()]);
    assert_eq!(
        state.requests.form_in(&scope).map(|form| form.id.as_str()),
        Some("frm_child")
    );
    state.requests.insert_form("frm_child", 'x');
    let effects = update(
        &mut state,
        Msg::ReplyForm {
            form_id: "frm_child".to_string(),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::ReplyForm {
            session_id: "ses_child".to_string(),
            form_id: "frm_child".to_string(),
            answer: FormAnswer::from([("q0".to_string(), FormValue::String("x".to_string()))]),
        }],
        "the reply goes to the session that asked"
    );
    Ok(())
}

#[test]
fn a_request_from_an_unknown_session_reads_it_to_learn_its_parent() -> Test {
    let mut state = ready();
    let effects = send_json(
        &mut state,
        "evt_perm",
        "permission.asked",
        2.0,
        json!({
            "id": "per_grandchild",
            "sessionID": "ses_grandchild",
            "action": "write",
            "resources": ["a.txt"]
        }),
    )?;
    assert!(effects.contains(&Effect::FetchSession {
        session_id: "ses_grandchild".to_string()
    }));
    assert!(
        state
            .requests
            .permission_in(&state.request_scope())
            .is_none()
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session_info(
            "ses_child",
            Some("ses_1"),
            "child",
            1.0,
            0.0,
        )?)),
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session_info(
            "ses_grandchild",
            Some("ses_child"),
            "grandchild",
            1.0,
            0.0,
        )?)),
    );
    assert_eq!(
        state
            .requests
            .permission_in(&state.request_scope())
            .map(|request| request.id.as_str()),
        Some("per_grandchild"),
        "a grandchild's request reaches the root view"
    );
    let own = permission("per_own", "ses_1", "read", &[])?;
    state.requests.queue_permission(own);
    assert_eq!(
        state
            .requests
            .permission_in(&["ses_unrelated".to_string()])
            .map(|request| request.id.as_str()),
        None
    );
    Ok(())
}

#[test]
fn a_running_child_task_reads_its_pending_requests() -> Test {
    let mut state = ready();
    let task: TaskInfo = serde_json::from_value(json!({
        "id": "tsk_1",
        "title": "Research",
        "parentID": "ses_1",
        "sessionID": "ses_child",
        "status": "running",
        "dependencies": [],
        "background": true,
        "time": { "created": 1.0, "updated": 1.0 }
    }))?;
    let effects = update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![task],
        },
    );
    assert_eq!(
        effects,
        vec![
            Effect::FetchPermissions {
                session_id: "ses_child".to_string()
            },
            Effect::FetchForms {
                session_id: "ses_child".to_string()
            },
            Effect::FetchTasks {
                session_id: "ses_child".to_string()
            },
        ]
    );
    assert_eq!(
        state.request_scope(),
        vec!["ses_1".to_string(), "ses_child".to_string()]
    );
    Ok(())
}

#[test]
fn a_finished_child_with_tasks_of_its_own_rereads_them() -> Test {
    let mut state = ready();
    let task = |id: &str,
                parent: &str,
                child: &str,
                status: &str|
     -> Result<TaskInfo, serde_json::Error> {
        serde_json::from_value(json!({
            "id": id,
            "title": id,
            "parentID": parent,
            "sessionID": child,
            "status": status,
            "dependencies": [],
            "background": true,
            "time": { "created": 1.0, "updated": 1.0 }
        }))
    };
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_b".to_string(),
            tasks: vec![task("tsk_c", "ses_b", "ses_c", "running")?],
        },
    );
    let effects = update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![task("tsk_b", "ses_1", "ses_b", "completed")?],
        },
    );
    assert!(
        effects.contains(&Effect::FetchTasks {
            session_id: "ses_b".to_string()
        }),
        "{effects:?}"
    );
    Ok(())
}

#[test]
fn a_number_picks_that_choice_and_a_single_question_submits_with_it() -> Test {
    let mut state = ready();
    queued(&mut state, choice())?;
    assert_eq!(state.requests.form_choices("frm_q"), 2);
    assert!(state.requests.form_single_choice("frm_q"));
    assert!(
        !state.requests.choose_form("frm_q", 3),
        "out of range is not a choice"
    );
    assert!(!state.requests.choose_form("frm_q", 0));
    assert!(state.requests.choose_form("frm_q", 2));
    assert_eq!(value(&state).as_deref(), Some("Large"));
    let answer = submit(&mut state).ok_or("the picked choice submits")?;
    assert_eq!(
        answer,
        FormAnswer::from([("q0".to_string(), FormValue::String("Large".to_string()))])
    );
    Ok(())
}

#[test]
fn a_number_toggles_a_multiselect_option_and_answers_a_boolean() -> Test {
    let mut state = ready();
    queued(
        &mut state,
        json!({
            "type": "multiselect",
            "key": "q0",
            "title": "Areas",
            "options": [
                { "value": "api", "label": "API" },
                { "value": "ui", "label": "UI" }
            ]
        }),
    )?;
    assert!(
        !state.requests.form_single_choice("frm_q"),
        "a multiselect waits for enter"
    );
    assert!(state.requests.choose_form("frm_q", 2));
    assert!(state.requests.choose_form("frm_q", 1));
    assert_eq!(picks(&state), ["api", "ui"]);
    assert!(state.requests.choose_form("frm_q", 2));
    assert_eq!(picks(&state), ["api"]);

    let mut state = ready();
    queued(
        &mut state,
        json!({ "type": "boolean", "key": "q0", "title": "Proceed?" }),
    )?;
    assert_eq!(state.requests.form_choices("frm_q"), 2);
    assert!(state.requests.choose_form("frm_q", 1));
    assert_eq!(value(&state).as_deref(), Some("true"));
    assert!(state.requests.choose_form("frm_q", 2));
    assert_eq!(value(&state).as_deref(), Some("false"));
    Ok(())
}

#[test]
fn free_text_offers_no_numbered_choices() -> Test {
    let mut state = ready();
    queued(
        &mut state,
        json!({ "type": "string", "key": "q0", "title": "Name" }),
    )?;
    assert_eq!(state.requests.form_choices("frm_q"), 0);
    assert!(!state.requests.choose_form("frm_q", 1));
    assert!(!state.requests.form_single_choice("frm_q"));
    Ok(())
}

#[test]
fn an_empty_free_text_form_is_never_sent() -> Test {
    let mut state = ready();
    queued(
        &mut state,
        json!({ "type": "string", "key": "q0", "title": "Why", "custom": true, "options": [] }),
    )?;
    assert_eq!(submit(&mut state), None);
    assert_eq!(
        state
            .requests
            .form_input("frm_q")
            .and_then(|input| input.error()),
        Some("answer at least one question or press esc")
    );
    Ok(())
}

#[test]
fn a_multiselect_option_with_a_comma_is_answered_with_its_label() -> Test {
    let mut state = ready();
    queued(
        &mut state,
        json!({
            "type": "multiselect",
            "key": "q0",
            "title": "Runtime",
            "custom": true,
            "options": [
                { "value": "Yes, proceed", "label": "Yes, proceed" },
                { "value": "Python (CPython, PyPy)", "label": "Python (CPython, PyPy)" }
            ]
        }),
    )?;
    state.requests.toggle_form("frm_q");
    assert_eq!(picks(&state), ["Yes, proceed"]);
    state.requests.toggle_form("frm_q");
    assert!(
        picks(&state).is_empty(),
        "a second space removes the option"
    );
    assert!(state.requests.choose_form("frm_q", 2));
    assert!(state.requests.choose_form("frm_q", 1));
    let answer = submit(&mut state).ok_or("the multiselect submits")?;
    assert_eq!(
        answer.get("q0"),
        Some(&FormValue::Strings(vec![
            "Yes, proceed".to_string(),
            "Python (CPython, PyPy)".to_string()
        ]))
    );
    Ok(())
}

#[test]
fn a_single_choice_with_a_comma_keeps_its_highlight() -> Test {
    let mut state = ready();
    queued_fields(
        &mut state,
        json!([
            { "type": "string", "key": "q0", "title": "Go", "custom": false, "options": [
                { "value": "No", "label": "No" },
                { "value": "Yes, proceed", "label": "Yes, proceed" }
            ], "default": "Yes, proceed" },
            { "type": "string", "key": "q1", "title": "Why" }
        ]),
    )?;
    let option = state
        .requests
        .form_input("frm_q")
        .map(plasma_tui_core::FormInput::option);
    assert_eq!(option, Some(1));
    Ok(())
}

#[test]
fn enter_on_a_highlighted_choice_answers_the_focused_question() -> Test {
    let mut state = ready();
    let question = |key: &str| {
        json!({
            "type": "string",
            "key": key,
            "title": key,
            "custom": true,
            "options": [
                { "value": "Small", "label": "Small" },
                { "value": "Large", "label": "Large" }
            ]
        })
    };
    queued_fields(&mut state, json!([question("q0"), question("q1")]))?;
    assert!(state.requests.choose_form("frm_q", 2));
    state.requests.focus_form("frm_q", 1);
    let answer = submit(&mut state).ok_or("the form submits")?;
    assert_eq!(
        answer,
        FormAnswer::from([
            ("q0".to_string(), FormValue::String("Large".to_string())),
            ("q1".to_string(), FormValue::String("Small".to_string())),
        ])
    );
    Ok(())
}

#[test]
fn a_digit_typed_into_a_custom_answer_is_text_not_a_pick() -> Test {
    let mut state = ready();
    queued(&mut state, choice())?;
    state.requests.insert_form("frm_q", 'v');
    assert!(state.requests.form_typing("frm_q"));
    assert!(!state.requests.choose_form("frm_q", 2));
    state.requests.insert_form("frm_q", '2');
    assert_eq!(value(&state).as_deref(), Some("v2"));
    Ok(())
}
