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
fn reconnect_refreshes_a_resumed_child_while_parent_remains_selected() -> Test {
    use plasma_protocol::{TaskInfo, TaskStatus};
    use serde_json::json;

    let mut state = ready();
    let pending = json!({
        "id": "tsk_resume", "title": "attached work", "kind": "resumed",
        "parentID": "ses_1", "sessionID": "ses_2", "status": "pending",
        "dependencies": [], "background": true,
        "time": { "created": 1_050.0, "updated": 1_050.0 }
    });
    send(
        &mut state,
        event(
            "evt_resume",
            "task.updated",
            1_050.0,
            json!({ "task": pending }),
        )?,
    );
    assert_eq!(
        state.workflow.task("tsk_resume").map(|task| task.status),
        Some(TaskStatus::Pending)
    );
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: None,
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
    assert!(effects.contains(&Effect::FetchTasks {
        session_id: "ses_1".into()
    }));
    let stale: TaskInfo = serde_json::from_value(pending)?;
    let mut blocked = stale.clone();
    blocked.status = TaskStatus::Blocked;
    blocked.time.updated = 1_051.0;
    blocked.error = Some("waiting for the session's current work".into());
    for task in [blocked.clone(), stale] {
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![task],
            },
        );
        let visible = state
            .workflow
            .task("tsk_resume")
            .ok_or("missing resumed task")?;
        assert_eq!(visible.status, TaskStatus::Blocked);
        assert_eq!(visible.time.updated, blocked.time.updated);
        assert_eq!(visible.error, blocked.error);
    }
    assert_eq!(state.active_session(), Some("ses_1"));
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
                generation: state.requests.generation(),
                session_id: "ses_1".to_string()
            },
            Effect::FetchForms {
                generation: state.requests.generation(),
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
            Effect::FetchModelSelection,
        ]
    );
    // Resume: the clock advances again.
    update(&mut state, Msg::Tick { now: 10000.0 });
    assert_eq!(state.elapsed_ms(1000.0), 9000.0);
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
            generation: state.requests.generation(),
            session_id: "ses_child".to_string()
        }));
        assert!(effects.contains(&Effect::FetchForms {
            generation: state.requests.generation(),
            session_id: "ses_child".to_string()
        }));
    }
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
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

#[test]
fn a_turn_that_fails_outside_a_step_says_why_in_the_transcript() -> Test {
    let mut state = ready();
    send(
        &mut state,
        event(
            "evt_failed",
            "session.execution.failed",
            2000.0,
            serde_json::json!({ "sessionID": "ses_1", "error": "unable to open database file" }),
        )?,
    );
    let notices: Vec<String> = state
        .transcript
        .messages("ses_1")
        .iter()
        .filter_map(|m| match &m.kind {
            MessageKind::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notices, ["turn failed: unable to open database file"]);
    Ok(())
}

fn message_fetches(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::FetchMessages { .. }))
        .count()
}

#[test]
fn lost_events_resync_history_at_a_bounded_rate() -> Test {
    let mut state = ready();
    update(&mut state, Msg::Tick { now: 5000.0 });
    let invalid = event(
        "evt_bad_1",
        "session.step.ended",
        5000.0,
        serde_json::json!({ "sessionID": 7 }),
    )?;
    assert_eq!(message_fetches(&send(&mut state, invalid)), 1);

    let mut burst = 0;
    for n in 0..50 {
        burst += message_fetches(&send(
            &mut state,
            event(
                &format!("client-reset:{n}"),
                "stream.reset",
                0.0,
                serde_json::Value::Null,
            )?,
        ));
    }
    assert_eq!(burst, 0, "junk inside one interval waits");
    assert_eq!(
        message_fetches(&update(&mut state, Msg::Tick { now: 5500.0 })),
        0
    );
    assert_eq!(
        message_fetches(&update(&mut state, Msg::Tick { now: 6000.0 })),
        1,
        "the deferred resync still runs"
    );
    assert_eq!(
        message_fetches(&update(&mut state, Msg::Tick { now: 9000.0 })),
        0,
        "nothing left to resync"
    );
    Ok(())
}
