mod common;

use common::{Test, ready, send_json, submitted};
use plasma_protocol::{FormAnswer, FormInfo, FormValue};
use plasma_tui_core::RowState;
use plasma_tui_core::overlay::rows;
use plasma_tui_core::{Effect, Msg, Overlay, update};
use serde_json::json;

fn question(
    id: &str,
    session: &str,
    asked: f64,
    blocking: bool,
    status: &str,
) -> Result<FormInfo, serde_json::Error> {
    serde_json::from_value(question_value(id, session, asked, blocking, status))
}

fn question_value(
    id: &str,
    session: &str,
    asked: f64,
    blocking: bool,
    status: &str,
) -> serde_json::Value {
    json!({
        "id": id,
        "sessionID": session,
        "title": "Question",
        "metadata": {
            "kind": "question", "blocking": blocking, "asked": asked, "status": status,
            "sessionTitle": "Refactor auth", "agent": "explore"
        },
        "fields": [{
            "type": "string", "key": "q0", "title": format!("Which db for {id}?"),
            "required": true, "custom": true,
            "options": [
                { "value": "pg", "label": "pg" },
                { "value": "sqlite", "label": "sqlite" }
            ]
        }]
    })
}

fn load(state: &mut plasma_tui_core::AppState, list: Vec<FormInfo>) {
    update(
        state,
        Msg::QuestionsLoaded {
            generation: state.requests.generation(),
            questions: list,
        },
    );
}

#[test]
fn a_posted_question_waits_in_the_inbox_without_taking_the_request_zone() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![
            question("q_here", "ses_1", 10.0, false, "open")?,
            question("q_there", "ses_2", 20.0, false, "open")?,
        ],
    );
    let scope = state.request_scope();
    assert!(state.requests.form_in(&scope).is_none());
    assert_eq!(state.requests.pending_for("ses_1"), 0);
    assert_eq!(state.requests.posted().count(), 2);
    Ok(())
}

#[test]
fn a_question_that_holds_its_asker_still_owns_the_request_zone() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q_wait", "ses_1", 10.0, true, "open")?],
    );
    let scope = state.request_scope();
    assert_eq!(
        state.requests.form_in(&scope).map(|f| f.id.as_str()),
        Some("q_wait")
    );
    assert_eq!(state.requests.pending_for("ses_1"), 1);
    assert_eq!(state.requests.posted().count(), 0);
    Ok(())
}

#[test]
fn turn_end_refreshes_without_discarding_an_unacknowledged_question() -> Test {
    for event in [
        "session.execution.succeeded",
        "session.execution.failed",
        "session.execution.interrupted",
    ] {
        let mut state = ready();
        for form in [
            question("q_wait", "ses_2", 1.0, true, "open")?,
            question("q_post", "ses_2", 2.0, false, "open")?,
            question("q_other", "ses_1", 3.0, true, "open")?,
            common::form(
                "form",
                "ses_2",
                "Form",
                common::required_string("name", true),
            )?,
        ] {
            state.requests.queue_form(form);
        }
        assert!(state.requests.open_question("q_wait"));
        let effects = send_json(&mut state, "end", event, 4.0, json!({"sessionID": "ses_2"}))?;
        assert!(effects.contains(&Effect::FetchQuestions {
            generation: state.requests.generation()
        }));
        let ids: Vec<_> = state
            .requests
            .forms()
            .iter()
            .map(|f| f.id.as_str())
            .collect();
        assert_eq!(ids, ["q_wait", "q_post", "q_other", "form"], "{event}");
        assert!(state.requests.form_input("q_wait").is_some());
        assert_eq!(state.requests.opened(), Some("q_wait"));
    }
    Ok(())
}

