//! Permission and form requests queue in arrival order and reveal the next.

mod common;

use common::{Test, fixture_events, ready, send};
use plasma_protocol::PermissionReply;
use plasma_tui_core::{Effect, Msg, update};

#[test]
fn a_reply_event_removes_the_request() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    for event in events.iter().take(4) {
        send(&mut state, event.clone());
    }
    // The permission reply event names `per_1`.
    send(&mut state, events[4].clone());
    assert_eq!(
        state
            .requests
            .permission_head()
            .map(|request| request.id.as_str()),
        Some("per_2")
    );
    // The form reply event names `frm_1`.
    send(&mut state, events[5].clone());
    assert_eq!(
        state.requests.form_head().map(|form| form.id.as_str()),
        Some("frm_2")
    );
    Ok(())
}

#[test]
fn reloading_a_session_does_not_reorder_other_sessions() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    for event in events.iter().take(4) {
        send(&mut state, event.clone());
    }
    let loaded = serde_json::from_value(serde_json::json!({
        "id": "per_1",
        "sessionID": "ses_1",
        "action": "shell",
        "resources": ["cargo test"]
    }))?;
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
            session_id: "ses_1".to_string(),
            requests: vec![loaded],
        },
    );
    let permissions: Vec<&str> = state
        .requests
        .permissions()
        .iter()
        .map(|request| request.id.as_str())
        .collect();
    assert_eq!(permissions, ["per_1"]);
    Ok(())
}

#[test]
fn stale_empty_permissions_do_not_hide_a_new_request() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    let generation = state.requests.generation();
    send(&mut state, events[0].clone());

    let effects = update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".into(),
            generation,
            requests: vec![],
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::FetchPermissions { session_id, generation: next }]
            if session_id == "ses_1" && *next == state.requests.generation()
    ));
    assert_eq!(state.requests.permissions().len(), 1);
    assert_eq!(
        state
            .requests
            .permission_head()
            .map(|request| request.id.as_str()),
        Some("per_1")
    );
    Ok(())
}

#[test]
fn stale_populated_permissions_do_not_restore_a_resolved_request() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    send(&mut state, events[0].clone());
    let request = state.requests.permissions()[0].clone();
    let generation = state.requests.generation();
    send(&mut state, events[4].clone());
    assert!(state.requests.permissions().is_empty());

    let effects = update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".into(),
            generation,
            requests: vec![request],
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::FetchPermissions { session_id, generation: next }]
            if session_id == "ses_1" && *next == state.requests.generation()
    ));
    assert!(state.requests.permissions().is_empty());
    assert!(state.requests.permission_head().is_none());
    Ok(())
}

#[test]
fn stale_empty_forms_do_not_hide_a_new_form() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    let generation = state.requests.generation();
    send(&mut state, events[2].clone());

    let effects = update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            generation,
            forms: vec![],
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::FetchForms { session_id, generation: next }]
            if session_id == "ses_1" && *next == state.requests.generation()
    ));
    assert_eq!(state.requests.forms().len(), 1);
    assert_eq!(
        state.requests.form_head().map(|form| form.id.as_str()),
        Some("frm_1")
    );
    Ok(())
}

#[test]
fn stale_populated_forms_do_not_restore_a_resolved_form() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    send(&mut state, events[2].clone());
    let form = state.requests.forms()[0].clone();
    let generation = state.requests.generation();
    send(&mut state, events[5].clone());
    assert!(state.requests.forms().is_empty());

    let effects = update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            generation,
            forms: vec![form],
        },
    );

    assert!(matches!(
        effects.as_slice(),
        [Effect::FetchForms { session_id, generation: next }]
            if session_id == "ses_1" && *next == state.requests.generation()
    ));
    assert!(state.requests.forms().is_empty());
    assert!(state.requests.form_head().is_none());
    Ok(())
}

#[test]
fn current_empty_forms_remove_a_pending_form() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    send(&mut state, events[2].clone());
    assert_eq!(
        state.requests.form_head().map(|form| form.id.as_str()),
        Some("frm_1")
    );
    let generation = state.requests.generation();

    let effects = update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            generation,
            forms: vec![],
        },
    );

    assert!(effects.is_empty());
    assert!(state.requests.forms().is_empty());
    assert!(state.requests.form_head().is_none());
    Ok(())
}

#[test]
fn failed_answers_can_restore_requests_through_a_fresh_snapshot() -> Test {
    let events = fixture_events("permissions.jsonl")?;
    let mut state = ready();
    send(&mut state, events[0].clone());
    send(&mut state, events[2].clone());
    let request = state.requests.permissions()[0].clone();
    let form = state.requests.forms()[0].clone();

    let effects = update(
        &mut state,
        Msg::ReplyPermission {
            request_id: request.id.clone(),
            decision: PermissionReply::Once,
        },
    );
    assert!(effects.contains(&Effect::ReplyPermission {
        session_id: "ses_1".into(),
        request_id: "per_1".into(),
        decision: PermissionReply::Once,
    }));
    let effects = update(
        &mut state,
        Msg::CancelForm {
            form_id: form.id.clone(),
        },
    );
    assert!(effects.contains(&Effect::CancelForm {
        session_id: "ses_1".into(),
        form_id: "frm_1".into(),
    }));
    assert!(state.requests.permissions().is_empty());
    assert!(state.requests.forms().is_empty());

    let effects = update(
        &mut state,
        Msg::ActionFailed {
            message: "reply failed".into(),
        },
    );
    let generation = state.requests.generation();
    assert!(effects.contains(&Effect::FetchPermissions {
        session_id: "ses_1".into(),
        generation,
    }));
    assert!(effects.contains(&Effect::FetchForms {
        session_id: "ses_1".into(),
        generation,
    }));
    assert!(state.requests.permissions().is_empty());
    assert!(state.requests.forms().is_empty());

    let effects = update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".into(),
            generation,
            requests: vec![request],
        },
    );
    assert!(effects.is_empty());
    let effects = update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            generation,
            forms: vec![form],
        },
    );
    assert!(effects.is_empty());
    assert_eq!(
        state
            .requests
            .permission_head()
            .map(|request| request.id.as_str()),
        Some("per_1")
    );
    assert_eq!(
        state.requests.form_head().map(|form| form.id.as_str()),
        Some("frm_1")
    );
    Ok(())
}
