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
    update(
        &mut state,
        Msg::PermissionsLoaded {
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
