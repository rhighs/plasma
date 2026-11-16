//! Permission and form requests queue in arrival order and reveal the next.

mod common;

use common::{Test, fixture_events, ready, send};
use plasma_tui_core::{Msg, update};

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
fn stale_snapshots_neither_hide_new_requests_nor_restore_resolved_ones() -> Test {
    use common::{send, send_json};
    use plasma_tui_core::{Effect, Msg, update};
    use serde_json::json;

    let mut state = ready();
    let generation = state.requests.generation();
    let events = fixture_events("permissions.jsonl")?;
    send(&mut state, events[0].clone());
    send(&mut state, events[2].clone());
    let request = state.requests.permissions()[0].clone();
    let form = state.requests.forms()[0].clone();
    let effects = update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".into(),
            generation,
            requests: vec![],
        },
    );
    assert!(
        matches!(&effects[..], [Effect::FetchPermissions { generation: next, .. }] if *next == state.requests.generation())
    );
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            generation,
            forms: vec![],
        },
    );
    assert_eq!(state.requests.permissions().len(), 1);
    assert_eq!(state.requests.forms().len(), 1);
    assert!(state.requests.permission_head().is_some());

    let generation = state.requests.generation();
    send_json(
        &mut state,
        "resolved-permission",
        "permission.replied",
        1300.0,
        json!({"sessionID":"ses_1", "requestID":"per_1", "reply":"once"}),
    )?;
    send_json(
        &mut state,
        "resolved-form",
        "form.replied",
        1301.0,
        json!({"sessionID":"ses_1", "id":"frm_1", "answer":{"target":"linux"}}),
    )?;
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".into(),
            generation,
            requests: vec![request],
        },
    );
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".into(),
            generation,
            forms: vec![form],
        },
    );
    assert!(state.requests.permissions().is_empty());
    assert!(state.requests.forms().is_empty());
    assert!(state.requests.permission_head().is_none());
    assert!(state.requests.form_head().is_none());
    Ok(())
}
