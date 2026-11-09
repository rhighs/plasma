//! MCP server failures in the transcript.

mod common;

use common::{Test, ready, send_json};
use plasma_tui_core::{BlockKind, MessageKind};
use serde_json::json;

fn failures(state: &plasma_tui_core::AppState) -> Vec<(String, String)> {
    state
        .blocks()
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::McpFailed { server, reason } => Some((server.clone(), reason.clone())),
            _ => None,
        })
        .collect()
}

fn failed(server: &str, error: &str) -> serde_json::Value {
    json!({ "sessionID": "ses_1", "server": server, "error": error })
}

#[test]
fn a_failed_server_is_noted_once_per_session() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "e1",
        "session.mcp.failed",
        1500.0,
        failed("files", "cannot start npx: not found"),
    )?;
    send_json(
        &mut state,
        "e2",
        "session.mcp.failed",
        1501.0,
        failed("files", "cannot start npx: not found"),
    )?;
    assert_eq!(
        failures(&state),
        vec![(
            "files".to_string(),
            "cannot start npx: not found".to_string()
        )]
    );
    send_json(
        &mut state,
        "e3",
        "session.mcp.failed",
        1502.0,
        failed("gh", "401 unauthorized"),
    )?;
    let all = failures(&state);
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].0, "gh");
    Ok(())
}

#[test]
fn a_failure_in_another_session_is_not_shown_here() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "e1",
        "session.mcp.failed",
        1500.0,
        json!({ "sessionID": "ses_other", "server": "files", "error": "x" }),
    )?;
    assert!(failures(&state).is_empty());
    assert!(
        !state
            .transcript
            .messages("ses_1")
            .iter()
            .any(|m| matches!(m.kind, MessageKind::McpFailed { .. }))
    );
    Ok(())
}