#[test]
fn the_inbox_lists_oldest_first_with_who_asked_and_whether_it_is_stale() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![
            question("q_new", "ses_2", 30.0, false, "open")?,
            question("q_old", "ses_1", 10.0, true, "open")?,
            question("q_stale", "ses_3", 20.0, false, "expired")?,
        ],
    );
    let effects = submitted(&mut state, "/questions");
    assert!(
        effects.contains(&Effect::FetchQuestions {
            generation: state.requests.generation()
        }),
        "{effects:?}"
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Questions));

    let listed = rows(&state, Overlay::Questions, "");
    let ids: Vec<&str> = listed.items().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["q_old", "q_stale", "q_new"]);
    let states: Vec<RowState> = listed.items().iter().map(|r| r.state).collect();
    assert_eq!(
        states,
        [RowState::Waiting, RowState::Blocked, RowState::Pending]
    );
    assert_eq!(listed.items()[0].title, "Which db for q_old?");
    assert_eq!(
        listed.items()[0].detail.as_deref(),
        Some("explore in Refactor auth")
    );
    assert_eq!(listed.items()[0].updated, Some(10.0));
    Ok(())
}

#[test]
fn answering_from_the_inbox_routes_by_id_to_the_session_that_asked() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q_there", "ses_2", 20.0, false, "open")?],
    );
    submitted(&mut state, "/questions");
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.requests.opened(), Some("q_there"));
    assert_ne!(state.overlays.top(), Some(Overlay::Questions));
    let scope = state.request_scope();
    assert_eq!(
        state
            .requests
            .form_in(&scope)
            .map(|f| f.session_id.as_str()),
        Some("ses_2"),
        "the pulled question shows over the session on screen"
    );

    state.requests.toggle_form("q_there");
    let effects = update(
        &mut state,
        Msg::ReplyForm {
            form_id: "q_there".to_string(),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::ReplyForm {
            session_id: "ses_2".to_string(),
            form_id: "q_there".to_string(),
            answer: FormAnswer::from([("q0".to_string(), FormValue::String("pg".to_string()))]),
        }]
    );
    assert!(
        state
            .requests
            .form_input("q_there")
            .is_some_and(|i| i.pending())
    );
    update(
        &mut state,
        Msg::FormSettled {
            form_id: "q_there".into(),
            cancelled: false,
        },
    );
    assert!(state.requests.forms().is_empty());
    assert_eq!(state.requests.opened(), None);
    Ok(())
}

#[test]
fn esc_puts_an_open_question_back_and_keeps_its_draft() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q_there", "ses_2", 20.0, false, "open")?],
    );
    assert!(state.requests.open_question("q_there"));
    state.requests.toggle_form("q_there");
    let typed = state
        .requests
        .form_input("q_there")
        .and_then(|i| i.value("q0"))
        .map(str::to_string);
    assert_eq!(typed.as_deref(), Some("pg"));

    let effects = update(
        &mut state,
        Msg::CancelForm {
            form_id: "q_there".to_string(),
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state.requests.opened(), None);
    assert_eq!(state.requests.posted().count(), 1);
    assert_eq!(
        state
            .requests
            .form_input("q_there")
            .and_then(|i| i.value("q0")),
        Some("pg")
    );
    Ok(())
}

#[test]
fn a_stale_question_cannot_be_opened_only_dismissed() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q_stale", "ses_3", 20.0, false, "expired")?],
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Questions,
        },
    );
    let effects = update(&mut state, Msg::OverlayAccept);
    assert!(effects.is_empty());
    assert_eq!(state.requests.opened(), None);

    let effects = update(
        &mut state,
        Msg::DismissQuestion {
            form_id: "q_stale".to_string(),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::CancelForm {
            session_id: "ses_3".to_string(),
            form_id: "q_stale".to_string(),
        }]
    );
    assert!(
        state
            .requests
            .form_input("q_stale")
            .is_some_and(|i| i.pending())
    );
    send_json(
        &mut state,
        "cancel",
        "form.cancelled",
        1001.0,
        json!({"id":"q_stale"}),
    )?;
    assert!(state.requests.forms().is_empty());
    Ok(())
}

