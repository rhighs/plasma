//! Reconnect: frozen timers, one notice, cleared live line and refetch.

mod common;

use common::{Test, event, fixture_events, ready, send};
use plasma_tui_core::{
    AppState, CONNECTION_LOST, ConnectionStatus, Effect, MessageKind, Msg, update,
};

fn notices(state: &AppState) -> usize {
    state
        .transcript
        .messages("ses_1")
        .iter()
        .filter(|message| {
            matches!(&message.kind, MessageKind::Notice { text } if text == CONNECTION_LOST)
        })
        .count()
}

fn replay_workflow(state: &mut AppState) -> Test {
    for event in fixture_events("workflow.jsonl")? {
        if event.event_type == "workflow.run.updated"
            || event.event_type == "workflow.step.updated"
            || event.event_type == "task.updated"
        {
            send(state, event);
        }
    }
    Ok(())
}

#[test]
fn reconnect_freezes_timers_clears_live_and_refetches() -> Test {
    let mut state = ready();
    replay_workflow(&mut state)?;
    assert!(state.workflow.live().is_some());
    update(&mut state, Msg::Tick { now: 6000.0 });
    let before = state.elapsed_ms(1000.0);
    assert_eq!(before, 5000.0);

    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: Some("stream closed".to_string()),
        },
    );
    assert!(state.workflow.live().is_none());
    assert_eq!(state.connection.frozen_at(), Some(6000.0));
    assert_eq!(notices(&state), 1);

    // Ticks while disconnected do not move any timer.
    update(&mut state, Msg::Tick { now: 9000.0 });
    assert_eq!(state.elapsed_ms(1000.0), 5000.0);

    // The second half of a reconnect (reconnecting -> disconnected) does not
    // add another notice.
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Disconnected,
            attempt: 2,
            error: Some("stream closed".to_string()),
        },
    );
    assert_eq!(notices(&state), 1);

    let effects = update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    assert_eq!(
        effects,
        vec![
            Effect::FetchSession {
                session_id: "ses_1".to_string()
            },
            Effect::FetchMessages {
                generation: 2,
                session_id: "ses_1".to_string(),
                limit: 200,
                cursor: None
            },
            Effect::FetchPermissions {
                session_id: "ses_1".to_string()
            },
            Effect::FetchForms {
                session_id: "ses_1".to_string()
            },
            Effect::FetchTasks {
                session_id: "ses_1".to_string()
            },
            Effect::FetchWorkflowDefinitions {
                session_id: "ses_1".to_string()
            },
            Effect::FetchWorkflow {
                run_id: "wfr_1".to_string()
            },
            Effect::FetchActive { generation: 2 },
        ]
    );
    // Resume: the clock advances again.
    update(&mut state, Msg::Tick { now: 10000.0 });
    assert_eq!(state.elapsed_ms(1000.0), 9000.0);
    Ok(())
}

#[test]
fn reconnect_without_a_known_run_asks_for_the_run_list() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: Some("dropped".to_string()),
        },
    );
    let effects = update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    assert!(effects.contains(&Effect::FetchWorkflows {
        session_id: "ses_1".to_string()
    }));
    Ok(())
}

