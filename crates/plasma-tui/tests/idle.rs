use plasma_protocol::{LocationRef, SessionInfo, SessionMessage, SessionTime, TokenUsage};
use plasma_tui::runtime::{tick_period, tick_redraws};
use plasma_tui_core::{AppState, Msg, update};
use std::error::Error;

const TRANSCRIPT_LINES: usize = 200;

type Test = Result<(), Box<dyn Error>>;

fn session() -> SessionInfo {
    SessionInfo {
        id: "ses_1".to_string(),
        parent_id: None,
        project_id: "proj_1".to_string(),
        agent: Some("build".to_string()),
        model: None,
        cost: 0.0,
        tokens: TokenUsage::default(),
        outcome: None,
        time: SessionTime {
            created: 0.0,
            updated: 0.0,
            idle: None,
            viewed: None,
            archived: None,
        },
        title: Some("replay".to_string()),
        subpath: None,
        metadata: None,
        permissions: None,
        location: LocationRef {
            directory: "/tmp/replay".to_string(),
        },
        missing: false,
    }
}

/// A user message whose body wraps to exactly `lines` rendered rows.
fn long_message(index: usize, lines: usize) -> Result<SessionMessage, serde_json::Error> {
    let body = (0..lines)
        .map(|line| {
            format!(
                "transcript line {index:04}-{line:02}: the quick brown fox jumps over the lazy dog"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_value(serde_json::json!({
        "id": format!("msg_{index:04}"),
        "time": { "created": (index as f64) * 10.0, "completed": (index as f64) * 10.0 },
        "text": body,
        "files": [],
        "agents": [],
        "skills": []
    }))
    .map(SessionMessage::User)
}

fn ready() -> AppState {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    update(&mut state, Msg::SessionLoaded(Box::new(session())));
    update(
        &mut state,
        Msg::Connection {
            status: plasma_tui_core::ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    update(&mut state, Msg::Tick { now: 1_000.0 });
    state
}

fn load_transcript(state: &mut AppState) -> Result<(), serde_json::Error> {
    let per_message = 50;
    let messages = (0..TRANSCRIPT_LINES / per_message)
        .map(|index| long_message(index, per_message))
        .collect::<Result<_, _>>()?;
    let generation = state.message_fetches.get("ses_1").copied().unwrap_or(0);
    update(
        state,
        Msg::MessagesLoaded {
            generation,
            session_id: "ses_1".to_string(),
            messages,
            cursor: None,
        },
    );
    Ok(())
}

#[test]
fn an_idle_connected_client_schedules_no_render() -> Test {
    let mut state = ready();
    load_transcript(&mut state)?;
    update(&mut state, Msg::Tick { now: 2_000.0 });
    assert!(
        !tick_redraws(&state),
        "an idle session must not repaint on a timer tick"
    );
    assert!(
        tick_period(tick_redraws(&state)) >= std::time::Duration::from_millis(250),
        "an idle client wakes at most four times a second"
    );

    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
            "id": "evt_idle_busy",
            "type": "session.status",
            "created": 2_100.0,
            "data": { "sessionID": "ses_1", "status": { "type": "busy" } }
        }))?)),
    );
    assert!(tick_redraws(&state), "a running turn repaints its clock");
    assert_eq!(
        tick_period(tick_redraws(&state)),
        std::time::Duration::from_millis(33)
    );

    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
            "id": "evt_idle_done",
            "type": "session.idle",
            "created": 2_200.0,
            "data": { "sessionID": "ses_1" }
        }))?)),
    );
    for now in [2_300.0, 2_333.0, 2_366.0] {
        update(&mut state, Msg::Tick { now });
        assert!(!tick_redraws(&state), "idle again after session.idle");
    }
    Ok(())
}
