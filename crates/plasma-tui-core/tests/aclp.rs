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
fn failed_deliveries_of_different_methods_stay_separate_lines() -> Test {
    let mut state = ready();
    for (i, method) in ["tool.finished", "model.finished", "model.finished"]
        .into_iter()
        .enumerate()
    {
        send_json(
            &mut state,
            &format!("m{i}"),
            "session.hook.skipped",
            1500.0 + i as f64,
            json!({ "sessionID": "ses_1", "actor": "audit", "method": method, "reason": "queue full" }),
        )?;
    }
    let n = hooks(&state);
    assert_eq!(n.len(), 2);
    assert_eq!(n[0].method, "tool.finished");
    assert_eq!(
        n[1].effect,
        HookEffect::Failed {
            reason: "queue full".into(),
            count: 2
        }
    );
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

#[test]
fn live_decision_survives_old_messages_without_duplicate_rows() -> Test {
    use common::user_message;
    use plasma_tui_core::{Effect, MESSAGE_WINDOW, Msg, update};

    let mut state = ready();
    let effects = update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".into(),
        },
    );
    let generation = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::FetchMessages { generation, .. } => Some(*generation),
            _ => None,
        })
        .ok_or("missing message fetch")?;
    let decision = decided(json!({"type":"deny", "reason":"blocked"}), "msg_live_hook");
    send_json(
        &mut state,
        "live-hook",
        "session.hook.decided",
        1500.0,
        decision.clone(),
    )?;
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            generation,
            messages: vec![user_message("old", "old", 1000.0)?],
            cursor: Some("older".into()),
        },
    );
    assert_eq!(hooks(&state).len(), 1);
    assert_eq!(state.transcript.cursor("ses_1"), Some("older"));
    let persisted: SessionMessage = serde_json::from_value(decision["message"].clone())?;
    update(&mut state, Msg::LoadOlder);
    update(
        &mut state,
        Msg::OlderMessagesLoaded {
            session_id: "ses_1".into(),
            cursor: None,
            messages: vec![persisted.clone()],
        },
    );
    send_json(
        &mut state,
        "live-hook-again",
        "session.hook.decided",
        1500.0,
        decision,
    )?;
    assert_eq!(hooks(&state).len(), 1);
    assert_eq!(state.transcript.len("ses_1"), 2);
    assert_eq!(state.transcript.cursor("ses_1"), None);
    let mut messages = vec![persisted];
    for i in 0..MESSAGE_WINDOW * 2 {
        messages.push(user_message(&format!("new-{i}"), "new", 2000.0 + i as f64)?);
    }
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            generation,
            messages,
            cursor: None,
        },
    );
    assert_eq!(state.transcript.len("ses_1"), MESSAGE_WINDOW * 2 + 1);
    assert_eq!(hooks(&state).len(), 1);
    update(&mut state, Msg::FollowTranscript);
    assert_eq!(state.transcript.len("ses_1"), MESSAGE_WINDOW);
    assert!(
        hooks(&state).is_empty(),
        "hook rows obey the same window as history"
    );
    assert_eq!(
        state
            .transcript
            .messages("ses_1")
            .first()
            .map(|message| message.id.as_str()),
        Some("new-200")
    );
    Ok(())
}

#[test]
fn a_fresh_fetch_dispatched_after_the_decision_may_omit_it() -> Test {
    use common::user_message;
    use plasma_tui_core::{Effect, Msg, update};

    let mut state = ready();
    let fetch = |state: &mut plasma_tui_core::AppState| {
        update(
            state,
            Msg::SelectSession {
                session_id: "ses_1".into(),
            },
        )
        .iter()
        .find_map(|effect| match effect {
            Effect::FetchMessages { generation, .. } => Some(*generation),
            _ => None,
        })
    };
    let stale = fetch(&mut state).ok_or("missing message fetch")?;
    send_json(
        &mut state,
        "live-hook",
        "session.hook.decided",
        1500.0,
        decided(json!({"type":"deny", "reason":"blocked"}), "msg_live_hook"),
    )?;
    let fresh = fetch(&mut state).ok_or("missing second fetch")?;
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            generation: fresh,
            messages: vec![user_message("old", "old", 1000.0)?],
            cursor: None,
        },
    );
    assert!(
        hooks(&state).is_empty(),
        "a snapshot read after the decision is authoritative and may drop it"
    );
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            generation: stale,
            messages: vec![user_message("older", "older", 900.0)?],
            cursor: None,
        },
    );
    assert_eq!(
        state
            .transcript
            .messages("ses_1")
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        ["old"],
        "a superseded read is ignored"
    );
    Ok(())
}

#[test]
fn live_and_history_decode_every_decision_alike() -> Test {
    let outcomes = [
        json!({ "type": "deny", "reason": "blocked" }),
        json!({ "type": "allow" }),
        json!({ "type": "rewrite", "before": {"path": "a"}, "arguments": {"path": "b"} }),
        json!({ "type": "context", "context": ["use tabs", "be brief"], "bytes": 16, "truncated": true }),
    ];
    for (i, outcome) in outcomes.into_iter().enumerate() {
        let decision = decided(outcome, &format!("msg_aclp_{i}"));
        let mut live = ready();
        send_json(
            &mut live,
            "live",
            "session.hook.decided",
            1500.0,
            decision.clone(),
        )?;
        let mut history = ready();
        load_messages(
            &mut history,
            "ses_1",
            vec![serde_json::from_value(decision["message"].clone())?],
        );
        assert_eq!(hooks(&live).len(), 1, "{decision}");
        assert_eq!(hooks(&live), hooks(&history), "{decision}");
        assert_eq!(
            format!("{:?}", live.blocks()),
            format!("{:?}", history.blocks()),
            "{decision}"
        );
    }
    Ok(())
}

#[test]
fn slash_aclp_recent_says_older_history_is_not_loaded() -> Test {
    use common::user_message;
    use plasma_tui_core::{Effect, Msg, update};

    let mut state = ready();
    let effects = update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".into(),
        },
    );
    let generation = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::FetchMessages { generation, .. } => Some(*generation),
            _ => None,
        })
        .ok_or("missing message fetch")?;
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            generation,
            messages: vec![user_message("new", "new", 2000.0)?],
            cursor: Some("older".into()),
        },
    );
    submitted(&mut state, "/aclp recent");
    let text = state
        .transcript
        .messages("ses_1")
        .iter()
        .find_map(|m| match &m.kind {
            MessageKind::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .ok_or("no notice")?;
    assert!(!text.contains("in this session"), "{text}");
    assert!(
        text.contains("no ACLP decisions in the loaded messages"),
        "{text}"
    );
    assert!(text.contains("older messages are not loaded"), "{text}");
    Ok(())
}

#[test]
fn slash_aclp_recent_counts_decisions_past_its_limit_and_flags_a_kernel_cut() -> Test {
    let mut state = ready();
    for i in 0..14 {
        let mut effect = json!({ "type": "context", "context": [format!("rule {i}")], "bytes": 6 });
        if i == 13 {
            effect["truncated"] = json!(true);
            effect["offered_bytes"] = json!(99_999);
        }
        send_json(
            &mut state,
            &format!("e{i}"),
            "session.hook.decided",
            1500.0 + f64::from(i),
            decided(effect, &format!("msg_aclp_{i}")),
        )?;
    }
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
        text.contains("2 older loaded decisions not shown (latest 12 only)"),
        "{text}"
    );
    assert!(
        text.contains("rule 13 [the kernel cut the rest; it was never sent]"),
        "{text}"
    );
    assert!(!text.contains("rule 12 ["), "{text}");
    Ok(())
}