#[test]
fn reconnect_mid_stream_matches_an_uninterrupted_replay() -> Test {
    let mut steady = ready();
    common::send_json(
        &mut steady,
        "evt_step",
        "session.step.started",
        1000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "agent": "build",
            "model": { "id": "m", "providerID": "p" },
            "started": 1000.0
        }),
    )?;
    common::send_json(
        &mut steady,
        "evt_streamed",
        "session.step.streamed",
        1005.0,
        serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a" }),
    )?;
    common::send_json(
        &mut steady,
        "evt_text_started",
        "session.text.started",
        1006.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0
        }),
    )?;
    common::send_json(
        &mut steady,
        "evt_text_delta",
        "session.text.delta",
        1010.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0,
            "delta": "Hello."
        }),
    )?;
    common::send_json(
        &mut steady,
        "evt_text_ended",
        "session.text.ended",
        1015.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0,
            "text": "Hello."
        }),
    )?;
    common::send_json(
        &mut steady,
        "evt_step_ended",
        "session.step.ended",
        1020.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "finish": "stop",
            "cost": 0.01,
            "tokens": { "input": 10, "output": 5, "reasoning": 2, "cache": { "read": 0, "write": 0 } }
        }),
    )?;

    let mut dropped = ready();
    common::send_json(
        &mut dropped,
        "evt_step",
        "session.step.started",
        1000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "agent": "build",
            "model": { "id": "m", "providerID": "p" },
            "started": 1000.0
        }),
    )?;
    common::send_json(
        &mut dropped,
        "evt_text_started",
        "session.text.started",
        1006.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0
        }),
    )?;
    common::send_json(
        &mut dropped,
        "evt_text_delta",
        "session.text.delta",
        1010.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0,
            "delta": "Hel"
        }),
    )?;
    update(
        &mut dropped,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: Some("dropped".to_string()),
        },
    );
    let projected: plasma_protocol::SessionMessage = serde_json::from_value(serde_json::json!({
        "id": "msg_a",
        "time": { "created": 1000.0, "streamed": 1005.0, "completed": 1020.0 },
        "type": "assistant",
        "agent": "build",
        "model": { "id": "m", "providerID": "p" },
        "content": [{ "type": "text", "text": "Hello." }],
        "finish": "stop",
        "cost": 0.01,
        "tokens": { "input": 10, "output": 5, "reasoning": 2, "cache": { "read": 0, "write": 0 } }
    }))?;
    common::load_messages(&mut dropped, "ses_1", vec![projected]);
    update(
        &mut dropped,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );

    for state in [&mut steady, &mut dropped] {
        common::send_json(
            state,
            "evt_exec_succeeded",
            "session.execution.succeeded",
            1030.0,
            serde_json::json!({ "sessionID": "ses_1" }),
        )?;
    }

    // The revision is a render-cache counter that counts edits, and a replay
    // after a reconnect edits more often; the content must still match.
    let content = |state: &AppState| -> Vec<plasma_tui_core::TranscriptMessage> {
        state
            .transcript
            .messages("ses_1")
            .iter()
            .filter(|message| !message.local)
            .map(|message| plasma_tui_core::TranscriptMessage {
                revision: 0,
                ..message.clone()
            })
            .collect()
    };
    let steady_messages = content(&steady);
    let dropped_messages = content(&dropped);
    assert_eq!(
        format!("{steady_messages:?}"),
        format!("{dropped_messages:?}")
    );
    assert_eq!(notices(&dropped), 1);
    Ok(())
}

#[test]
fn shutdown_freezes_without_a_lost_connection_notice() -> Test {
    let mut state = ready();
    update(&mut state, Msg::Tick { now: 4000.0 });
    update(&mut state, Msg::Shutdown);
    assert_eq!(notices(&state), 0);
    assert_eq!(state.connection.frozen_at(), Some(4000.0));
    assert!(state.workflow.live().is_none());
    update(&mut state, Msg::Tick { now: 9000.0 });
    assert_eq!(state.elapsed_ms(1000.0), 3000.0);
    Ok(())
}

#[test]
fn the_first_connection_refetches_without_a_notice() -> Test {
    let mut state = AppState::default();
    let effects = update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    assert!(effects.is_empty());
    let effects = update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    assert_eq!(
        effects.first(),
        Some(&Effect::FetchSession {
            session_id: "ses_1".to_string()
        })
    );
    assert_eq!(notices(&state), 0);
    Ok(())
}

#[test]
fn a_stale_message_page_never_overwrites_a_newer_one() -> Test {
    let mut state = ready();
    for status in [ConnectionStatus::Reconnecting, ConnectionStatus::Connected] {
        update(
            &mut state,
            Msg::Connection {
                status,
                attempt: 0,
                error: None,
            },
        );
    }
    let newest = state.message_fetches.get("ses_1").copied().unwrap_or(0);
    assert!(newest >= 2, "each refetch takes a new generation");
    let page =
        |id: &str, text: &str| -> Result<plasma_protocol::SessionMessage, serde_json::Error> {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "time": { "created": 1000.0 },
                "type": "user",
                "text": text
            }))
        };
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".to_string(),
            messages: vec![page("msg_new", "newer")?],
            cursor: None,
            generation: newest,
        },
    );
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".to_string(),
            messages: vec![page("msg_old", "older")?],
            cursor: None,
            generation: newest - 1,
        },
    );
    let ids: Vec<&str> = state
        .transcript
        .messages("ses_1")
        .iter()
        .filter(|message| !message.local)
        .map(|message| message.id.as_str())
        .collect();
    assert_eq!(ids, vec!["msg_new"]);
    Ok(())
}

#[test]
fn reconnect_rereads_requests_queued_in_other_sessions() -> Test {
    let mut state = ready();
    state.requests.queue_permission(common::permission(
        "per_child",
        "ses_child",
        "bash",
        &["ls"],
    )?);
    for status in [ConnectionStatus::Reconnecting, ConnectionStatus::Connected] {
        let effects = update(
            &mut state,
            Msg::Connection {
                status,
                attempt: 0,
                error: None,
            },
        );
        if status != ConnectionStatus::Connected {
            continue;
        }
        assert!(effects.contains(&Effect::FetchPermissions {
            session_id: "ses_child".to_string()
        }));
        assert!(effects.contains(&Effect::FetchForms {
            session_id: "ses_child".to_string()
        }));
    }
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_child".to_string(),
            requests: Vec::new(),
        },
    );
    assert!(
        state.requests.permissions().is_empty(),
        "an answered request leaves the queue"
    );
    Ok(())
}

