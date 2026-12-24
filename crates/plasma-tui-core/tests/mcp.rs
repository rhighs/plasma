mod common;

use common::{Test, ready, send_json};
use plasma_tui_core::{BlockKind, Effect, Msg, Overlay, update};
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
fn an_open_mcp_list_refreshes_in_place_when_a_server_changes() -> Test {
    let mut state = ready();
    let changed = |state: &mut _, id: &str| send_json(state, id, "mcp.changed", 1500.0, json!({}));
    let servers = |status: &str| -> Result<Msg, serde_json::Error> {
        Ok(Msg::McpLoaded(serde_json::from_value(
            json!([{ "name": "gh", "status": { "status": status } }]),
        )?))
    };
    let shown = |state: &plasma_tui_core::AppState| {
        let surface = state.overlays.surface(Overlay::Mcp)?;
        let rows = plasma_tui_core::surface_rows(state, surface);
        Some(format!("{:?}", rows.items()))
    };
    assert!(changed(&mut state, "e1")?.is_empty());

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Mcp,
        },
    );
    update(&mut state, servers("pending")?);
    let before = shown(&state).ok_or("no list")?;
    assert!(before.contains("starting"), "{before}");
    assert_eq!(changed(&mut state, "e2")?, [Effect::FetchMcp]);
    assert_eq!(shown(&state), Some(before));

    update(&mut state, servers("connected")?);
    let after = shown(&state).ok_or("no list")?;
    assert!(after.contains("connected"), "{after}");

    update(&mut state, Msg::PopOverlay);
    assert!(changed(&mut state, "e3")?.is_empty());
    Ok(())
}
