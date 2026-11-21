//! The server's low disk and memory warnings.

mod common;

use common::{Test, ready, send_json};
use serde_json::json;

#[test]
fn a_low_resource_shows_until_the_server_reports_none() -> Test {
    let mut state = ready();
    assert!(state.resources.is_empty());
    send_json(
        &mut state,
        "e1",
        "server.resources",
        1500.0,
        json!({ "low": [{ "kind": "disk", "text": "disk low: 3.1 GiB free" }] }),
    )?;
    assert_eq!(state.resources, ["disk low: 3.1 GiB free"]);
    send_json(
        &mut state,
        "e2",
        "server.resources",
        1501.0,
        json!({ "low": [
            { "kind": "disk", "text": "disk low: 2.0 GiB free" },
            { "kind": "memory", "text": "memory low: 0.8 GiB available" },
        ] }),
    )?;
    assert_eq!(
        state.resources,
        ["disk low: 2.0 GiB free", "memory low: 0.8 GiB available"]
    );
    send_json(
        &mut state,
        "e3",
        "server.resources",
        1502.0,
        json!({ "low": [] }),
    )?;
    assert!(state.resources.is_empty());
    Ok(())
}

#[test]
fn a_new_stream_drops_a_warning_the_server_does_not_repeat() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "e1",
        "server.resources",
        1500.0,
        json!({ "low": [{ "kind": "disk", "text": "disk low: 3.1 GiB free" }] }),
    )?;
    send_json(&mut state, "e2", "server.connected", 1600.0, json!({}))?;
    assert!(state.resources.is_empty());
    Ok(())
}
