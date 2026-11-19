mod common;

use common::{Test, load_messages, ready};
use plasma_protocol::SessionMessage;
use plasma_tui_core::BlockKind;
use serde_json::json;

#[test]
fn a_turn_failure_without_a_message_is_an_error_row_after_a_reload() -> Test {
    let mut state = ready();
    let fail: SessionMessage = serde_json::from_value(json!({
        "type": "synthetic",
        "id": "msg_err_e1",
        "time": { "created": 900.0 },
        "text": "provider login failed",
        "description": "turn failed",
        "metadata": { "source": "turn-failed" }
    }))?;
    load_messages(&mut state, "ses_1", vec![fail]);
    let failed: Vec<_> = state
        .transcript
        .blocks("ses_1", false)
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Failed { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(failed, ["provider login failed"]);
    Ok(())
}
