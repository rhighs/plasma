//! Question forms record a choice, and a subagent's requests are answered from
//! the parent view.

mod common;

use common::{Test, form, ready, send_json, session_info};
use plasma_protocol::{FormAnswer, FormValue};
use plasma_tui_core::{AppState, Effect, Msg, update};
use serde_json::json;

fn queued(state: &mut AppState, field: serde_json::Value) -> Test {
    let pending = form("frm_q", "ses_1", "Questions", field)?;
    let generation = state.requests.generation();
    update(
        state,
        Msg::FormsLoaded {
            generation,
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
        "evt_form",
        "form.created",
        2.0,
        json!({
            "form": {
                "id": "frm_grandchild",
                "sessionID": "ses_grandchild",
                "title": "Question",
                "fields": [{ "type": "string", "key": "q0", "title": "Proceed?" }]
            }
        }),
    )?;
    assert!(effects.contains(&Effect::FetchSession {
        session_id: "ses_grandchild".to_string()
    }));
    assert!(state.requests.form_in(&state.request_scope()).is_none());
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
            .form_in(&state.request_scope())
            .map(|request| request.id.as_str()),
        Some("frm_grandchild"),
        "a grandchild's request reaches the root view"
    );
    let own = form(
        "frm_own",
        "ses_1",
        "Own",
        json!({ "type": "string", "key": "q0", "title": "Own" }),
    )?;
    state.requests.queue_form(own);
    assert_eq!(
        state
            .requests
            .form_in(&["ses_unrelated".to_string()])
            .map(|request| request.id.as_str()),
        None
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

#[test]
fn backspace_cannot_corrupt_strict_or_picked_choice_fields_but_edits_custom_and_text() -> Test {
    // Strict choice (`custom: false`): backspace leaves selected option untouched.
    let mut state = ready();
    queued(
        &mut state,
        json!({
            "type": "string",
            "key": "q0",
            "title": "Mode",
            "custom": false,
            "options": [
                { "value": "fast", "label": "Fast" },
                { "value": "safe", "label": "Safe" }
            ]
        }),
    )?;
    assert_eq!(value(&state).as_deref(), Some("fast"));
    state.requests.backspace_form("frm_q");
    assert_eq!(
        value(&state).as_deref(),
        Some("fast"),
        "backspace must not corrupt a strict choice field"
    );

    // Custom-capable choice (`custom: true`): backspace ignores picked option, edits custom text.
    let mut state = ready();
    queued(&mut state, choice())?;
    assert!(state.requests.choose_form("frm_q", 1));
    assert_eq!(value(&state).as_deref(), Some("Small"));
    state.requests.backspace_form("frm_q");
    assert_eq!(
        value(&state).as_deref(),
        Some("Small"),
        "backspace must not corrupt a picked option while not typing custom"
    );
    state.requests.insert_form("frm_q", 'x');
    state.requests.insert_form("frm_q", 'y');
    assert_eq!(value(&state).as_deref(), Some("xy"));
    state.requests.backspace_form("frm_q");
    assert_eq!(value(&state).as_deref(), Some("x"));

    // Plain free-text field: backspace works normally.
    let mut state = ready();
    queued(
        &mut state,
        json!({ "type": "string", "key": "q0", "title": "Note" }),
    )?;
    state.requests.insert_form("frm_q", 'a');
    state.requests.insert_form("frm_q", 'b');
    state.requests.backspace_form("frm_q");
    assert_eq!(value(&state).as_deref(), Some("a"));
    Ok(())
}

#[test]
fn request_scope_traverses_deep_trees_and_handles_cycles_once() -> Test {
    let mut state = ready();
    for (id, parent) in [
        ("ses_a", Some("ses_1")),
        ("ses_b", Some("ses_a")),
        ("ses_c", Some("ses_b")),
        // Cycle back to active session should not loop.
        ("ses_1", Some("ses_c")),
    ] {
        update(
            &mut state,
            Msg::SessionLoaded(Box::new(session_info(id, parent, id, 1.0, 0.0)?)),
        );
    }
    assert_eq!(
        state.request_scope(),
        vec!["ses_1", "ses_a", "ses_b", "ses_c"]
    );
    Ok(())
}