#[test]
fn d_in_the_inbox_dismisses_the_highlighted_question() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q_there", "ses_2", 20.0, false, "open")?],
    );
    submitted(&mut state, "/questions");
    let effects = update(&mut state, Msg::OverlayKey { key: 'd' });
    assert_eq!(
        effects,
        vec![Effect::CancelForm {
            session_id: "ses_2".to_string(),
            form_id: "q_there".to_string(),
        }]
    );
    assert_eq!(rows(&state, Overlay::Questions, "").items().len(), 1);
    update(
        &mut state,
        Msg::FormSettled {
            form_id: "q_there".into(),
            cancelled: true,
        },
    );
    assert!(rows(&state, Overlay::Questions, "").items().is_empty());
    Ok(())
}

#[test]
fn a_reload_keeps_typed_answers_and_drops_questions_the_server_no_longer_lists() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![
            question("q_keep", "ses_2", 10.0, false, "open")?,
            question("q_gone", "ses_2", 20.0, false, "open")?,
        ],
    );
    state.requests.toggle_form("q_keep");
    load(
        &mut state,
        vec![question("q_keep", "ses_2", 10.0, false, "expired")?],
    );
    let ids: Vec<&str> = state
        .requests
        .forms()
        .iter()
        .map(|f| f.id.as_str())
        .collect();
    assert_eq!(ids, ["q_keep"]);
    assert_eq!(
        state
            .requests
            .form_input("q_keep")
            .and_then(|i| i.value("q0")),
        Some("pg")
    );
    assert!(plasma_tui_core::is_stale(&state.requests.forms()[0]));
    Ok(())
}

#[test]
fn a_finished_subagent_with_a_posted_question_refreshes_the_inbox() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q_there", "ses_2", 20.0, false, "open")?],
    );
    let task = |status: &str| {
        json!({ "task": {
            "id": "tsk_1", "title": "ask", "parentID": "ses_1", "sessionID": "ses_2",
            "status": status, "dependencies": [], "background": true,
            "time": { "created": 1.0, "updated": 2.0 }
        }})
    };
    let running = send_json(&mut state, "e1", "task.updated", 1.0, task("running"))?;
    assert!(!running.contains(&Effect::FetchQuestions {
        generation: state.requests.generation()
    }));
    let done = send_json(&mut state, "e2", "task.updated", 2.0, task("completed"))?;
    assert!(
        done.contains(&Effect::FetchQuestions {
            generation: state.requests.generation()
        }),
        "{done:?}"
    );
    Ok(())
}

#[test]
fn a_refused_reply_reloads_the_inbox() -> Test {
    let mut state = ready();
    let effects = update(
        &mut state,
        Msg::ActionFailed {
            session_id: Some("ses_2".to_string()),
            message: "conflict: the question was already answered".to_string(),
        },
    );
    assert!(
        effects.contains(&Effect::FetchQuestions {
            generation: state.requests.generation()
        }),
        "{effects:?}"
    );
    Ok(())
}

#[test]
fn d_on_a_blocking_question_asks_before_it_ends_the_wait() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q_wait", "ses_2", 20.0, true, "open")?],
    );
    submitted(&mut state, "/questions");
    let effects = update(&mut state, Msg::OverlayKey { key: 'd' });
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state.requests.forms().len(), 1);

    let effects = update(&mut state, Msg::OverlayKey { key: 'n' });
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state.requests.forms().len(), 1);

    update(&mut state, Msg::OverlayKey { key: 'd' });
    let effects = update(&mut state, Msg::OverlayKey { key: 'y' });
    assert_eq!(
        effects,
        vec![Effect::CancelForm {
            session_id: "ses_2".to_string(),
            form_id: "q_wait".to_string(),
        }]
    );
    assert!(
        state
            .requests
            .form_input("q_wait")
            .is_some_and(|i| i.pending())
    );
    Ok(())
}

