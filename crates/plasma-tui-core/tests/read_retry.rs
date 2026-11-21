//! A background read that failed on the transport is read again, a few times and slowly.

mod common;

use common::{Test, assistant_message, event, permission, ready, send};
use plasma_tui_core::{AppState, ConnectionStatus, Effect, Msg, SessionStatus, update};

fn tick(state: &mut AppState, now: f64) -> Vec<Effect> {
    update(state, Msg::Tick { now })
}

fn page(effects: &[Effect]) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::FetchMessages {
            cursor: None,
            generation,
            ..
        } => Some(*generation),
        _ => None,
    })
}

fn queue_read(effects: &[Effect], forms: bool) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::FetchPermissions { generation, .. } if !forms => Some(*generation),
        Effect::FetchForms { generation, .. } if forms => Some(*generation),
        _ => None,
    })
}

fn active(effects: &[Effect]) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::FetchActive { generation } => Some(*generation),
        _ => None,
    })
}

fn pages_until(state: &mut AppState, end: i32) -> usize {
    (1250..end)
        .step_by(250)
        .filter(|now| page(&tick(state, f64::from(*now))).is_some())
        .count()
}

fn connection(state: &mut AppState, status: ConnectionStatus) {
    update(
        state,
        Msg::Connection {
            status,
            attempt: 0,
            error: None,
        },
    );
}

#[test]
fn a_failed_message_read_is_retried_and_the_page_loads() -> Test {
    let mut state = ready();
    let failed = state
        .message_fetches
        .get("ses_1")
        .copied()
        .unwrap_or_default();
    assert!(!state.transcript.is_loaded("ses_1"));

    assert!(update(&mut state, Msg::ReadRetry).is_empty());
    assert_eq!(page(&tick(&mut state, 1999.0)), None, "the retry waits");
    let effects = tick(&mut state, 2000.0);
    let generation = page(&effects).ok_or("no message retry")?;
    assert!(generation > failed, "the retry supersedes the failed read");
    assert!(effects.contains(&Effect::FetchSession {
        session_id: "ses_1".into()
    }));
    assert!(effects.contains(&Effect::FetchTasks {
        session_id: "ses_1".into()
    }));

    let loaded = |generation| Msg::MessagesLoaded {
        session_id: "ses_1".into(),
        messages: Vec::new(),
        cursor: None,
        generation,
    };
    update(&mut state, loaded(failed));
    assert!(
        !state.transcript.is_loaded("ses_1"),
        "the older read is dropped"
    );
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            messages: vec![assistant_message("msg_1", 1001.0, "hello")?],
            cursor: None,
            generation,
        },
    );
    assert!(state.transcript.is_loaded("ses_1"));
    assert_eq!(state.transcript.messages("ses_1").len(), 1);
    assert_eq!(pages_until(&mut state, 20_000), 0, "one retry per failure");
    Ok(())
}

#[test]
fn a_failed_permission_read_is_retried_and_the_request_appears() -> Test {
    let mut state = ready();
    let failed = state.requests.generation();
    update(
        &mut state,
        Msg::QueueReadFailed {
            session_id: "ses_1".into(),
            generation: failed,
            forms: false,
            retryable: true,
        },
    );
    let effects = tick(&mut state, 2000.0);
    let generation = queue_read(&effects, false).ok_or("no permission retry")?;
    assert_ne!(generation, failed);
    assert!(queue_read(&effects, true).is_some());
    assert!(state.requests.permissions().is_empty());

    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".into(),
            generation,
            requests: vec![permission("per_1", "ses_1", "bash", &["ls"])?],
        },
    );
    assert_eq!(state.requests.permissions().len(), 1);
    Ok(())
}

#[test]
fn a_failed_queue_read_that_cannot_succeed_is_not_retried() -> Test {
    let mut state = ready();
    let generation = state.requests.generation();
    for forms in [false, true] {
        update(
            &mut state,
            Msg::QueueReadFailed {
                session_id: "ses_1".into(),
                generation,
                forms,
                retryable: false,
            },
        );
    }
    for now in [2000.0, 5000.0, 30_000.0] {
        assert_eq!(tick(&mut state, now), Vec::new());
    }
    Ok(())
}

#[test]
fn a_failed_active_read_is_retried_and_the_session_runs() -> Test {
    let mut state = ready();
    update(&mut state, Msg::ReadRetry);
    let effects = tick(&mut state, 2000.0);
    let generation = active(&effects).ok_or("no active retry")?;
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: vec!["ses_1".into()],
            generation,
        },
    );
    assert_eq!(state.sessions.status("ses_1"), Some(SessionStatus::Running));
    Ok(())
}

#[test]
fn failures_in_one_burst_share_one_retry() {
    let mut state = ready();
    for _ in 0..50 {
        update(&mut state, Msg::ReadRetry);
    }
    assert_eq!(pages_until(&mut state, 20_000), 1);
}

#[test]
fn a_read_that_keeps_failing_backs_off_and_stops() {
    let mut state = ready();
    update(&mut state, Msg::ReadRetry);
    let mut fired = Vec::new();
    for now in (1250..200_000).step_by(250) {
        if page(&tick(&mut state, f64::from(now))).is_some() {
            fired.push(now);
            update(&mut state, Msg::ReadRetry);
        }
    }
    assert_eq!(fired, [2000, 4000, 8000, 16_000, 32_000]);

    let last = state.connection.now();
    update(&mut state, Msg::ReadRetry);
    assert_eq!(page(&tick(&mut state, last + 999.0)), None);
    assert!(
        page(&tick(&mut state, last + 1000.0)).is_some(),
        "a failure long after the last starts over"
    );
}

#[test]
fn a_reconnect_replaces_a_waiting_retry() {
    let mut state = ready();
    update(&mut state, Msg::ReadRetry);
    connection(&mut state, ConnectionStatus::Reconnecting);
    connection(&mut state, ConnectionStatus::Connected);
    assert_eq!(pages_until(&mut state, 20_000), 0);
}

#[test]
fn a_failure_while_disconnected_waits_for_the_reconnect() {
    let mut state = ready();
    connection(&mut state, ConnectionStatus::Reconnecting);
    update(&mut state, Msg::ReadRetry);
    connection(&mut state, ConnectionStatus::Connected);
    assert_eq!(pages_until(&mut state, 20_000), 0);
}

#[test]
fn a_pending_resync_covers_a_waiting_retry() -> Test {
    let mut state = ready();
    update(&mut state, Msg::ReadRetry);
    let reset = event("live:1", "stream.reset", 0.0, serde_json::Value::Null)?;
    let resync = usize::from(page(&send(&mut state, reset)).is_some());
    assert_eq!(resync + pages_until(&mut state, 20_000), 1);
    Ok(())
}
