//! ACLP decisions in the transcript and the `/aclp` command.

mod common;

use common::{Test, load_messages, ready, send_json, submitted};
use plasma_protocol::{AclpInfo, SessionMessage};
use plasma_tui_core::{BlockKind, Effect, HookEffect, MessageKind, Msg, Overlay, update};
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
fn rewrite_and_deny_keep_their_arguments_and_reason() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "e1",
        "session.hook.decided",
        1500.0,
        decided(
            json!({ "type": "rewrite", "arguments": {"path": "safe"}, "before": {"path": "a"} }),
            "msg_aclp_1",
        ),
    )?;
    send_json(
        &mut state,
        "e2",
        "session.hook.decided",
        1501.0,
        decided(
            json!({ "type": "deny", "reason": "blocked by policy" }),
            "msg_aclp_2",
        ),
    )?;
    let n = hooks(&state);
    assert_eq!(
        n[0].effect,
        HookEffect::Rewrite {
            tool: Some("write".into()),
            before: Some(r#"{"path":"a"}"#.into()),
            after: r#"{"path":"safe"}"#.into()
        }
    );
    assert_eq!(
        n[1].effect,
        HookEffect::Deny {
            reason: "blocked by policy".into()
        }
    );
    Ok(())
}

#[test]
fn the_same_decision_arriving_twice_shows_once() -> Test {
    let mut state = ready();
    for id in ["e1", "e2"] {
        send_json(
            &mut state,
            id,
            "session.hook.decided",
            1500.0,
            decided(json!({ "type": "allow" }), "msg_aclp_1"),
        )?;
    }
    assert_eq!(hooks(&state).len(), 1);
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
fn a_decision_for_a_session_we_do_not_show_is_ignored() -> Test {
    let mut state = ready();
    let mut data = decided(json!({ "type": "allow" }), "msg_aclp_1");
    data["sessionID"] = json!("ses_elsewhere");
    send_json(&mut state, "e1", "session.hook.decided", 1500.0, data)?;
    assert!(hooks(&state).is_empty());
    assert!(!state.transcript.has_session("ses_elsewhere"));
    Ok(())
}

fn server(
    name: &str,
    state: &str,
    stats: Option<serde_json::Value>,
) -> Result<AclpInfo, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(json!({
        "name": name, "url": "http://127.0.0.1:1/x", "events": ["input.submitted"],
        "delivery": "request", "state": state, "file": "/p/.plasma/config.toml",
        "stats": stats,
    }))?)
}

#[test]
fn slash_aclp_opens_the_list_and_enter_toggles() -> Test {
    let mut state = ready();
    let effects = submitted(&mut state, "/aclp");
    assert!(effects.contains(&Effect::FetchAclp), "{effects:?}");
    assert!(state.overlays.surface(Overlay::Aclp).is_some());

    update(
        &mut state,
        Msg::AclpLoaded(vec![
            server(
                "style",
                "enabled",
                Some(json!({
                    "allows": 0, "denies": 1, "contexts": 2, "rewrites": 0,
                    "delivered": 0, "failures": 1, "timeouts": 0, "lastMs": 12, "last": "context"
                })),
            )?,
            server("audit", "disabled", None)?,
        ]),
    );
    let surface = state.overlays.surface(Overlay::Aclp).ok_or("no surface")?;
    let rows = plasma_tui_core::surface_rows(&state, surface);
    let plasma_tui_core::Rows::Items(rows) = rows else {
        return Err("no rows".into());
    };
    assert_eq!(rows.len(), 2);
    let first = format!("{:?}", rows[0]);
    assert!(
        first.contains("1 denied") && first.contains("2 injected") && first.contains("last 12 ms"),
        "{first}"
    );
    Ok(())
}

#[test]
fn slash_aclp_verbs_send_their_effects() -> Test {
    let mut state = ready();
    assert_eq!(
        submitted(&mut state, "/aclp disable style"),
        vec![Effect::SetAclp {
            name: "style".into(),
            enabled: false
        }]
    );
    assert_eq!(
        submitted(&mut state, "/aclp enable style"),
        vec![Effect::SetAclp {
            name: "style".into(),
            enabled: true
        }]
    );
    assert_eq!(
        submitted(&mut state, "/aclp test style"),
        vec![Effect::TestAclp {
            name: "style".into()
        }]
    );
    assert!(submitted(&mut state, "/aclp enable").is_empty());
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