#[test]
fn a_late_snapshot_cannot_erase_defer_or_resurrect_a_live_form() -> Test {
    let mut state = ready();
    let form = question("q", "ses_1", 10.0, true, "open")?;
    let before = state.requests.generation();
    send_json(
        &mut state,
        "create",
        "form.created",
        11.0,
        json!({"form":question_value("q", "ses_1", 10.0, true, "open")}),
    )?;
    let created = state.requests.generation();
    for msg in [
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            forms: vec![],
            generation: before,
        },
        Msg::QuestionsLoaded {
            questions: vec![],
            generation: before,
        },
    ] {
        assert!(!update(&mut state, msg).is_empty());
        assert_eq!(state.requests.pending_for("ses_1"), 1);
    }
    state.requests.toggle_form("q");
    send_json(
        &mut state,
        "defer",
        "form.deferred",
        12.0,
        json!({"id":"q", "sessionID":"ses_1"}),
    )?;
    update(
        &mut state,
        Msg::QuestionsLoaded {
            questions: vec![form.clone()],
            generation: created,
        },
    );
    assert_eq!(state.requests.pending_for("ses_1"), 0);
    assert_eq!(state.requests.posted().count(), 1);
    assert_eq!(
        state.requests.form_input("q").and_then(|i| i.value("q0")),
        Some("pg")
    );
    let deferred = state.requests.generation();
    send_json(&mut state, "reply", "form.replied", 13.0, json!({"id":"q"}))?;
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            forms: vec![form],
            generation: deferred,
        },
    );
    assert!(state.requests.forms().is_empty());
    Ok(())
}

#[test]
fn failed_reply_preserves_the_answer_and_allows_one_retry() -> Test {
    let mut state = ready();
    let form = question("q", "ses_1", 10.0, true, "open")?;
    load(&mut state, vec![form]);
    state.requests.toggle_form("q");
    let reply = || Msg::ReplyForm {
        form_id: "q".into(),
    };
    let first = update(&mut state, reply());
    assert!(matches!(first.as_slice(), [Effect::ReplyForm { .. }]));
    state.requests.move_form_option("q", 1);
    state.requests.toggle_form("q");
    assert!(update(&mut state, reply()).is_empty());
    assert!(
        update(
            &mut state,
            Msg::CancelForm {
                form_id: "q".into()
            }
        )
        .is_empty()
    );
    load(&mut state, vec![]);
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            forms: vec![],
            generation,
        },
    );
    update(
        &mut state,
        Msg::FormFailed {
            session_id: "ses_1".into(),
            form_id: "q".into(),
            message: "try again".into(),
        },
    );
    update(
        &mut state,
        Msg::QuestionsLoaded {
            questions: vec![],
            generation,
        },
    );
    let input = state.requests.form_input("q").ok_or("lost draft")?;
    assert_eq!(input.value("q0"), Some("pg"));
    assert_eq!(input.error(), Some("try again"));
    assert_eq!(update(&mut state, reply()), first);
    Ok(())
}

#[test]
fn blocked_chat_keeps_draft_and_attachment_until_it_can_be_sent() -> Test {
    let mut state = ready();
    load(
        &mut state,
        vec![question("q", "ses_1", 10.0, true, "open")?],
    );
    state.composer.set_draft("check @src/lib.rs");
    state
        .composer
        .attach_file("src/lib.rs".into(), "/work/src/lib.rs".into());
    let draft = state.composer.editor().draft();
    assert!(update(&mut state, Msg::SubmitPrompt).is_empty());
    assert_eq!(state.composer.editor().draft(), draft);
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|n| n.text.contains("Chat not sent"))
    );
    send_json(
        &mut state,
        "defer",
        "form.deferred",
        12.0,
        json!({"id":"q"}),
    )?;
    assert!(
        matches!(update(&mut state, Msg::SubmitPrompt).as_slice(), [Effect::AdmitPrompt { text, files, .. }] if text == &draft.text && files.len() == 1)
    );
    Ok(())
}
