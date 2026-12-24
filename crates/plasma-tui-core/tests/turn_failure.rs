mod common;

use common::{Test, load_messages, ready, send_json, user_message};
use plasma_protocol::SessionMessage;
use plasma_tui_core::{AppState, BlockKind};
use serde_json::json;

const ERROR: &str = "provider returned HTTP 401";

fn failures(state: &AppState) -> Vec<String> {
    state
        .transcript
        .blocks("ses_1", false)
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Failed { text } => Some(format!("row: {text}")),
            BlockKind::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn turn(state: &mut AppState, at: f64, step: Option<&str>) -> Test {
    let mut events = vec![("session.execution.started", json!({ "sessionID": "ses_1" }))];
    if let Some(id) = step {
        events.push((
            "session.step.started",
            json!({
                "sessionID": "ses_1", "assistantMessageID": id, "started": at,
                "model": { "id": "m", "providerID": "p" }
            }),
        ));
        events.push((
            "session.step.failed",
            json!({
                "sessionID": "ses_1", "assistantMessageID": id,
                "error": { "type": "provider", "message": ERROR }
            }),
        ));
    }
    events.push((
        "session.execution.failed",
        json!({ "sessionID": "ses_1", "error": ERROR }),
    ));
    for (kind, data) in events {
        send_json(state, &format!("{kind}:{at}"), kind, at, data)?;
    }
    Ok(())
}

fn failed_outside_a_step(id: &str, at: f64) -> Result<SessionMessage, serde_json::Error> {
    serde_json::from_value(json!({
        "type": "synthetic", "id": id, "time": { "created": at }, "text": ERROR,
        "description": "turn failed", "metadata": { "source": "turn-failed" }
    }))
}

#[test]
fn a_failed_step_is_the_only_row_for_its_turn() -> Test {
    let mut state = ready();
    turn(&mut state, 1_000.0, Some("msg_a"))?;
    let row = format!("row: {ERROR}");
    assert_eq!(failures(&state), std::slice::from_ref(&row));
    turn(&mut state, 2_000.0, None)?;
    assert_eq!(
        failures(&state),
        [row, format!("turn failed: {ERROR}")],
        "a later turn that fails outside a step says so, even with the same text"
    );
    Ok(())
}

#[test]
fn loaded_history_replaces_the_notice_for_the_same_failure() -> Test {
    let mut state = ready();
    turn(&mut state, 1_000.0, None)?;
    turn(&mut state, 2_000.0, None)?;
    let notice = format!("turn failed: {ERROR}");
    let row = format!("row: {ERROR}");
    let second = user_message("msg_u2", "again", 1_900.0)?;
    load_messages(&mut state, "ses_1", vec![second.clone()]);
    assert_eq!(failures(&state), [notice.clone(), notice.clone()]);
    load_messages(
        &mut state,
        "ses_1",
        vec![second.clone(), failed_outside_a_step("msg_err_2", 2_000.0)?],
    );
    assert_eq!(failures(&state), [notice, row.clone()]);
    load_messages(
        &mut state,
        "ses_1",
        vec![
            failed_outside_a_step("msg_err_1", 1_000.0)?,
            second,
            failed_outside_a_step("msg_err_2", 2_000.0)?,
        ],
    );
    assert_eq!(failures(&state), [row.clone(), row]);
    Ok(())
}

#[test]
fn a_failed_compact_keeps_its_reason_over_a_refetch() -> Test {
    let failed_step: SessionMessage = serde_json::from_value(json!({
        "type": "assistant", "id": "msg_a", "agent": "main",
        "model": { "id": "m", "providerID": "p" },
        "time": { "created": 1_001.0, "completed": 1_002.0 }, "content": [], "finish": "error",
        "error": { "type": "provider", "message": ERROR }
    }))?;
    let failed_turn = failed_outside_a_step("msg_err_1", 1_001.0)?;
    let summary = json!({
        "sessionID": "ses_1",
        "message": {
            "type": "compaction", "id": "msg_c", "status": "failed",
            "time": { "created": 2_000.0 }
        }
    });
    for (failure, summary) in [
        (&failed_step, Some(&summary)),
        (&failed_step, None),
        (&failed_turn, None),
    ] {
        let mut state = ready();
        let history = vec![user_message("msg_u1", "go", 1_000.0)?, failure.clone()];
        load_messages(&mut state, "ses_1", history.clone());
        if let Some(summary) = summary {
            send_json(
                &mut state,
                "compaction",
                "session.compaction.updated",
                2_000.0,
                summary.clone(),
            )?;
        }
        turn(&mut state, 2_000.0, None)?;
        let expected = [format!("row: {ERROR}"), format!("turn failed: {ERROR}")];
        assert_eq!(failures(&state), expected);
        load_messages(&mut state, "ses_1", history);
        assert_eq!(failures(&state), expected, "summary {}", summary.is_some());
    }
    Ok(())
}

#[test]
fn a_turn_failure_without_a_message_is_an_error_row_after_a_reload() -> Test {
    let mut state = ready();
    load_messages(
        &mut state,
        "ses_1",
        vec![failed_outside_a_step("msg_err_e1", 900.0)?],
    );
    assert_eq!(failures(&state), [format!("row: {ERROR}")]);
    Ok(())
}