#[test]
fn the_active_set_sets_running_on_attach_and_clears_a_stale_running() -> Test {
    let mut state = ready();
    assert!(!state.sessions.is_running("ses_1"));
    let generation = state.active_fetch;
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: vec!["ses_1".to_string()],
            generation,
        },
    );
    assert!(
        state.sessions.is_running("ses_1"),
        "an executing session is running on attach"
    );
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: Vec::new(),
            generation,
        },
    );
    assert!(
        !state.sessions.is_running("ses_1"),
        "a turn that ended during a disconnect is idle after the refetch"
    );
    Ok(())
}

fn reconnect(state: &mut AppState) -> u64 {
    update(
        state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: None,
        },
    );
    let effects = update(
        state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    let generation = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::FetchActive { generation } => Some(*generation),
            _ => None,
        })
        .unwrap_or_default();
    assert!(generation > 0, "a reconnect reads the active set");
    generation
}

#[test]
fn a_snapshot_read_before_execution_started_does_not_idle_the_turn() -> Test {
    let mut state = ready();
    let generation = reconnect(&mut state);
    send(
        &mut state,
        event(
            "evt_start",
            "session.execution.started",
            2000.0,
            serde_json::json!({ "sessionID": "ses_1" }),
        )?,
    );
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: Vec::new(),
            generation,
        },
    );
    assert!(
        state.sessions.is_running("ses_1"),
        "the live start is newer than the snapshot"
    );
    let generation = reconnect(&mut state);
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: Vec::new(),
            generation,
        },
    );
    assert!(
        !state.sessions.is_running("ses_1"),
        "a snapshot requested after the event applies"
    );
    Ok(())
}

#[test]
fn a_snapshot_read_before_execution_ended_does_not_keep_the_turn_running() -> Test {
    let mut state = ready();
    send(
        &mut state,
        event(
            "evt_start",
            "session.execution.started",
            2000.0,
            serde_json::json!({ "sessionID": "ses_1" }),
        )?,
    );
    let generation = reconnect(&mut state);
    send(
        &mut state,
        event(
            "evt_end",
            "session.execution.succeeded",
            3000.0,
            serde_json::json!({ "sessionID": "ses_1" }),
        )?,
    );
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: vec!["ses_1".to_string()],
            generation,
        },
    );
    assert!(!state.sessions.is_running("ses_1"));
    Ok(())
}

#[test]
fn an_older_snapshot_arriving_after_a_newer_one_is_dropped() -> Test {
    let mut state = ready();
    let older = reconnect(&mut state);
    let newer = reconnect(&mut state);
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: vec!["ses_1".to_string()],
            generation: newer,
        },
    );
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: Vec::new(),
            generation: older,
        },
    );
    assert!(state.sessions.is_running("ses_1"));
    Ok(())
}

#[test]
fn a_stream_reset_refetches_while_connected() -> Test {
    let mut state = ready();
    let effects = send(
        &mut state,
        event(
            "reset:7",
            "stream.reset",
            1.0,
            serde_json::json!({ "floor": 3, "head": 9 }),
        )?,
    );
    assert!(
        effects.contains(&Effect::FetchSession {
            session_id: "ses_1".to_string()
        }),
        "{effects:?}"
    );
    assert!(state.connection.is_connected());
    Ok(())
}

#[test]
fn a_refetch_keeps_client_notices_in_time_order() -> Test {
    let mut state = ready();
    let page = || -> Result<Vec<plasma_protocol::SessionMessage>, Box<dyn std::error::Error>> {
        Ok(vec![
            common::user_message("msg_u1", "first", 1000.0)?,
            common::user_message("msg_u2", "second", 3000.0)?,
        ])
    };
    common::load_messages(&mut state, "ses_1", page()?);
    let notice = state
        .transcript
        .append_notice("ses_1", 2000.0, CONNECTION_LOST);
    common::load_messages(&mut state, "ses_1", page()?);
    let ids: Vec<&str> = state
        .transcript
        .messages("ses_1")
        .iter()
        .map(|message| message.id.as_str())
        .collect();
    assert_eq!(ids, ["msg_u1", notice.as_str(), "msg_u2"]);
    Ok(())
}
