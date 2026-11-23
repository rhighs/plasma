mod common;

use common::{Test, load_messages, ready, session_info, submitted, user_message};
use plasma_protocol::SessionMessage;
use plasma_tui_core::{AppState, BlockKind, ConnectionStatus, Msg, Overlay, update};
use serde_json::json;

fn note(id: &str, status: &str, at: f64) -> Result<SessionMessage, serde_json::Error> {
    serde_json::from_value(json!({
        "type": "synthetic", "id": id, "time": { "created": at },
        "text": format!("<task-notification>task {id} {status}</task-notification>"),
        "description": format!("task {id} {status}"),
        "metadata": { "source": "task", "tasks": [{ "id": id, "status": status }] }
    }))
}

fn shown(state: &AppState) -> Vec<String> {
    state
        .blocks()
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::TaskNote { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn all_notes() -> Result<Vec<SessionMessage>, serde_json::Error> {
    Ok(vec![
        note("a", "completed", 1.0)?,
        note("b", "failed", 2.0)?,
        note("c", "cancelled", 3.0)?,
        note("d", "timed_out", 4.0)?,
        note("e", "completed", 5.0)?,
    ])
}

#[test]
fn quiet_hides_only_successful_task_notes_and_counts_them() -> Test {
    let mut state = ready();
    load_messages(&mut state, "ses_1", all_notes()?);
    assert_eq!(shown(&state).len(), 5);
    assert_eq!(state.quiet_hidden(), None);

    submitted(&mut state, "/quiet");
    assert!(state.quiet);
    assert_eq!(
        shown(&state),
        [
            "b \u{b7} failed",
            "c \u{b7} cancelled",
            "d \u{b7} timed_out"
        ]
    );
    assert_eq!(state.quiet_hidden(), Some(2));
    assert_eq!(
        state.transcript.blocks("ses_1", false).len(),
        5,
        "nothing is dropped from the retained transcript"
    );

    submitted(&mut state, "/quiet");
    assert!(!state.quiet);
    assert_eq!(shown(&state).len(), 5);
    assert_eq!(state.quiet_hidden(), None);
    Ok(())
}

#[test]
fn quiet_takes_on_off_and_rejects_anything_else() -> Test {
    let mut state = ready();
    submitted(&mut state, "/quiet on");
    assert!(state.quiet);
    submitted(&mut state, "/quiet on");
    assert!(state.quiet);
    submitted(&mut state, "/quiet maybe");
    assert!(state.quiet);
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("usage: /quiet"))
    );
    submitted(&mut state, "/quiet off");
    assert!(!state.quiet);
    Ok(())
}

#[test]
fn quiet_keeps_approvals_and_a_late_completion_never_takes_the_composer() -> Test {
    let mut state = ready();
    load_messages(&mut state, "ses_1", vec![user_message("u", "go", 1.0)?]);
    submitted(&mut state, "/quiet on");
    state.composer.set_draft("half a thought");
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
            session_id: "ses_1".to_string(),
            requests: vec![common::permission(
                "per_1",
                "ses_1",
                "shell",
                &["cargo test"],
            )?],
        },
    );
    let overlays = state.overlays.top();
    let notice = state.notice.clone();
    let mut messages = vec![user_message("u", "go", 1.0)?];
    messages.extend(all_notes()?);
    load_messages(&mut state, "ses_1", messages);
    assert_eq!(state.quiet_hidden(), Some(2));
    assert_eq!(state.composer.draft(), "half a thought");
    assert_eq!(state.overlays.top(), overlays);
    assert_eq!(state.overlays.top(), None::<Overlay>);
    assert_eq!(state.notice, notice);
    let pending: Vec<&str> = state
        .requests
        .permissions()
        .iter()
        .map(|request| request.id.as_str())
        .collect();
    assert_eq!(pending, ["per_1"], "approvals are not notices");
    Ok(())
}

#[test]
fn quiet_is_unaffected_by_a_dropped_connection_and_a_session_switch() -> Test {
    let mut state = ready();
    load_messages(&mut state, "ses_1", all_notes()?);
    submitted(&mut state, "/quiet on");
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: None,
        },
    );
    assert_eq!(state.quiet_hidden(), Some(2));
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session_info("ses_2", None, "other", 1.0, 0.0)?)),
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_string(),
        },
    );
    assert!(state.quiet);
    assert_eq!(state.quiet_hidden(), Some(0));
    Ok(())
}

#[test]
fn search_still_finds_a_note_quiet_hides() -> Test {
    let mut state = ready();
    load_messages(&mut state, "ses_1", all_notes()?);
    submitted(&mut state, "/quiet on");
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Search,
        },
    );
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "task e completed".into(),
        },
    );
    let search = state.search.as_ref().ok_or("search missing")?;
    assert!(!search.matches.is_empty());
    assert!(
        search
            .document()
            .ok_or("hit missing")?
            .text
            .contains("task e completed")
    );
    Ok(())
}
