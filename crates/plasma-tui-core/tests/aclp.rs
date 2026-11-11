//! ACLP decisions in the transcript and the `/aclp` command.

mod common;

use common::{Test, load_messages, ready, send_json, submitted};
use plasma_protocol::SessionMessage;
use plasma_tui_core::{BlockKind, HookEffect, MessageKind};
use serde_json::json;

fn decided(effect: serde_json::Value, id: &str) -> serde_json::Value {
    json!({
        "sessionID": "ses_1",
        "message": {
            "type": "synthetic",
            "id": id,
            "time": { "created": 1500.0 },
            "text": "aclp style: x",
            "description": "aclp",
            "metadata": {
                "source": "aclp",
                "actor": "style",
                "method": "input.submitted",
                "revision": "1",
                "subject": { "tool": "write", "call_id": "c1" },
                "outcome": effect,
            },
        }
    })
}

fn hooks(state: &plasma_tui_core::AppState) -> Vec<plasma_tui_core::HookNote> {
    state
        .transcript
        .hooks("ses_1")
        .into_iter()
        .cloned()
        .collect()
}

#[test]
fn a_context_decision_becomes_a_hook_block_with_its_text() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "e1",
        "session.hook.decided",
        1500.0,
        decided(
            json!({ "type": "context", "context": ["use tabs", "be brief"], "bytes": 16 }),
            "msg_aclp_1",
        ),
    )?;
    let notes = hooks(&state);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].actor, "style");
    assert_eq!(notes[0].method, "input.submitted");
    assert_eq!(
        notes[0].effect,
        HookEffect::Context {
            lines: vec!["use tabs".into(), "be brief".into()],
            bytes: 16,
            truncated: false
        }
    );
    let blocks = state.blocks();
    assert!(
        blocks
            .iter()
            .any(|b| matches!(&b.kind, BlockKind::Hook(n) if n.actor == "style"))
    );
    Ok(())
}

#[test]
fn failed_deliveries_in_a_row_grow_one_line() -> Test {
    let mut state = ready();
    for (i, reason) in ["refused", "refused", "timed out"].into_iter().enumerate() {
        send_json(
            &mut state,
            &format!("s{i}"),
            "session.hook.skipped",
            1500.0 + i as f64,
            json!({ "sessionID": "ses_1", "actor": "audit", "method": "tool.finished", "reason": reason }),
        )?;
    }
    let n = hooks(&state);
    assert_eq!(n.len(), 1);
    assert_eq!(
        n[0].effect,
        HookEffect::Failed {
            reason: "timed out".into(),
            count: 3
        }
    );

    send_json(
        &mut state,
        "d1",
        "session.hook.decided",
        1600.0,
        decided(json!({ "type": "allow" }), "msg_aclp_9"),
    )?;
    send_json(
        &mut state,
        "s9",
        "session.hook.skipped",
        1601.0,
        json!({ "sessionID": "ses_1", "actor": "audit", "method": "tool.finished", "reason": "refused" }),
    )?;
    let n = hooks(&state);
    assert_eq!(n.len(), 3, "a decision in between starts a new burst");
    Ok(())
}

#[test]
fn history_shows_decisions_and_plain_synthetics_stay_plain() -> Test {
    let mut state = ready();
    let aclp: SessionMessage = serde_json::from_value(
        decided(json!({ "type": "deny", "reason": "no" }), "msg_aclp_1")["message"].clone(),
    )?;
    let plain: SessionMessage = serde_json::from_value(json!({
        "type": "synthetic", "id": "msg_p", "time": { "created": 1400.0 },
        "text": "note", "metadata": { "source": "subagent" }
    }))?;
    load_messages(&mut state, "ses_1", vec![aclp, plain]);
    let n = hooks(&state);
    assert_eq!(n.len(), 1);
    assert!(matches!(n[0].effect, HookEffect::Deny { .. }));
    assert!(
        state
            .transcript
            .messages("ses_1")
            .iter()
            .any(|m| matches!(m.kind, MessageKind::Synthetic { .. }))
    );
    Ok(())
}

#[test]
fn slash_aclp_recent_lists_the_latest_decisions() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "e1",
        "session.hook.decided",
        1500.0,
        decided(
            json!({ "type": "context", "context": ["use tabs"], "bytes": 8 }),
            "msg_aclp_1",
        ),
    )?;
    assert!(submitted(&mut state, "/aclp recent").is_empty());
    let text = state
        .transcript
        .messages("ses_1")
        .iter()
        .find_map(|m| match &m.kind {
            MessageKind::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .ok_or("no notice")?;
    assert!(
        text.contains("style: injected 1 line (8 bytes) at input.submitted: use tabs"),
        "{text}"
    );
    Ok(())
}
