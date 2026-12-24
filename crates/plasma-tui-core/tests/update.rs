mod common;

use common::{
    Test, admitted_item, assistant_message, event, load_messages, ready, send, send_json,
    submitted, user_message,
};
use plasma_protocol::{CompactionState, SessionMessage};
use plasma_tui_core::{BlockKind, Effect, Msg, update};

fn start_assistant(state: &mut plasma_tui_core::AppState) -> Test {
    send_json(
        state,
        "evt_step",
        "session.step.started",
        1000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "agent": "build",
            "model": { "id": "m", "providerID": "p" },
            "started": 1000.0
        }),
    )?;
    Ok(())
}

fn tool(state: &mut plasma_tui_core::AppState, suffix: &str, name: &str, created: f64) -> Test {
    let id = format!("call_{suffix}");
    send_json(
        state,
        &format!("evt_{suffix}_started"),
        "session.tool.input.started",
        created,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": id,
            "name": name
        }),
    )?;
    send_json(
        state,
        &format!("evt_{suffix}_called"),
        "session.tool.called",
        created + 1.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": id,
            "input": {},
            "executed": true
        }),
    )?;
    send_json(
        state,
        &format!("evt_{suffix}_finished"),
        "session.tool.success",
        created + 2.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": id,
            "content": [{ "type": "text", "text": "ok" }],
            "executed": true
        }),
    )?;
    Ok(())
}

fn begin_text(state: &mut plasma_tui_core::AppState, suffix: &str, created: f64) -> Test {
    send_json(
        state,
        &format!("evt_{suffix}_started"),
        "session.text.started",
        created,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0
        }),
    )?;
    Ok(())
}

fn consumed(state: &mut plasma_tui_core::AppState, session_id: &str, id: &str) -> Test {
    let receipt = serde_json::from_value(serde_json::json!({
        "sessionID": session_id, "requestID": id, "messageID": id,
        "intent": "steer", "state": "consumed", "revision": 3,
        "firstStepID": "step_1", "turnID": "turn_1"
    }))?;
    common::send_receipt(state, &receipt);
    Ok(())
}

#[test]
fn events_of_an_unopened_session_keep_no_transcript() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_other_step",
        "session.step.started",
        1000.0,
        serde_json::json!({
            "sessionID": "ses_other",
            "assistantMessageID": "msg_o",
            "agent": "build",
            "model": { "id": "m", "providerID": "p" },
            "started": 1000.0
        }),
    )?;
    send_json(
        &mut state,
        "evt_other_enqueued",
        "session.inbox.enqueued",
        1001.0,
        serde_json::json!({
            "sessionID": "ses_other",
            "inboxID": "inb_o",
            "item": { "type": "user", "payload": { "text": "hi" } }
        }),
    )?;
    send_json(
        &mut state,
        "evt_other_delivered",
        "session.inbox.delivered",
        1002.0,
        serde_json::json!({ "sessionID": "ses_other", "inboxID": "inb_o" }),
    )?;
    assert!(!state.transcript.has_session("ses_other"));
    start_assistant(&mut state)?;
    assert_eq!(state.transcript.len("ses_1"), 1);

    for session_id in ["ses_other", "ses_third"] {
        update(
            &mut state,
            Msg::SelectSession {
                session_id: session_id.to_string(),
            },
        );
    }
    assert!(
        !state.transcript.has_session("ses_1"),
        "a session two switches back drops its transcript"
    );
    assert!(state.transcript.has_session("ses_other"));
    assert!(state.transcript.has_session("ses_third"));
    Ok(())
}

#[test]
fn duplicate_events_are_idempotent() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    begin_text(&mut state, "text", 1001.0)?;
    let delta = event(
        "evt_delta",
        "session.text.delta",
        1002.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0,
            "delta": "Hello"
        }),
    )?;
    send(&mut state, delta.clone());
    send(&mut state, delta);
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 1);
    assert!(matches!(&blocks[0].kind, BlockKind::Text { text, .. } if text == "Hello"));
    Ok(())
}

#[test]
fn history_refresh_preserves_streaming_text_and_reasoning() -> Test {
    for content in [
        None,
        Some(serde_json::json!([])),
        Some(serde_json::json!([
            { "type": "text", "text": "Hel" },
            { "type": "reasoning", "text": "Check" }
        ])),
        Some(serde_json::json!([
            { "type": "text", "text": "Hello world" },
            { "type": "reasoning", "text": "Checking the code" }
        ])),
    ] {
        let mut state = ready();
        start_assistant(&mut state)?;
        begin_text(&mut state, "text", 1001.0)?;
        for (index, kind) in ["text", "reasoning"].iter().enumerate() {
            if *kind == "reasoning" {
                send_json(
                    &mut state,
                    "evt_reasoning_started",
                    "session.reasoning.started",
                    1001.0,
                    serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0 }),
                )?;
            }
            send_json(
                &mut state,
                &format!("evt_prefix_{index}"),
                &format!("session.{kind}.delta"),
                1002.0,
                serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0,
                    "delta": if *kind == "text" { "Hello" } else { "Checking" } }),
            )?;
        }
        let messages = match content {
            Some(content) => vec![serde_json::from_value(serde_json::json!({
                "id": "msg_a", "time": { "created": 1000.0 }, "type": "assistant",
                "agent": "build", "model": { "id": "m", "providerID": "p" }, "content": content
            }))?],
            None => Vec::new(),
        };
        load_messages(&mut state, "ses_1", messages);
        let blocks = state.blocks();
        assert_eq!(blocks.len(), 2);
        assert!(matches!(&blocks[0].kind, BlockKind::Text { text, .. } if text == "Hello"));
        assert!(matches!(&blocks[1].kind, BlockKind::Reasoning { text, .. } if text == "Checking"));
        for (index, kind) in ["text", "reasoning"].iter().enumerate() {
            send_json(
                &mut state,
                &format!("evt_suffix_{index}"),
                &format!("session.{kind}.delta"),
                1003.0,
                serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0,
                    "delta": if *kind == "text" { " world" } else { " the code" } }),
            )?;
        }
        let blocks = state.blocks();
        assert!(blocks.iter().any(
            |block| matches!(&block.kind, BlockKind::Text { text, .. } if text == "Hello world")
        ));
        assert!(blocks.iter().any(|block| matches!(&block.kind, BlockKind::Reasoning { text, .. } if text == "Checking the code")));
        let completed = serde_json::from_value(serde_json::json!({
            "id": "msg_a", "time": { "created": 1000.0, "completed": 1004.0 }, "type": "assistant",
            "agent": "build", "model": { "id": "m", "providerID": "p" },
            "content": [{ "type": "text", "text": "Final answer" }], "finish": "stop"
        }))?;
        load_messages(&mut state, "ses_1", vec![completed]);
        assert!(state.blocks().iter().any(
            |block| matches!(&block.kind, BlockKind::Text { text, .. } if text == "Final answer")
        ));
    }
    Ok(())
}

#[test]
fn reasoning_end_updates_history_with_a_sparse_ordinal() -> Test {
    use plasma_tui_core::{AppState, AssistantPart, MessageKind};
    use serde_json::json;

    let mut state = ready();
    let snapshot = serde_json::from_value(json!({
        "id": "msg_a", "time": { "created": 1000.0 }, "type": "assistant",
        "agent": "build", "model": { "id": "m", "providerID": "p" },
        "content": [{ "type": "reasoning", "ordinal": 1, "text": "B" }]
    }))?;
    load_messages(&mut state, "ses_1", vec![snapshot]);

    let assert_reasoning = |state: &AppState, expected: &str, completed: Option<f64>| -> Test {
        let message = state
            .transcript
            .messages("ses_1")
            .iter()
            .find(|message| message.id == "msg_a")
            .ok_or("missing assistant")?;
        let MessageKind::Assistant(assistant) = &message.kind else {
            return Err("expected assistant".into());
        };
        let [AssistantPart::Reasoning(reasoning)] = assistant.content.as_slice() else {
            return Err("expected exactly one reasoning part".into());
        };
        assert_eq!(reasoning.ordinal, 1);
        assert_eq!(reasoning.text, expected);
        assert_eq!(reasoning.completed, completed);

        let blocks = state.blocks();
        assert_eq!(blocks.len(), 1);
        assert!(matches!(
            &blocks[0].kind,
            BlockKind::Reasoning { text, streaming }
                if text == expected && *streaming == completed.is_none()
        ));
        Ok(())
    };
    assert_reasoning(&state, "B", None)?;
    let block_id = state.blocks()[0].id.clone();

    send_json(
        &mut state,
        "evt_reasoning_ended",
        "session.reasoning.ended",
        1002.0,
        json!({
            "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 1,
            "text": "B complete"
        }),
    )?;

    assert_reasoning(&state, "B complete", Some(1002.0))?;
    assert_eq!(state.blocks()[0].id, block_id);

    for (id, ordinal) in [("evt_clear_absent", 0), ("evt_clear_present", 1)] {
        send_json(
            &mut state,
            id,
            "session.reasoning.ended",
            1003.0,
            json!({
                "sessionID": "ses_1", "assistantMessageID": "msg_a",
                "ordinal": ordinal, "text": ""
            }),
        )?;
        if ordinal == 0 {
            assert_reasoning(&state, "B complete", Some(1002.0))?;
        } else {
            assert!(!state.blocks().iter().any(|block| matches!(
                &block.kind,
                BlockKind::Reasoning { text, .. } if text == "B complete"
            )));
        }
    }
    Ok(())
}

#[test]
fn history_marking_a_hidden_part_matches_the_live_clear() -> Test {
    use serde_json::json;

    let open = || -> Result<plasma_tui_core::AppState, Box<dyn std::error::Error>> {
        let mut state = ready();
        start_assistant(&mut state)?;
        for (id, ordinal, delta) in [("a", 0, "private A"), ("b", 1, "visible B")] {
            send_json(
                &mut state,
                &format!("evt_{id}_started"),
                "session.reasoning.started",
                1001.0,
                json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": ordinal }),
            )?;
            send_json(
                &mut state,
                &format!("evt_{id}"),
                "session.reasoning.delta",
                1001.0,
                json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a",
                    "ordinal": ordinal, "delta": delta }),
            )?;
        }
        Ok(state)
    };
    let shown = |state: &plasma_tui_core::AppState| -> Vec<String> {
        state
            .blocks()
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Reasoning { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    };

    let mut live = open()?;
    send_json(
        &mut live,
        "evt_clear",
        "session.reasoning.ended",
        1002.0,
        json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0, "text": "" }),
    )?;

    let mut rebuilt = open()?;
    let snapshot = serde_json::from_value(json!({
        "id": "msg_a", "time": { "created": 1000.0 }, "type": "assistant",
        "agent": "build", "model": { "id": "m", "providerID": "p" },
        "content": [
            { "type": "reasoning", "text": "", "ordinal": 0, "hidden": true },
            { "type": "reasoning", "text": "visible B", "ordinal": 1 }
        ]
    }))?;
    load_messages(&mut rebuilt, "ses_1", vec![snapshot]);

    assert_eq!(shown(&live), ["visible B"]);
    assert_eq!(shown(&rebuilt), shown(&live));
    Ok(())
}

#[test]
fn history_refresh_merges_persisted_tools_with_live_text() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    begin_text(&mut state, "text", 1001.0)?;
    send_json(
        &mut state,
        "evt_delta",
        "session.text.delta",
        1002.0,
        serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0,
            "delta": "Hello" }),
    )?;
    send_json(
        &mut state,
        "evt_tool_started",
        "session.tool.input.started",
        1003.0,
        serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a",
            "id": "call_read", "name": "read" }),
    )?;
    let snapshot = serde_json::from_value(serde_json::json!({
        "id": "msg_a", "time": { "created": 1000.0 }, "type": "assistant",
        "agent": "build", "model": { "id": "m", "providerID": "p" },
        "content": [
            { "type": "tool", "id": "call_read", "name": "read", "executed": true,
                "state": { "status": "completed", "input": { "path": "file.rs" },
                    "content": [{ "type": "text", "text": "file contents" }] },
                "time": { "created": 1003.0, "completed": 1004.0 } },
            { "type": "reasoning", "text": "Persisted reasoning" }
        ]
    }))?;
    load_messages(&mut state, "ses_1", vec![snapshot]);
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 3);
    assert!(matches!(&blocks[0].kind, BlockKind::Text { text, .. } if text == "Hello"));
    let BlockKind::ToolRun(run) = &blocks[1].kind else {
        return Err("expected the refreshed tool".into());
    };
    assert_eq!(run.count(), 1);
    assert_eq!(run.calls[0].status, plasma_tui_core::ToolStatus::Completed);
    assert_eq!(run.calls[0].detail.as_deref(), Some("file.rs"));
    assert_eq!(run.calls[0].output.as_deref(), Some("file contents"));
    assert!(
        matches!(&blocks[2].kind, BlockKind::Reasoning { text, .. } if text == "Persisted reasoning")
    );
    Ok(())
}

#[test]
fn history_refresh_accepts_finish_without_completion_time() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    begin_text(&mut state, "text", 1001.0)?;
    let finished = serde_json::from_value(serde_json::json!({
        "id": "msg_a", "time": { "created": 1000.0 }, "type": "assistant",
        "agent": "build", "model": { "id": "m", "providerID": "p" },
        "content": [{ "type": "text", "text": "Final answer" }], "finish": "stop"
    }))?;
    load_messages(&mut state, "ses_1", vec![finished]);
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 1);
    assert!(matches!(&blocks[0].kind, BlockKind::Text { text, .. } if text == "Final answer"));
    load_messages(&mut state, "ses_1", Vec::new());
    assert_eq!(state.transcript.len("ses_1"), 0);
    Ok(())
}

#[test]
fn adjacent_reads_collapse_and_text_breaks_the_run() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    for index in 0..5 {
        tool(
            &mut state,
            &format!("read_{index}"),
            "read",
            1100.0 + index as f64,
        )?;
    }
    begin_text(&mut state, "text", 1200.0)?;
    tool(&mut state, "write", "write", 1300.0)?;
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 3);
    let BlockKind::ToolRun(first) = &blocks[0].kind else {
        return Err("expected the read run first".into());
    };
    assert_eq!(first.count(), 5);
    assert_eq!(first.kinds(), vec!["read"]);
    assert!(matches!(&blocks[1].kind, BlockKind::Text { .. }));
    let BlockKind::ToolRun(second) = &blocks[2].kind else {
        return Err("expected the write run last".into());
    };
    assert_eq!(second.count(), 1);
    assert_eq!(second.kinds(), vec!["write"]);
    Ok(())
}

#[test]
fn a_long_session_is_never_trimmed() -> Test {
    let messages: Vec<SessionMessage> = (0..1_500)
        .map(|index| user_message(&format!("msg_{index}"), "hello", index as f64))
        .collect::<Result<_, _>>()?;
    let mut state = ready();
    load_messages(&mut state, "ses_1", messages);
    assert_eq!(state.transcript.len("ses_1"), 1_500);
    assert_eq!(state.transcript.messages("ses_1")[0].id, "msg_0");
    Ok(())
}

#[test]
fn older_pages_load_twenty_messages_at_a_time() -> Test {
    let current: Vec<SessionMessage> = (0..25)
        .map(|index| user_message(&format!("msg_{index}"), "hello", index as f64))
        .collect::<Result<_, _>>()?;
    let mut state = ready();
    let generation = state.message_fetches.get("ses_1").copied().unwrap_or(0);
    update(
        &mut state,
        Msg::MessagesLoaded {
            generation,
            session_id: "ses_1".to_string(),
            messages: current,
            cursor: Some("cursor_2".to_string()),
        },
    );
    assert_eq!(state.transcript.cursor("ses_1"), Some("cursor_2"));
    let effects = update(&mut state, Msg::LoadOlder);
    assert_eq!(
        effects,
        vec![Effect::FetchMessages {
            generation: 0,
            session_id: "ses_1".to_string(),
            limit: 20,
            cursor: Some("cursor_2".to_string())
        }]
    );

    let older: Vec<SessionMessage> = (0..20)
        .map(|index| user_message(&format!("old_{index}"), "hello", index as f64))
        .collect::<Result<_, _>>()?;
    update(
        &mut state,
        Msg::OlderMessagesLoaded {
            session_id: "ses_1".to_string(),
            messages: older,
            cursor: None,
        },
    );
    assert_eq!(state.transcript.len("ses_1"), 45);
    assert_eq!(state.transcript.messages("ses_1")[0].id, "old_0");
    assert_eq!(state.transcript.cursor("ses_1"), None);
    Ok(())
}

#[test]
fn rejection_preserves_text_and_offers_retry() -> Test {
    let mut state = ready();
    let effects = submitted(&mut state, "Please fix the test");
    assert!(matches!(
        effects.as_slice(),
        [Effect::AdmitPrompt { text, .. }] if text == "Please fix the test"
    ));
    assert!(state.composer.draft().is_empty());
    update(
        &mut state,
        Msg::PromptRejected {
            client_id: "local-1".to_string(),
            reason: "server unreachable".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "Please fix the test");
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 1);
    let BlockKind::Rejected {
        text,
        reason,
        retry_id,
    } = &blocks[0].kind
    else {
        return Err("expected a rejection line".into());
    };
    assert_eq!(text, "Please fix the test");
    assert_eq!(reason, "server unreachable");
    let retry_id = retry_id.clone();

    let effects = update(
        &mut state,
        Msg::RetryPrompt {
            rejection_id: retry_id,
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::AdmitPrompt { text, .. }] if text == "Please fix the test"
    ));
    assert_eq!(state.composer.pending().count(), 1);
    assert!(state.composer.draft().is_empty());
    assert!(state.pending_prompts().is_empty());
    assert_eq!(state.blocks().len(), 1);
    Ok(())
}

#[test]
fn emission_is_the_whole_session() -> Test {
    let mut messages: Vec<SessionMessage> = (0..100)
        .map(|index| assistant_message(&format!("msg_a_{index}"), index as f64, "a"))
        .collect::<Result<_, _>>()?;
    messages.push(user_message("msg_user", "latest turn", 100.0)?);
    messages.extend(
        (0..80)
            .map(|index| assistant_message(&format!("msg_b_{index}"), 101.0 + index as f64, "b"))
            .collect::<Result<Vec<_>, _>>()?,
    );
    let mut state = ready();
    load_messages(&mut state, "ses_1", messages);
    let emission = state.emission().ok_or("missing emission")?;
    assert_eq!(emission.blocks.len(), 181);
    Ok(())
}

#[test]
fn events_for_an_unknown_message_do_not_create_a_phantom_turn() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_stale_delta",
        "session.text.delta",
        1100.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_stale",
            "ordinal": 0,
            "delta": "late"
        }),
    )?;
    assert!(state.transcript.is_empty("ses_1"));
    assert!(state.blocks().is_empty());
    Ok(())
}

#[test]
fn session_status_marks_a_running_turn() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_busy",
        "session.status",
        1000.0,
        serde_json::json!({ "sessionID": "ses_1", "status": { "type": "busy" } }),
    )?;
    assert!(state.sessions.is_running("ses_1"));
    update(&mut state, Msg::Tick { now: 1001.0 });
    send_json(
        &mut state,
        "evt_retry",
        "session.status",
        1001.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "status": { "type": "retry", "attempt": 8, "of": 8, "message": "limited", "next": 4501, "wait": 3500 }
        }),
    )?;
    assert!(state.sessions.is_running("ses_1"));
    assert_eq!(
        state.retry_notice.as_ref().map(|(_, n, _)| n.text.as_str()),
        Some("retrying in 4s · attempt 8 of 8: limited")
    );
    assert!(state.notice.is_none());
    send_json(
        &mut state,
        "evt_resumed",
        "session.status",
        1002.0,
        serde_json::json!({ "sessionID": "ses_1", "status": { "type": "busy" } }),
    )?;
    assert!(state.retry_notice().is_none());
    assert!(state.sessions.is_running("ses_1"));
    send_json(
        &mut state,
        "evt_idle",
        "session.status",
        1003.0,
        serde_json::json!({ "sessionID": "ses_1", "status": { "type": "idle" } }),
    )?;
    assert!(!state.sessions.is_running("ses_1"));
    assert!(state.notice.is_none());
    Ok(())
}

#[test]
fn the_retry_notice_counts_down_to_the_next_attempt() -> Test {
    let reason = "provider returned HTTP 503 Service Unavailable with a long explanation";
    let notice =
        |state: &plasma_tui_core::AppState| state.retry_notice().map(|notice| notice.text.clone());
    for next in [10_000, 1_000_000] {
        let mut state = ready();
        update(&mut state, Msg::Tick { now: 1000.0 });
        send_json(
            &mut state,
            "evt_retry",
            "session.status",
            1000.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "status": { "type": "retry", "attempt": 2, "of": 8, "message": reason, "next": next, "wait": 9000 }
            }),
        )?;
        let tail = format!(" · attempt 2 of 8: {reason}");
        assert_eq!(notice(&state), Some(format!("retrying in 9s{tail}")));
        update(&mut state, Msg::Tick { now: 4500.0 });
        assert_eq!(notice(&state), Some(format!("retrying in 6s{tail}")));
        update(&mut state, Msg::Tick { now: 9999.0 });
        assert_eq!(notice(&state), Some(format!("retrying in 1s{tail}")));
        update(&mut state, Msg::Tick { now: 10_000.0 });
        assert_eq!(notice(&state), Some(format!("retrying{tail}")));
        assert!(state.retry_notice().is_some_and(|notice| notice.error));
    }
    Ok(())
}

fn retrying(state: &mut plasma_tui_core::AppState, session: &str, id: &str) -> Test {
    send_json(
        state,
        id,
        "session.status",
        1100.0,
        serde_json::json!({
            "sessionID": session,
            "status": { "type": "retry", "messageID": "msg_retry", "message": "rate limited" }
        }),
    )?;
    Ok(())
}

#[test]
fn an_informational_notice_expires_and_an_error_stays() -> Test {
    for (error, kept) in [(false, false), (true, true)] {
        let mut state = ready();
        update(
            &mut state,
            Msg::Notice {
                text: "copied".into(),
                error,
            },
        );
        update(&mut state, Msg::Tick { now: 1000.0 });
        update(&mut state, Msg::Tick { now: 3999.0 });
        assert!(state.notice.is_some());
        update(&mut state, Msg::Tick { now: 4000.0 });
        assert_eq!(state.notice.is_some(), kept, "error: {error}");
    }

    let mut state = ready();
    for (now, text) in [(1000.0, "copied"), (3000.0, "copied again")] {
        update(
            &mut state,
            Msg::Notice {
                text: text.into(),
                error: false,
            },
        );
        update(&mut state, Msg::Tick { now });
    }
    update(&mut state, Msg::Tick { now: 4000.0 });
    assert_eq!(
        state.notice.as_ref().map(|n| n.text.as_str()),
        Some("copied again")
    );
    update(&mut state, Msg::Tick { now: 6000.0 });
    assert!(state.notice.is_none());
    Ok(())
}

#[test]
fn a_retry_clears_when_the_step_recovers_or_the_turn_ends() -> Test {
    for (kind, data) in [
        (
            "session.status",
            serde_json::json!({ "sessionID": "ses_1", "status": { "type": "busy" } }),
        ),
        (
            "session.step.streamed",
            serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_retry" }),
        ),
        (
            "session.step.ended",
            serde_json::json!({
                "sessionID": "ses_1", "assistantMessageID": "msg_retry",
                "finish": "stop", "cost": 0.0,
                "tokens": { "input": 1.0, "output": 1.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } }
            }),
        ),
        (
            "session.execution.succeeded",
            serde_json::json!({ "sessionID": "ses_1" }),
        ),
        (
            "session.execution.failed",
            serde_json::json!({ "sessionID": "ses_1", "error": "gave up" }),
        ),
        (
            "session.execution.interrupted",
            serde_json::json!({ "sessionID": "ses_1" }),
        ),
        ("session.idle", serde_json::json!({ "sessionID": "ses_1" })),
    ] {
        let mut state = ready();
        retrying(&mut state, "ses_1", "evt_retry")?;
        update(
            &mut state,
            Msg::Notice {
                text: "copied".into(),
                error: false,
            },
        );
        assert_eq!(
            state
                .retry_notice
                .as_ref()
                .map(|(_, n, _)| (n.text.as_str(), n.error)),
            Some(("retrying: rate limited", true))
        );
        send_json(&mut state, "evt_resolved", kind, 1300.0, data)?;
        assert!(state.retry_notice.is_none(), "{kind}");
        assert_eq!(
            state.notice.as_ref().map(|n| n.text.as_str()),
            Some("copied"),
            "{kind}"
        );
    }
    Ok(())
}

#[test]
fn retry_feedback_respects_session_and_step_and_preserves_terminal_errors() -> Test {
    let mut state = ready();
    retrying(&mut state, "ses_1", "evt_retry")?;
    for (id, session, message) in [
        ("evt_other_session", "ses_2", "msg_retry"),
        ("evt_other_step", "ses_1", "msg_other"),
    ] {
        send_json(
            &mut state,
            id,
            "session.step.streamed",
            1200.0,
            serde_json::json!({
                "sessionID": session, "assistantMessageID": message
            }),
        )?;
        assert!(state.retry_notice.is_some());
    }
    update(
        &mut state,
        Msg::Notice {
            text: "terminal write failed".into(),
            error: true,
        },
    );
    send_json(
        &mut state,
        "evt_terminal",
        "session.execution.failed",
        1300.0,
        serde_json::json!({
            "sessionID": "ses_1", "error": "provider rejected the request"
        }),
    )?;
    update(&mut state, Msg::Tick { now: 6000.0 });
    assert!(state.retry_notice.is_none());
    assert_eq!(
        state.notice.as_ref().map(|n| n.text.as_str()),
        Some("terminal write failed")
    );
    assert!(format!("{:?}", state.blocks()).contains("provider rejected the request"));

    retrying(&mut state, "ses_1", "evt_retry_again")?;
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".into(),
        },
    );
    assert!(state.retry_notice.is_none());
    retrying(&mut state, "ses_1", "evt_retry_in_background")?;
    assert!(state.retry_notice.is_none());
    Ok(())
}

#[test]
fn manual_retry_feedback_expires_without_a_transcript_notice() {
    let mut state = ready();
    update(&mut state, Msg::Tick { now: 1000.0 });
    update(
        &mut state,
        Msg::RetryFinished {
            session_id: "ses_1".into(),
            result: Ok(false),
        },
    );
    assert_eq!(
        state.retry_notice().map(|notice| notice.text.as_str()),
        Some("nothing to retry: the turn did not fail")
    );
    assert!(state.notice.is_none());
    update(&mut state, Msg::Tick { now: 5000.0 });
    assert!(state.retry_notice().is_none());
}

#[test]
fn a_failed_action_is_reported_in_its_own_session() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(common::session_info(
            "ses_1", None, "Refactor", 1000.0, 0.0,
        )?)),
    );
    assert!(
        submitted(&mut state, "/compact").contains(&Effect::Compact {
            session_id: "ses_1".to_string(),
        })
    );
    let select = |state: &mut plasma_tui_core::AppState, id: &str| {
        update(
            state,
            Msg::SelectSession {
                session_id: id.to_string(),
            },
        )
    };
    let shown = |state: &plasma_tui_core::AppState, id: &str| {
        format!("{:?}", state.transcript.messages(id)).contains("failed: queue is full")
    };
    let notice =
        |state: &plasma_tui_core::AppState| state.notice.as_ref().map(|notice| notice.text.clone());
    select(&mut state, "ses_2");
    update(
        &mut state,
        Msg::ActionFailed {
            session_id: Some("ses_1".to_string()),
            message: "queue is full".to_string(),
        },
    );
    assert_eq!(
        notice(&state).as_deref(),
        Some("failed in Refactor: queue is full")
    );
    assert!(!shown(&state, "ses_2"));
    select(&mut state, "ses_1");
    load_messages(
        &mut state,
        "ses_1",
        vec![user_message("msg_u", "hi", 900.0)?],
    );
    assert!(shown(&state, "ses_1"));

    let before = state.transcript.len("ses_1");
    let effects = update(
        &mut state,
        Msg::ActionFailed {
            session_id: None,
            message: "no such server".to_string(),
        },
    );
    assert_eq!(effects, Vec::new());
    assert_eq!(notice(&state).as_deref(), Some("failed: no such server"));
    assert_eq!(state.transcript.len("ses_1"), before);
    Ok(())
}

fn fresh() -> plasma_tui_core::AppState {
    let mut state = plasma_tui_core::AppState::default();
    common::connect(&mut state);
    update(&mut state, Msg::Tick { now: 1000.0 });
    state
}

#[test]
fn a_first_prompt_without_a_session_creates_one() -> Test {
    let mut state = fresh();
    let effects = submitted(&mut state, "  Start the refactor  ");
    assert_eq!(
        effects,
        vec![Effect::CreateSession {
            text: "Start the refactor".to_string(),
            agent: None,
            model: None,
        }]
    );
    assert!(state.composer.draft().is_empty());
    assert!(state.creating.is_some());
    Ok(())
}

#[test]
fn a_repeated_submit_while_a_create_is_in_flight_creates_nothing() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    assert!(update(&mut state, Msg::SubmitPrompt).is_empty());
    assert!(submitted(&mut state, "Another prompt").is_empty());
    assert_eq!(state.composer.draft(), "Another prompt");
    Ok(())
}

#[test]
fn a_first_submit_creates_nothing_for_empty_shell_or_slash_drafts() -> Test {
    let mut state = fresh();
    assert!(submitted(&mut state, "   ").is_empty());
    let creates = |effects: Vec<Effect>| {
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::CreateSession { .. }))
    };
    assert!(!creates(submitted(&mut state, "/models")));
    assert!(!creates(submitted(&mut state, "  /help")));
    state.composer.set_mode(plasma_tui_core::Mode::Shell);
    assert!(state.notice.is_none());
    assert!(submitted(&mut state, "ls -la").is_empty());
    assert_eq!(state.active_session(), None);
    assert_eq!(state.composer.draft(), "ls -la");
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("shell commands run in a session; send a prompt first")
    );
    Ok(())
}

#[test]
fn a_first_prompt_starting_with_a_slash_is_not_run_as_a_command() -> Test {
    for text in [
        "/nope",
        "/tmp",
        "/usr/local/bin/plasma fix this",
        "/help/file",
    ] {
        let mut state = fresh();
        let effects = submitted(&mut state, text);
        assert!(
            matches!(effects.as_slice(), [Effect::CreateSession { text: sent, .. }] if sent == text)
        );
        let effects = update(
            &mut state,
            Msg::SessionCreated {
                info: Box::new(common::session_info("ses_new", None, "", 1000.0, 0.0)?),
                text: text.to_string(),
            },
        );
        assert!(
            matches!(effects.last(), Some(Effect::AdmitPrompt { text: sent, .. }) if sent == text)
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::RunCommand { .. }))
        );
    }
    Ok(())
}

#[test]
fn a_created_session_is_selected_and_admits_the_first_prompt() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    let effects = update(
        &mut state,
        Msg::SessionCreated {
            info: Box::new(common::session_info("ses_new", None, "", 1000.0, 0.0)?),
            text: "Start the refactor".to_string(),
        },
    );
    assert_eq!(state.active_session(), Some("ses_new"));
    assert!(state.composer.draft().is_empty());
    let Some(Effect::AdmitPrompt {
        client_id,
        session_id,
        text,
        ..
    }) = effects.last()
    else {
        return Err(format!("expected an admission, got {effects:?}").into());
    };
    assert_eq!(session_id, "ses_new");
    assert_eq!(text, "Start the refactor");
    assert_eq!(state.composer.pending().count(), 1);
    assert_eq!(state.transcript.messages("ses_new").len(), 1);
    assert!(state.pending_prompts().is_empty());
    assert_eq!(
        state
            .composer
            .pending()
            .next()
            .map(|entry| &entry.client_id),
        Some(client_id)
    );
    Ok(())
}

#[test]
fn a_created_session_keeps_fresh_text_even_if_it_matches_the_first_prompt() -> Test {
    for draft in ["hello", "different"] {
        let mut state = fresh();
        submitted(&mut state, "hello");
        state.composer.editor_mut().insert(draft);
        let effects = update(
            &mut state,
            Msg::SessionCreated {
                info: Box::new(common::session_info("ses_new", None, "", 1000.0, 0.0)?),
                text: "hello".into(),
            },
        );
        assert!(
            matches!(effects.last(), Some(Effect::AdmitPrompt { text, .. }) if text == "hello")
        );
        assert_eq!(state.composer.draft(), draft);
    }
    Ok(())
}

#[test]
fn a_failed_create_restores_the_prompt_and_surfaces_the_error() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    let effects = update(
        &mut state,
        Msg::SessionCreateFailed {
            text: "Start the refactor".to_string(),
            message: "server unreachable".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.composer.draft(), "Start the refactor");
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("could not create a session: server unreachable")
    );
    assert_eq!(state.creating, None);
    assert_eq!(state.active_session(), None);
    assert!(matches!(
        update(&mut state, Msg::SubmitPrompt).as_slice(),
        [Effect::CreateSession { text, .. }] if text == "Start the refactor"
    ));
    assert_eq!(state.notice, None);
    Ok(())
}

#[test]
fn a_create_that_names_an_unknown_provider_keeps_the_prompt_and_opens_the_model_picker() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    update(
        &mut state,
        Msg::SessionCreateFailed {
            text: "Start the refactor".to_string(),
            message: "unknown provider `chatgpt`: add `[providers.chatgpt]` in config.toml or pick another model".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "Start the refactor");
    assert_eq!(state.overlays.top(), Some(plasma_tui_core::Overlay::Models));
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("unknown provider: /models")
    );
    Ok(())
}

#[test]
fn a_failed_create_restores_the_paste_marker() -> Test {
    let mut state = fresh();
    let pasted = (1..=40)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    state.composer.editor_mut().insert("see ");
    state.composer.paste(&pasted);
    let marker = state.composer.draft().to_string();
    assert!(marker.contains("[pasted text #"));
    let expanded = format!("see {pasted}");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert!(matches!(
        effects.as_slice(),
        [Effect::CreateSession { text, .. }] if *text == expanded
    ));
    update(
        &mut state,
        Msg::SessionCreateFailed {
            text: expanded.clone(),
            message: "server unreachable".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), marker);
    assert!(matches!(
        update(&mut state, Msg::SubmitPrompt).as_slice(),
        [Effect::CreateSession { text, .. }] if *text == expanded
    ));
    Ok(())
}

#[test]
fn a_failed_create_keeps_the_prompt_next_to_text_typed_meanwhile() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    state.composer.set_draft("and then the tests");
    update(
        &mut state,
        Msg::SessionCreateFailed {
            text: "Start the refactor".to_string(),
            message: "server unreachable".to_string(),
        },
    );
    assert_eq!(
        state.composer.draft(),
        "Start the refactor\nand then the tests"
    );
    Ok(())
}

fn open_old(state: &mut plasma_tui_core::AppState) {
    update(
        state,
        Msg::SelectSession {
            session_id: "ses_old".to_string(),
        },
    );
    state.composer.set_draft("typing in old");
}

#[test]
fn a_created_session_does_not_take_focus_from_the_one_just_opened() -> Test {
    for text in ["read @src/a.rs", "/review pr"] {
        let mut state = fresh();
        state
            .composer
            .attach_file("src/a.rs".into(), "/work/src/a.rs".into());
        assert!(matches!(
            submitted(&mut state, text).as_slice(),
            [Effect::CreateSession { text: sent, .. }] if sent == text
        ));
        open_old(&mut state);
        let draft = state.composer.snapshot();
        state.notice = Some(plasma_tui_core::Notice::info("kept"));
        let notice = state.notice.clone();
        let effects = update(
            &mut state,
            Msg::SessionCreated {
                info: Box::new(common::session_info("ses_new", None, "", 1100.0, 0.0)?),
                text: text.to_string(),
            },
        );
        assert_eq!(state.active_session(), Some("ses_old"));
        assert_eq!(state.composer.snapshot(), draft);
        assert_eq!(state.notice, notice);
        assert!(state.creating.is_none());
        match effects.as_slice() {
            [
                Effect::AdmitPrompt {
                    session_id, files, ..
                },
            ] => {
                assert_eq!((session_id.as_str(), text), ("ses_new", "read @src/a.rs"));
                assert_eq!(files[0].absolute, "/work/src/a.rs");
            }
            [
                Effect::RunCommand {
                    session_id,
                    name,
                    text: args,
                },
            ] => assert_eq!(
                (session_id.as_str(), name.as_str(), args.as_str()),
                ("ses_new", "review", "pr")
            ),
            _ => return Err(format!("{text}: {effects:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn a_failed_creation_waits_for_new_instead_of_touching_the_open_session() -> Test {
    let mut state = fresh();
    state.composer.paste(&"line\n".repeat(40));
    let marker = state.composer.draft().to_string();
    let expanded = state.composer.expanded();
    update(&mut state, Msg::SubmitPrompt);
    open_old(&mut state);
    let effects = update(
        &mut state,
        Msg::SessionCreateFailed {
            text: expanded.clone(),
            message: "disk full".to_string(),
        },
    );
    assert_eq!(effects, Vec::new());
    assert_eq!(state.composer.draft(), "typing in old");
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("could not create a session: disk full")
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "");
    submitted(&mut state, "/new");
    assert_eq!(state.composer.draft(), marker);
    assert_eq!(state.composer.expanded(), expanded);
    Ok(())
}

#[test]
fn a_prompt_from_another_client_shows_when_it_is_delivered() -> Test {
    let mut state = ready();
    common::send_json(
        &mut state,
        "evt_enqueued",
        "session.inbox.enqueued",
        2000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "inboxID": "msg_gui",
            "item": { "type": "user", "payload": { "text": "from the gui" }, "delivery": "steer" }
        }),
    )?;
    assert!(
        state.transcript.message("ses_1", "msg_gui").is_none(),
        "a queued prompt waits for delivery"
    );
    common::send_json(
        &mut state,
        "evt_delivered",
        "session.inbox.delivered",
        2001.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": "msg_gui" }),
    )?;
    assert!(state.transcript.message("ses_1", "msg_gui").is_none());
    assert_eq!(state.pending_prompts()[0].text, "from the gui");
    consumed(&mut state, "ses_1", "msg_gui")?;
    let message = state
        .transcript
        .message("ses_1", "msg_gui")
        .ok_or("expected the consumed prompt")?;
    assert!(
        matches!(&message.kind, plasma_tui_core::MessageKind::User { text } if text == "from the gui")
    );
    assert!(!message.local);
    Ok(())
}

#[test]
fn a_delivered_subagent_completion_adds_no_transcript_block() -> Test {
    let mut state = ready();
    common::send_json(
        &mut state,
        "evt_enqueued_sub",
        "session.inbox.enqueued",
        2000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "inboxID": "msg_sub",
            "item": {
                "type": "synthetic",
                "payload": {
                    "text": "<subagent sessionID=\"ses_a\" state=\"completed\" description=\"web\">\nThe full answer.\n</subagent>",
                    "description": "web",
                    "metadata": { "source": "subagent", "childID": "ses_a", "state": "completed" }
                },
                "delivery": "steer"
            }
        }),
    )?;
    common::send_json(
        &mut state,
        "evt_delivered_sub",
        "session.inbox.delivered",
        2001.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": "msg_sub" }),
    )?;
    assert!(state.transcript.message("ses_1", "msg_sub").is_some());
    assert!(
        state.blocks().is_empty(),
        "the subagent block owns the result: {:?}",
        state.blocks()
    );
    Ok(())
}

#[test]
fn a_page_read_before_delivery_keeps_the_admitted_first_prompt() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    let effects = update(
        &mut state,
        Msg::SessionCreated {
            info: Box::new(common::session_info("ses_new", None, "", 1000.0, 0.0)?),
            text: "Start the refactor".to_string(),
        },
    );
    let generation = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::FetchMessages { generation, .. } => Some(*generation),
            _ => None,
        })
        .ok_or("expected a page read")?;
    let (client_id, prompt_id) = state
        .composer
        .pending()
        .next()
        .map(|entry| (entry.client_id.clone(), entry.prompt_id.clone()))
        .ok_or("expected a pending prompt")?;
    let mut item = common::admitted_item(&prompt_id, "Start the refactor")?;
    item.session_id = "ses_new".to_string();
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id,
            item: Box::new(item),
        },
    );
    common::send_json(
        &mut state,
        "evt_delivered_first",
        "session.inbox.delivered",
        2001.0,
        serde_json::json!({ "sessionID": "ses_new", "inboxID": prompt_id }),
    )?;
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_new".to_string(),
            messages: Vec::new(),
            cursor: None,
            generation,
        },
    );
    assert!(state.transcript.message("ses_new", &prompt_id).is_some());
    assert!(state.pending_prompts().is_empty());
    consumed(&mut state, "ses_new", &prompt_id)?;
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_new".to_string(),
            messages: Vec::new(),
            cursor: None,
            generation,
        },
    );
    assert!(state.transcript.message("ses_new", &prompt_id).is_some());
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_new".to_string(),
            messages: vec![common::user_message(
                &prompt_id,
                "Start the refactor",
                1500.0,
            )?],
            cursor: None,
            generation,
        },
    );
    assert_eq!(state.transcript.messages("ses_new").len(), 1);
    Ok(())
}

#[test]
fn a_frame_shares_unchanged_blocks_instead_of_copying_them() -> Test {
    let mut state = ready();
    load_messages(
        &mut state,
        "ses_1",
        vec![
            user_message("msg_u", "hello", 1.0)?,
            assistant_message("msg_a", 2.0, &"long output ".repeat(1_000))?,
        ],
    );
    let first = state.blocks();
    let second = state.blocks();
    assert_eq!(first.len(), second.len());
    assert!(
        first
            .iter()
            .zip(&second)
            .all(|(left, right)| std::sync::Arc::ptr_eq(left, right)),
        "a second read reuses every projected block"
    );
    load_messages(
        &mut state,
        "ses_1",
        vec![
            user_message("msg_u", "hello", 1.0)?,
            assistant_message("msg_a", 2.0, "changed")?,
        ],
    );
    let third = state.blocks();
    assert!(
        !std::sync::Arc::ptr_eq(&first[1], &third[1]),
        "a changed message is projected again"
    );
    Ok(())
}

#[test]
fn a_failed_step_renders_the_provider_error() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    send_json(
        &mut state,
        "evt_step_failed",
        "session.step.failed",
        1001.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "error": {
                "type": "provider.invalid-request",
                "message": "no healthy deployments for model=deepseek-flash",
                "status": 400
            },
            "finish": "error",
            "cost": 0.0,
            "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } }
        }),
    )?;
    let blocks = state.blocks();
    assert_eq!(
        blocks.len(),
        1,
        "a failed turn with no text still has a block"
    );
    let BlockKind::Failed { text } = &blocks[0].kind else {
        return Err(format!("expected a failed block, got {:?}", blocks[0].kind).into());
    };
    assert!(text.contains("no healthy deployments for model=deepseek-flash"));
    assert!(blocks[0].complete);
    Ok(())
}

fn notice(state: &mut plasma_tui_core::AppState, id: &str, at: f64) -> Test {
    send_json(
        state,
        &format!("evt_enq_{id}"),
        "session.inbox.enqueued",
        at,
        serde_json::json!({
            "sessionID": "ses_1",
            "inboxID": id,
            "item": {
                "type": "synthetic",
                "payload": {
                    "text": "<task-notification>task t done</task-notification>",
                    "description": "task t finished",
                    "metadata": { "source": "task", "status": "completed" }
                },
                "delivery": "steer"
            }
        }),
    )?;
    send_json(
        state,
        &format!("evt_del_{id}"),
        "session.inbox.delivered",
        at + 0.1,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": id }),
    )?;
    Ok(())
}

fn order(state: &plasma_tui_core::AppState) -> Vec<String> {
    state
        .transcript
        .messages("ses_1")
        .iter()
        .map(|message| message.id.clone())
        .collect()
}

#[test]
fn a_delivered_prompt_releases_its_place_and_replies_follow_it() -> Test {
    let mut state = ready();
    submitted(&mut state, "my prompt");
    let entry = state
        .composer
        .pending()
        .next()
        .cloned()
        .ok_or("expected a pending prompt")?;
    let prompt_id = entry.prompt_id;
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id: entry.client_id,
            item: Box::new(admitted_item(&prompt_id, "my prompt")?),
        },
    );
    notice(&mut state, "msg_n1", 2000.0)?;
    send_json(
        &mut state,
        "evt_del_mine",
        "session.inbox.delivered",
        2002.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": prompt_id }),
    )?;
    consumed(&mut state, "ses_1", &prompt_id)?;
    notice(&mut state, "msg_n2", 2003.0)?;
    assert_eq!(order(&state), ["msg_n1", &prompt_id, "msg_n2"]);
    Ok(())
}

#[test]
fn a_retry_clears_what_the_cut_off_attempt_streamed() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_step",
        "session.step.started",
        1000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "agent": "build",
            "model": { "id": "m", "providerID": "p" },
            "started": 1000.0
        }),
    )?;
    send_json(
        &mut state,
        "evt_text_started",
        "session.text.started",
        1001.0,
        serde_json::json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0 }),
    )?;
    send_json(
        &mut state,
        "evt_text_delta",
        "session.text.delta",
        1002.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0,
            "delta": "partial answer"
        }),
    )?;
    let shown =
        |state: &plasma_tui_core::AppState| format!("{:?}", state.transcript.messages("ses_1"));
    assert!(shown(&state).contains("partial answer"));
    send_json(
        &mut state,
        "evt_retry",
        "session.status",
        1003.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "status": { "type": "retry", "messageID": "msg_a", "attempt": 1, "of": 8, "wait": 2000 }
        }),
    )?;
    assert!(
        !shown(&state).contains("partial answer"),
        "{}",
        shown(&state)
    );
    Ok(())
}

fn skill_command(name: &str) -> Result<plasma_protocol::CommandInfo, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(
        serde_json::json!({ "name": name, "description": "Ship it", "args": "[version]" }),
    )?)
}

#[test]
fn a_skill_typed_before_any_session_creates_one_and_then_runs() -> Test {
    let mut state = fresh();
    update(
        &mut state,
        Msg::CommandsLoaded(vec![skill_command("ship")?]),
    );
    let effects = submitted(&mut state, "/ship v1");
    assert!(
        matches!(effects.as_slice(), [Effect::CreateSession { text, .. }] if text == "/ship v1"),
        "{effects:?}"
    );
    let effects = update(
        &mut state,
        Msg::SessionCreated {
            info: Box::new(common::session_info("ses_new", None, "", 1000.0, 0.0)?),
            text: "/ship v1".to_string(),
        },
    );
    assert!(
        effects.contains(&Effect::RunCommand {
            session_id: "ses_new".into(),
            name: "ship".into(),
            text: "v1".into(),
        }),
        "{effects:?}"
    );
    assert_eq!(state.composer.pending().count(), 0);
    assert_eq!(
        submitted(&mut state, "/ship v2"),
        [Effect::RunCommand {
            session_id: "ses_new".into(),
            name: "ship".into(),
            text: "v2".into(),
        }]
    );
    Ok(())
}

#[test]
fn settings_toggle_skills() -> Test {
    let mut state = common::ready();
    assert_eq!(
        submitted(&mut state, "/settings"),
        [Effect::FetchSkillSettings]
    );
    update(
        &mut state,
        Msg::SkillSettingsLoaded(serde_json::from_value(
            serde_json::json!({ "enabled": true, "model": false }),
        )?),
    );
    let rows =
        plasma_tui_core::surface_rows(&state, state.overlays.top_surface().ok_or("no settings")?)
            .items()
            .to_vec();
    let row = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.detail.clone());
    assert_eq!(row("skill:enabled"), Some(Some("on".into())));
    assert_eq!(row("skill:model"), Some(Some("off".into())));
    let pick = |state: &mut plasma_tui_core::AppState, id: &str| {
        let Some(surface) = state.overlays.top_surface() else {
            return Vec::new();
        };
        let rows = plasma_tui_core::surface_rows(state, surface);
        let at = rows
            .items()
            .iter()
            .position(|r| r.id == id)
            .unwrap_or_default();
        let delta = at as isize - surface.selected() as isize;
        update(state, Msg::OverlayMove { delta });
        update(state, Msg::OverlayAccept)
    };
    assert_eq!(
        pick(&mut state, "skill:model"),
        [Effect::SetSkillSettings(
            plasma_protocol::SkillSettingsPatch {
                enabled: None,
                model: Some(true),
            }
        )]
    );
    Ok(())
}

#[test]
fn skill_load_outcomes_replace_the_loading_line() -> Test {
    for (kind, label) in [
        ("skill.loaded", "Loaded skill /review"),
        ("skill.failed", "Failed to load skill /review"),
        ("skill.canceled", "Canceled loading skill /review"),
    ] {
        let mut state = ready();
        let loading = serde_json::from_value(serde_json::json!({
            "id": "load", "type": "skill.loading", "created": 1001.0,
            "data": { "name": "review" },
            "durable": { "aggregateID": "ses_1", "seq": 1, "version": 1 }
        }))?;
        send(&mut state, loading);
        let blocks = state.blocks();
        let [row] = blocks.as_slice() else {
            return Err("expected one loading row".into());
        };
        assert!(matches!(&row.kind, BlockKind::Notice { text } if text == "Loading skill /review"));
        assert!(!row.complete);
        let id = row.id.clone();

        send_json(
            &mut state,
            "other",
            kind,
            1002.0,
            serde_json::json!({ "sessionID": "ses_other", "name": "review" }),
        )?;
        assert!(!state.transcript.has_session("ses_other"));
        send_json(
            &mut state,
            "end",
            kind,
            1003.0,
            serde_json::json!({ "sessionID": "ses_1", "name": "review" }),
        )?;
        let blocks = state.blocks();
        let [row] = blocks.as_slice() else {
            return Err("expected one finished row".into());
        };
        assert_eq!(row.id, id);
        assert!(row.complete);
        if kind == "skill.failed" {
            assert!(matches!(&row.kind, BlockKind::Failed { text } if text == label));
        } else {
            assert!(matches!(&row.kind, BlockKind::Notice { text } if text == label));
        }
    }
    Ok(())
}

#[test]
fn an_idle_snapshot_settles_a_skill_row_whose_end_event_was_lost() -> Test {
    let mut state = ready();
    let loading = serde_json::from_value(serde_json::json!({
        "id": "load", "type": "skill.loading", "created": 1001.0,
        "data": { "name": "slow" },
        "durable": { "aggregateID": "ses_1", "seq": 1, "version": 1 }
    }))?;
    send(&mut state, loading);
    let running = state.blocks();
    assert!(
        matches!(&running[0].kind, BlockKind::Notice { text } if text == "Loading skill /slow")
    );
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: vec!["ses_1".to_string()],
            generation: 1_000,
        },
    );
    assert!(
        !state.blocks()[0].complete,
        "a running session is still loading"
    );
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: Vec::new(),
            generation: 1_001,
        },
    );
    let blocks = state.blocks();
    assert!(
        matches!(&blocks[0].kind, BlockKind::Failed { text } if text == "Failed to load skill /slow"),
        "{:?}",
        blocks[0].kind
    );
    assert!(blocks[0].complete);
    Ok(())
}

#[test]
fn a_skill_expansion_follows_the_typed_command_as_a_skill_block() -> Test {
    let mut state = common::ready();
    let typed: plasma_protocol::SessionMessage = serde_json::from_value(serde_json::json!({
        "type": "user", "id": "msg_u", "time": { "created": 1000.0 }, "text": "/review HEAD~1"
    }))?;
    let expansion: plasma_protocol::SessionMessage = serde_json::from_value(serde_json::json!({
        "type": "synthetic", "id": "msg_s", "time": { "created": 1001.0 },
        "text": "Review code changes.", "description": "skill review",
        "metadata": { "source": "skill", "name": "review" }
    }))?;
    common::load_messages(&mut state, "ses_1", vec![typed, expansion]);
    let kinds: Vec<plasma_tui_core::BlockKind> =
        state.blocks().into_iter().map(|b| b.kind.clone()).collect();
    assert!(
        matches!(
            kinds.as_slice(),
            [
                plasma_tui_core::BlockKind::User { text },
                plasma_tui_core::BlockKind::Skill { name, body },
            ] if text == "/review HEAD~1" && name == "review" && body == "Review code changes."
        ),
        "{kinds:?}"
    );
    Ok(())
}

#[test]
fn rejected_attachment_retry_uses_original_files_and_keeps_fresh_draft() -> Test {
    use plasma_protocol::InputIntent;

    const TEXT: &str = "read @src/α.rs now";
    const ORIGINAL: &str = "/original/src/α.rs";
    const DIFFERENT: &str = "/new/src/α.rs";
    enum AfterRejection {
        Untouched,
        MoveCursor,
        SelectText,
        ReplaceSelectionIdentically,
        EditAndRetype,
        AttachFile,
    }
    use AfterRejection::*;

    for (original, fresh, after_rejection) in [
        (TEXT, None, Untouched),
        (" \n read @src/α.rs now \t", None, Untouched),
        (TEXT, None, MoveCursor),
        (TEXT, None, SelectText),
        (TEXT, None, ReplaceSelectionIdentically),
        (TEXT, None, EditAndRetype),
        (TEXT, None, AttachFile),
        (TEXT, Some(("fresh @src/α.rs", DIFFERENT)), Untouched),
        (TEXT, Some((TEXT, DIFFERENT)), Untouched),
        (TEXT, Some((" read @src/α.rs now ", DIFFERENT)), Untouched),
        (TEXT, Some((TEXT, ORIGINAL)), Untouched),
    ] {
        let mut state = ready();
        state.composer.set_delivery(InputIntent::Queue);
        state
            .composer
            .attach_file("src/α.rs".into(), ORIGINAL.into());
        let effects = submitted(&mut state, original);
        let [
            Effect::AdmitPrompt {
                client_id,
                prompt_id,
                text,
                files,
                intent,
                ..
            },
        ] = effects.as_slice()
        else {
            return Err("expected admission".into());
        };
        assert_eq!(files.len(), 1);
        assert_eq!(*intent, InputIntent::Queue);
        if let Some((fresh_text, absolute)) = fresh {
            state.composer.set_draft(fresh_text);
            state
                .composer
                .attach_file("src/α.rs".into(), absolute.into());
            if absolute == ORIGINAL {
                let draft = state
                    .composer
                    .clone()
                    .submit("ses_1")
                    .ok_or("fresh draft")?;
                assert_eq!((&draft.text, &draft.files), (text, files));
            }
        }
        let draft = state.composer.snapshot();
        update(
            &mut state,
            Msg::PromptRejected {
                client_id: client_id.clone(),
                reason: "unreachable".into(),
            },
        );
        assert_eq!(
            state.composer.draft_rollback("ses_1"),
            fresh.is_none().then_some(prompt_id.as_str()),
        );
        let edited_after_rejection = match after_rejection {
            Untouched => None,
            MoveCursor => {
                let cursor = state.composer.editor().cursor();
                state.composer.editor_mut().move_left();
                assert_ne!(state.composer.editor().cursor(), cursor);
                None
            }
            SelectText => {
                state.composer.editor_mut().select_left();
                assert!(state.composer.editor().selection().is_some());
                None
            }
            ReplaceSelectionIdentically => {
                let editor = state.composer.editor_mut();
                editor.select_left();
                editor.insert("w");
                assert_eq!(editor.text(), TEXT);
                None
            }
            EditAndRetype => {
                let editor = state.composer.editor_mut();
                editor.delete_backward();
                editor.insert_char('w');
                assert_eq!(editor.text(), TEXT);
                Some(state.composer.snapshot())
            }
            AttachFile => {
                state
                    .composer
                    .attach_file("src/extra.rs".into(), "/new/src/extra.rs".into());
                assert_eq!(state.composer.draft(), TEXT);
                Some(state.composer.snapshot())
            }
        };
        assert_eq!(
            state.composer.draft_rollback("ses_1"),
            (fresh.is_none() && edited_after_rejection.is_none()).then_some(prompt_id.as_str()),
        );
        state.composer.set_delivery(InputIntent::Steer);
        let blocks = state.blocks();
        let BlockKind::Rejected { retry_id, .. } = &blocks[0].kind else {
            return Err("expected rejection".into());
        };
        let retry_id = retry_id.clone();
        let retry = update(
            &mut state,
            Msg::RetryPrompt {
                rejection_id: retry_id,
            },
        );
        assert!(matches!(retry.as_slice(),
                [Effect::AdmitPrompt {
                    text: retried, files: retried_files, intent: retried_intent,
                    prompt_id: retried_id, session_id, ..
                }] if retried == text && retried_files == files
                    && *retried_intent == InputIntent::Steer
                    && retried_id != prompt_id && session_id == "ses_1"));
        if let Some(draft) = edited_after_rejection {
            assert_eq!(state.composer.snapshot(), draft);
        } else if let Some((_, absolute)) = fresh {
            assert_eq!(state.composer.snapshot(), draft);
            let next = update(&mut state, Msg::SubmitPrompt);
            assert!(
                matches!(next.as_slice(), [Effect::AdmitPrompt { files, .. }]
                if files.len() == 1 && files[0].absolute == absolute)
            );
        } else {
            let snapshot = state.composer.snapshot();
            assert!(snapshot.is_empty());
            assert!(snapshot.picked.is_empty());
            assert_eq!(state.composer.draft_rollback("ses_1"), None);
            let next = submitted(&mut state, text);
            assert!(
                matches!(next.as_slice(), [Effect::AdmitPrompt { files, .. }] if files.is_empty())
            );
        }
    }
    Ok(())
}

#[test]
fn rejected_attachment_manual_submit_updates_offsets_after_editing() -> Test {
    let mut state = ready();
    state
        .composer
        .attach_file("src/a.rs".into(), "/work/src/a.rs".into());
    let effects = submitted(&mut state, "read @src/a.rs");
    let [Effect::AdmitPrompt { client_id, .. }] = effects.as_slice() else {
        return Err("expected admission".into());
    };
    update(
        &mut state,
        Msg::PromptRejected {
            client_id: client_id.clone(),
            reason: "unreachable".into(),
        },
    );
    state.composer.editor_mut().set_cursor(0);
    state.composer.editor_mut().insert("α ");
    let retry = update(&mut state, Msg::SubmitPrompt);
    assert!(
        matches!(retry.as_slice(), [Effect::AdmitPrompt { text, files, .. }]
        if text == "α read @src/a.rs" && files == &vec![plasma_tui_core::AttachedFile {
            path: "src/a.rs".into(), absolute: "/work/src/a.rs".into(), start: 7, end: 16
        }])
    );
    Ok(())
}

#[test]
fn stale_history_keeps_tool_identity_and_live_result() -> Test {
    use plasma_protocol::ToolContent;
    use plasma_tui_core::{AppState, AssistantPart, MessageKind, ToolInput, ToolStatus};
    use serde_json::json;

    let fetch = |state: &mut AppState| {
        update(
            state,
            Msg::SelectSession {
                session_id: "ses_1".into(),
            },
        )
        .into_iter()
        .find_map(|effect| match effect {
            Effect::FetchMessages {
                session_id,
                generation,
                cursor: None,
                ..
            } if session_id == "ses_1" => Some(generation),
            _ => None,
        })
        .ok_or("missing message fetch")
    };
    let mut state = ready();
    start_assistant(&mut state)?;
    let generation = fetch(&mut state)?;
    send_json(
        &mut state,
        "tool-start",
        "session.tool.input.started",
        1001.0,
        json!({"sessionID":"ses_1", "assistantMessageID":"msg_a", "id":"call_live", "name":"shell"}),
    )?;
    let snapshot = assistant_message("msg_a", 1000.0, "")?;
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            generation,
            messages: vec![snapshot],
            cursor: None,
        },
    );
    send_json(
        &mut state,
        "tool-called",
        "session.tool.called",
        1002.0,
        json!({"sessionID":"ses_1", "assistantMessageID":"msg_a", "id":"call_live", "input":{"command":"pwd"}, "executed":true}),
    )?;
    let stale_generation = fetch(&mut state)?;
    send_json(
        &mut state,
        "tool-complete",
        "session.tool.success",
        1003.0,
        json!({"sessionID":"ses_1", "assistantMessageID":"msg_a", "id":"call_live", "content":[{"type":"text", "text":"done"}], "metadata":{"exit":0}, "executed":true}),
    )?;
    let answer = "Here is the answer.";
    let persisted_result = "persisted output";
    let page = |include_tool| -> Result<SessionMessage, Box<dyn std::error::Error>> {
        let mut content = vec![];
        if include_tool {
            content.push(json!({
                "type":"tool", "id":"call_live", "name":"shell", "executed":true,
                "time":{"created":1001.0, "started":1002.0, "completed":1003.0},
                "state":{
                    "status":"completed", "input":{"command":"pwd"}, "metadata":{"exit":0},
                    "content":[{"type":"text", "text":persisted_result}]
                }
            }));
        }
        content.push(json!({"type":"text", "text":answer}));
        Ok(serde_json::from_value(json!({
            "id":"msg_a", "sessionID":"ses_1", "type":"assistant",
            "time":{"created":1000.0}, "agent":"build",
            "model":{"id":"m", "providerID":"p"}, "finish":"stop", "content":content
        }))?)
    };

    fn parts(state: &AppState) -> Result<&[AssistantPart], Box<dyn std::error::Error>> {
        let message = state
            .transcript
            .messages("ses_1")
            .iter()
            .find(|m| m.id == "msg_a")
            .ok_or("missing assistant")?;
        let MessageKind::Assistant(assistant) = &message.kind else {
            return Err("not assistant".into());
        };
        Ok(&assistant.content)
    }

    let assert_tool = |state: &AppState, expected_result: &str| -> Test {
        let [AssistantPart::Tool(tool), AssistantPart::Text(text)] = parts(state)? else {
            return Err("expected exactly one tool followed by the answer".into());
        };
        assert_eq!(text.text, answer);
        assert_eq!(tool.id, "call_live");
        assert_eq!(tool.name, "shell");
        assert_eq!(tool.status, ToolStatus::Completed);
        assert!(
            matches!(&tool.input, ToolInput::Ready(input) if input == &json!({"command":"pwd"}))
        );
        assert_eq!(tool.metadata, Some(json!({"exit":0})));
        assert!(tool.executed);
        assert_eq!(tool.completed, Some(1003.0));
        let [ToolContent::Text { text }] = tool.content.as_slice() else {
            return Err("expected exactly one text result".into());
        };
        assert_eq!(text, expected_result);
        Ok(())
    };
    let load_page = |state: &mut AppState, generation, include_tool| -> Test {
        update(
            state,
            Msg::MessagesLoaded {
                session_id: "ses_1".into(),
                generation,
                messages: vec![page(include_tool)?],
                cursor: None,
            },
        );
        Ok(())
    };

    load_page(&mut state, stale_generation, true)?;
    assert_tool(&state, "done")?;

    let fresh_generation = fetch(&mut state)?;
    load_page(&mut state, fresh_generation, true)?;
    assert_tool(&state, persisted_result)?;

    let removal_generation = fetch(&mut state)?;
    load_page(&mut state, removal_generation, false)?;
    let [AssistantPart::Text(text)] = parts(&state)? else {
        return Err("expected only the answer after the tool was omitted".into());
    };
    assert_eq!(text.text, answer);
    Ok(())
}

#[test]
fn stale_history_merges_consumed_receipt_live_tool_and_assistant_text() -> Test {
    use plasma_protocol::ToolContent;
    use plasma_tui_core::{AppState, AssistantPart, MessageKind, ToolInput, ToolStatus};
    use serde_json::json;

    const SESSION: &str = "ses_1";
    const PROMPT_ID: &str = "msg_combined_prompt";
    const PROMPT: &str = "Keep this prompt once.";
    const ANSWER: &str = "Answer recovered from history.";

    fn parts(state: &AppState) -> Result<&[AssistantPart], Box<dyn std::error::Error>> {
        let message = state
            .transcript
            .message(SESSION, "msg_a")
            .ok_or("missing assistant message")?;
        let MessageKind::Assistant(assistant) = &message.kind else {
            return Err("expected an assistant message".into());
        };
        Ok(&assistant.content)
    }

    let mut state = ready();
    start_assistant(&mut state)?;
    send_json(
        &mut state,
        "evt_combined_prompt",
        "session.inbox.enqueued",
        1001.0,
        json!({
            "sessionID": SESSION, "inboxID": PROMPT_ID,
            "item": { "type": "user", "payload": { "text": PROMPT }, "delivery": "steer" }
        }),
    )?;
    assert!(state.transcript.message(SESSION, PROMPT_ID).is_none());

    let generation = update(
        &mut state,
        Msg::SelectSession {
            session_id: SESSION.into(),
        },
    )
    .into_iter()
    .find_map(|effect| match effect {
        Effect::FetchMessages {
            session_id,
            generation,
            cursor: None,
            ..
        } if session_id == SESSION => Some(generation),
        _ => None,
    })
    .ok_or("expected a history fetch for the active session")?;
    assert_eq!(state.active_session(), Some(SESSION));

    consumed(&mut state, SESSION, PROMPT_ID)?;
    assert!(state.transcript.message(SESSION, PROMPT_ID).is_some());
    tool(&mut state, "combined", "shell", 1002.0)?;
    let [AssistantPart::Tool(live)] = parts(&state)? else {
        return Err("expected exactly one live tool before history arrives".into());
    };
    let [ToolContent::Text { text }] = live.content.as_slice() else {
        return Err("expected one live text result".into());
    };
    assert_eq!(text, "ok");
    let live = live.clone();

    let snapshot = serde_json::from_value(json!({
        "id": "msg_a", "sessionID": SESSION, "type": "assistant",
        "time": { "created": 1000.0 }, "agent": "build",
        "model": { "id": "m", "providerID": "p" }, "finish": "stop",
        "content": [
            {
                "type": "tool", "id": "call_combined", "name": "shell", "executed": true,
                "time": { "created": 1002.0, "started": 1003.0, "completed": 1004.0 },
                "state": {
                    "status": "completed", "input": {},
                    "content": [{ "type": "text", "text": "stale history output" }]
                }
            },
            { "type": "text", "text": ANSWER }
        ]
    }))?;
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: SESSION.into(),
            generation,
            messages: vec![user_message(PROMPT_ID, PROMPT, 1001.0)?, snapshot],
            cursor: None,
        },
    );

    assert_eq!(state.active_session(), Some(SESSION));
    let mut copies = state
        .transcript
        .messages(SESSION)
        .iter()
        .filter(|message| message.id == PROMPT_ID);
    let prompt = copies
        .next()
        .ok_or("missing consumed prompt after history")?;
    assert!(matches!(&prompt.kind, MessageKind::User { text } if text == PROMPT));
    assert!(
        copies.next().is_none(),
        "duplicated consumed prompt identity"
    );
    assert!(state.pending_prompts().is_empty());

    let [AssistantPart::Tool(merged), AssistantPart::Text(answer)] = parts(&state)? else {
        return Err("expected exactly one tool followed by the history answer".into());
    };
    assert_eq!(answer.text, ANSWER);
    assert_eq!(merged.id, "call_combined");
    assert_eq!(merged.id, live.id);
    assert_eq!(merged.name, live.name);
    assert_eq!(merged.status, ToolStatus::Completed);
    assert_eq!(merged.status, live.status);
    assert!(matches!(
        (&merged.input, &live.input),
        (ToolInput::Ready(after), ToolInput::Ready(before)) if after == before
    ));
    assert_eq!(merged.executed, live.executed);
    assert_eq!(merged.metadata, live.metadata);
    assert!(merged.error.is_none());
    assert_eq!(merged.created, live.created);
    assert_eq!(merged.started, live.started);
    assert_eq!(merged.completed, live.completed);
    let ([ToolContent::Text { text: after }], [ToolContent::Text { text: before }]) =
        (merged.content.as_slice(), live.content.as_slice())
    else {
        return Err("expected exactly one unchanged text result".into());
    };
    assert_eq!(after, before);
    Ok(())
}

#[test]
fn settings_compact_at_steps_and_applies() -> Test {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::ConfigLoaded(serde_json::from_value(serde_json::json!([
            { "type": "document", "path": "/c.toml", "info": { "compaction": { "at": 85 } } }
        ]))?),
    );
    submitted(&mut state, "/settings");
    let detail = |state: &plasma_tui_core::AppState| {
        plasma_tui_core::surface_rows(state, state.overlays.top_surface()?)
            .items()
            .iter()
            .find(|r| r.id == "compact:at")
            .and_then(|r| r.detail.clone())
    };
    assert_eq!(detail(&state).as_deref(), Some("85%"));
    let rows =
        plasma_tui_core::surface_rows(&state, state.overlays.top_surface().ok_or("no settings")?);
    let at = rows
        .items()
        .iter()
        .position(|r| r.id == "compact:at")
        .ok_or("no row")?;
    let sel = state
        .overlays
        .top_surface()
        .ok_or("no settings")?
        .selected();
    update(
        &mut state,
        Msg::OverlayMove {
            delta: at as isize - sel as isize,
        },
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: 1 }),
        [Effect::SetCompactionAt(90)]
    );
    assert_eq!(detail(&state).as_deref(), Some("90%"));
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: 1 }),
        [Effect::SetCompactionAt(95)]
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: -1 }),
        [Effect::SetCompactionAt(90)]
    );
    update(&mut state, Msg::CompactionAtSaved(Ok(90)));
    assert_eq!(detail(&state).as_deref(), Some("90%"));
    assert_eq!(plasma_tui_core::step_compact_at(Some(95), 1), 60);
    assert_eq!(plasma_tui_core::step_compact_at(None, 1), 85);
    Ok(())
}

fn setting(state: &plasma_tui_core::AppState, id: &str) -> Option<String> {
    plasma_tui_core::overlay::settings_rows(state)
        .into_iter()
        .find(|row| row.id == id)?
        .detail
}

fn step_setting(state: &mut plasma_tui_core::AppState, id: &str) -> Vec<Effect> {
    let at = plasma_tui_core::overlay::settings_rows(state)
        .iter()
        .position(|row| row.id == id)
        .unwrap_or_default();
    let selected = state.overlays.top_surface().map_or(0, |s| s.selected());
    update(
        state,
        Msg::OverlayMove {
            delta: at as isize - selected as isize,
        },
    );
    update(state, Msg::OverlaySideways { delta: 1 })
}

fn settings_open(info: serde_json::Value) -> Result<plasma_tui_core::AppState, serde_json::Error> {
    let mut state = ready();
    update(
        &mut state,
        Msg::ConfigLoaded(serde_json::from_value(
            serde_json::json!([{ "type": "document", "path": "/c.toml", "info": info }]),
        )?),
    );
    update(
        &mut state,
        Msg::SkillSettingsLoaded(plasma_protocol::SkillSettings {
            enabled: true,
            model: true,
        }),
    );
    submitted(&mut state, "/settings");
    Ok(state)
}

fn read_only<T>() -> Result<T, String> {
    Err("config.toml is read-only".into())
}

fn budget(memory: &str) -> plasma_protocol::ResourceSettings {
    plasma_protocol::ResourceSettings {
        enabled: true,
        memory: memory.into(),
        ..Default::default()
    }
}

#[test]
fn a_failed_settings_save_shows_the_stored_value() -> Test {
    for (id, stored, asked, reply, name) in [
        (
            "skill:enabled",
            "on",
            "off",
            Msg::SkillSettingsSaved(read_only()),
            "skill settings",
        ),
        (
            "compact:at",
            "80%",
            "85%",
            Msg::CompactionAtSaved(read_only()),
            "compact at",
        ),
        (
            "res:enabled",
            "on",
            "off",
            Msg::ResourceSettingsSaved(read_only()),
            "resource settings",
        ),
        (
            "res:memory",
            "75%",
            "80%",
            Msg::ResourceSettingsSaved(read_only()),
            "resource settings",
        ),
    ] {
        let mut state = settings_open(serde_json::json!({
            "compaction": { "at": 80 },
            "resources": { "enabled": true, "memory": "75%", "persisted": true }
        }))?;
        assert_eq!(setting(&state, id).as_deref(), Some(stored));
        assert_eq!(step_setting(&mut state, id).len(), 1, "{id}");
        assert_eq!(setting(&state, id).as_deref(), Some(asked));
        assert!(update(&mut state, reply).is_empty());
        assert_eq!(setting(&state, id).as_deref(), Some(stored));
        assert_eq!(
            state.notice,
            Some(plasma_tui_core::Notice::error(format!(
                "{name} not saved: config.toml is read-only"
            )))
        );
    }
    Ok(())
}

#[test]
fn quick_setting_steps_count_from_the_last_request() -> Test {
    let mut state = settings_open(serde_json::json!({
        "compaction": { "at": 80 },
        "resources": { "enabled": true, "memory": "75%", "persisted": true }
    }))?;

    let at = |at| [Effect::SetCompactionAt(at)];
    assert_eq!(step_setting(&mut state, "compact:at"), at(85));
    assert_eq!(step_setting(&mut state, "compact:at"), at(90));
    update(&mut state, Msg::CompactionAtSaved(Ok(85)));
    assert_eq!(setting(&state, "compact:at").as_deref(), Some("90%"));
    assert_eq!(step_setting(&mut state, "compact:at"), at(95));
    update(&mut state, Msg::CompactionAtSaved(Ok(90)));
    update(&mut state, Msg::CompactionAtSaved(read_only()));
    assert_eq!(setting(&state, "compact:at").as_deref(), Some("90%"));

    let memory = |memory: &str| {
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                memory: Some(memory.into()),
                ..Default::default()
            },
        )]
    };
    assert_eq!(step_setting(&mut state, "res:memory"), memory("80%"));
    assert_eq!(step_setting(&mut state, "res:memory"), memory("85%"));
    update(&mut state, Msg::ResourceSettingsSaved(Ok(budget("80%"))));
    assert_eq!(setting(&state, "res:memory").as_deref(), Some("85%"));
    assert_eq!(step_setting(&mut state, "res:memory"), memory("90%"));
    update(&mut state, Msg::ResourceSettingsSaved(Ok(budget("85%"))));
    update(&mut state, Msg::ResourceSettingsSaved(read_only()));
    assert_eq!(setting(&state, "res:memory").as_deref(), Some("85%"));
    Ok(())
}

#[test]
fn quick_toggles_end_on_the_last_press_without_flipping_back() -> Test {
    let mut state = settings_open(serde_json::json!({}))?;
    let saved = |enabled| {
        Msg::SkillSettingsSaved(Ok(plasma_protocol::SkillSettings {
            enabled,
            model: true,
        }))
    };
    let row = |state: &plasma_tui_core::AppState| setting(state, "skill:enabled");

    step_setting(&mut state, "skill:enabled");
    step_setting(&mut state, "skill:enabled");
    update(&mut state, saved(false));
    assert_eq!(row(&state).as_deref(), Some("on"));
    step_setting(&mut state, "skill:enabled");
    for enabled in [true, false] {
        update(&mut state, saved(enabled));
        assert_eq!(row(&state).as_deref(), Some("off"));
    }
    Ok(())
}

#[test]
fn the_reasoning_row_starts_from_the_configured_default() -> Test {
    let mut state = ready();
    state.configured_thinking = Some(false);
    state.overlays.set_reasoning_visible("ses_1", false);
    submitted(&mut state, "/settings");
    assert_eq!(
        setting(&state, "setting.thinking").as_deref(),
        Some("hidden")
    );
    assert_eq!(
        step_setting(&mut state, "setting.thinking"),
        [Effect::PersistSettings {
            changed: plasma_tui_core::Setting::Thinking,
            settings: plasma_tui_core::Settings {
                thinking: Some(true),
                ..Default::default()
            },
        }]
    );
    assert_eq!(
        setting(&state, "setting.thinking").as_deref(),
        Some("shown")
    );
    assert!(state.reasoning_shown());
    Ok(())
}

#[test]
fn the_compact_at_row_shows_a_configured_buffer() -> Test {
    for (compaction, shown) in [
        (serde_json::json!({ "buffer_percent": 40 }), "40% kept free"),
        (
            serde_json::json!({ "buffer": 33_000 }),
            "33k tokens kept free",
        ),
        (
            serde_json::json!({ "buffer": 33_500 }),
            "33500 tokens kept free",
        ),
    ] {
        let mut state = settings_open(serde_json::json!({ "compaction": compaction }))?;
        assert_eq!(setting(&state, "compact:at").as_deref(), Some(shown));
        step_setting(&mut state, "compact:at");
        update(&mut state, Msg::CompactionAtSaved(Ok(85)));
        assert_eq!(setting(&state, "compact:at").as_deref(), Some("85%"));
        assert_eq!(
            state.location.config.compaction,
            Some(plasma_protocol::CompactionInfo {
                at: Some(85),
                ..Default::default()
            })
        );
    }
    Ok(())
}

#[test]
fn step_failed_and_execution_end_settle_open_streaming_and_running_tools() -> Test {
    use plasma_tui_core::{ToolInput, ToolStatus};

    for (ty, data) in [
        (
            "session.step.failed",
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "error": { "type": "provider", "message": "stream broke" },
                "finish": "error",
                "cost": 0.0
            }),
        ),
        (
            "session.execution.failed",
            serde_json::json!({
                "sessionID": "ses_1",
                "error": "worker crashed"
            }),
        ),
        (
            "session.execution.interrupted",
            serde_json::json!({
                "sessionID": "ses_1"
            }),
        ),
    ] {
        let mut state = ready();
        start_assistant(&mut state)?;
        send_json(
            &mut state,
            "evt_tool_stream",
            "session.tool.input.started",
            1001.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "id": "call_stream",
                "name": "read"
            }),
        )?;
        send_json(
            &mut state,
            "evt_tool_run_start",
            "session.tool.input.started",
            1002.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "id": "call_run",
                "name": "bash"
            }),
        )?;
        send_json(
            &mut state,
            "evt_tool_run_call",
            "session.tool.called",
            1003.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "id": "call_run",
                "input": { "command": "sleep 5" },
                "executed": true
            }),
        )?;

        send_json(&mut state, "evt_fail", ty, 1004.0, data)?;

        let blocks = state.blocks();
        let run = blocks
            .iter()
            .find_map(|b| match &b.kind {
                BlockKind::ToolRun(run) => Some(run),
                _ => None,
            })
            .ok_or("expected ToolRun block")?;
        assert!(!run.live, "{ty}: ToolRun.live must be false");
        assert!(run.complete, "{ty}: ToolRun.complete must be true");
        assert_eq!(run.calls.len(), 2);
        for call in &run.calls {
            assert_eq!(call.status, ToolStatus::Error, "{ty}: {:?}", call.id);
        }
        let assistant = state
            .transcript
            .messages("ses_1")
            .iter()
            .find_map(|m| match &m.kind {
                plasma_tui_core::MessageKind::Assistant(a) => Some(a),
                _ => None,
            })
            .ok_or("expected assistant message")?;
        for part in &assistant.content {
            if let plasma_tui_core::AssistantPart::Tool(tool) = part {
                assert_eq!(tool.status, ToolStatus::Error, "{ty}: {:?}", tool.id);
                assert!(
                    matches!(tool.input, ToolInput::Ready(_)),
                    "{ty}: streaming input should settle to Ready"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn late_tool_called_does_not_resurrect_settled_or_failed_tools() -> Test {
    for (label, end_type, end_data) in [
        (
            "interrupted",
            "session.execution.interrupted",
            serde_json::json!({ "sessionID": "ses_1" }),
        ),
        (
            "step_failed",
            "session.step.failed",
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "error": { "type": "provider", "message": "boom" },
                "finish": "error",
                "cost": 0.0
            }),
        ),
        (
            "tool_failed",
            "session.tool.failed",
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "id": "call_1",
                "error": { "type": "tool", "message": "failed" },
                "executed": true
            }),
        ),
    ] {
        let mut state = ready();
        start_assistant(&mut state)?;
        send_json(
            &mut state,
            "evt_tool_start",
            "session.tool.input.started",
            1001.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "id": "call_1",
                "name": "bash"
            }),
        )?;
        send_json(&mut state, "evt_end", end_type, 1002.0, end_data)?;
        send_json(
            &mut state,
            "evt_late_called",
            "session.tool.called",
            1003.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a",
                "id": "call_1",
                "input": { "command": "echo hi" },
                "executed": true
            }),
        )?;
        let assistant = state
            .transcript
            .messages("ses_1")
            .iter()
            .find_map(|m| match &m.kind {
                plasma_tui_core::MessageKind::Assistant(a) => Some(a),
                _ => None,
            })
            .ok_or("expected assistant message")?;
        let tool = assistant
            .content
            .iter()
            .find_map(|part| match part {
                plasma_tui_core::AssistantPart::Tool(tool) if tool.id == "call_1" => Some(tool),
                _ => None,
            })
            .ok_or("expected call_1")?;
        assert_eq!(
            tool.status,
            plasma_tui_core::ToolStatus::Error,
            "{label}: late session.tool.called must not resurrect Error tool"
        );
    }
    Ok(())
}

#[test]
fn per_session_retry_status_and_progress_track_subagents_and_clear_on_idle() -> Test {
    let mut state = ready();
    update(&mut state, Msg::Tick { now: 10_000.0 });

    send_json(
        &mut state,
        "evt_child_retry",
        "session.status",
        10_000.0,
        serde_json::json!({
            "sessionID": "ses_child",
            "status": {
                "type": "retry",
                "messageID": "msg_c1",
                "attempt": 2,
                "of": 8,
                "message": "rate limited",
                "next": 15_000.0,
                "wait": 5_000.0
            }
        }),
    )?;
    assert!(state.retry_notice().is_none(), "active notice unchanged");
    assert_eq!(
        state.retry_status("ses_child"),
        Some(&plasma_tui_core::RetryStatus {
            attempt: Some(2),
            of: Some(8),
            next_at: Some(15_000.0),
            message_id: Some("msg_c1".to_string()),
        })
    );
    assert!(state.sessions.get("ses_child").is_some_and(|s| s.retrying));

    send_json(
        &mut state,
        "evt_child_busy",
        "session.status",
        12_000.0,
        serde_json::json!({ "sessionID": "ses_child", "status": { "type": "busy" } }),
    )?;
    assert!(state.retry_status("ses_child").is_none());
    assert!(state.sessions.get("ses_child").is_some_and(|s| !s.retrying));
    assert_eq!(state.last_progress("ses_child"), Some(12_000.0));

    for (id, kind, ts, data) in [
        (
            "evt_text",
            "session.text.delta",
            13_000.0,
            serde_json::json!({
                "sessionID": "ses_child",
                "assistantMessageID": "msg_c1",
                "ordinal": 0,
                "delta": "hi"
            }),
        ),
        (
            "evt_old_delta",
            "session.reasoning.delta",
            11_000.0,
            serde_json::json!({
                "sessionID": "ses_child",
                "assistantMessageID": "msg_c1",
                "ordinal": 0,
                "delta": "old"
            }),
        ),
        (
            "evt_act",
            "session.activity",
            15_000.0,
            serde_json::json!({ "sessionID": "ses_child", "text": "reading files" }),
        ),
        (
            "evt_task",
            "task.updated",
            16_000.0,
            serde_json::json!({
                "task": {
                    "id": "tsk_child",
                    "parentID": "ses_1",
                    "sessionID": "ses_child",
                    "title": "explore",
                    "status": "running",
                    "dependencies": [],
                    "background": true,
                    "time": { "created": 9_000.0, "updated": 16_000.0, "started": 9_000.0 }
                }
            }),
        ),
    ] {
        send_json(&mut state, id, kind, ts, data)?;
    }
    assert_eq!(state.last_progress("ses_child"), Some(16_000.0));

    for (label, end_kind, end_data) in [
        (
            "idle",
            "session.idle",
            serde_json::json!({ "sessionID": "ses_child" }),
        ),
        (
            "succeeded",
            "session.execution.succeeded",
            serde_json::json!({ "sessionID": "ses_child" }),
        ),
        (
            "failed",
            "session.execution.failed",
            serde_json::json!({ "sessionID": "ses_child", "error": "boom" }),
        ),
        (
            "interrupted",
            "session.execution.interrupted",
            serde_json::json!({ "sessionID": "ses_child" }),
        ),
        (
            "task_completed",
            "task.updated",
            serde_json::json!({
                "task": {
                    "id": "tsk_child",
                    "parentID": "ses_1",
                    "sessionID": "ses_child",
                    "title": "explore",
                    "status": "completed",
                    "dependencies": [],
                    "background": true,
                    "time": {
                        "created": 9_000.0,
                        "updated": 20_000.0,
                        "started": 9_000.0,
                        "completed": 20_000.0
                    }
                }
            }),
        ),
    ] {
        let mut s = ready();
        update(&mut s, Msg::Tick { now: 10_000.0 });
        send_json(
            &mut s,
            "evt_start",
            "session.execution.started",
            10_000.0,
            serde_json::json!({ "sessionID": "ses_child" }),
        )?;
        assert_eq!(s.last_progress("ses_child"), Some(10_000.0));
        send_json(
            &mut s,
            "evt_r",
            "session.status",
            11_000.0,
            serde_json::json!({
                "sessionID": "ses_child",
                "status": { "type": "retry", "attempt": 1 }
            }),
        )?;
        assert!(s.retry_status("ses_child").is_some());
        send_json(&mut s, "evt_end", end_kind, 20_000.0, end_data)?;
        assert!(
            s.retry_status("ses_child").is_none(),
            "{label}: retry_status should clear"
        );
        assert!(
            s.last_progress("ses_child").is_none(),
            "{label}: last_progress should clear"
        );
    }

    let mut s = ready();
    send_json(
        &mut s,
        "evt_r",
        "session.status",
        10_000.0,
        serde_json::json!({
            "sessionID": "ses_child",
            "status": { "type": "retry", "attempt": 3, "of": 5 }
        }),
    )?;
    assert!(s.retry_status("ses_child").is_some());
    send_json(
        &mut s,
        "evt_started",
        "session.execution.started",
        12_000.0,
        serde_json::json!({ "sessionID": "ses_child" }),
    )?;
    assert!(s.retry_status("ses_child").is_none());
    assert_eq!(s.last_progress("ses_child"), Some(12_000.0));
    Ok(())
}

#[test]
fn settings_toggle_resource_governor_and_live_events_update_footer() -> Test {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::ConfigLoaded(serde_json::from_value(serde_json::json!([
            {
                "type": "document",
                "path": "/c.toml",
                "info": {
                    "resources": {
                        "enabled": false,
                        "environment": "host",
                        "memory": "75%",
                        "cpu": "80%",
                        "persisted": true,
                        "status": {
                            "enabled": false,
                            "environment": "host",
                            "active": 0,
                            "queued": 0,
                            "mem_used_bytes": 0,
                            "mem_limit_bytes": 24_000_000_000u64,
                            "cpu_used_milli": 0,
                            "cpu_limit_milli": 8000,
                            "total_mem_bytes": 32_000_000_000u64,
                            "total_cpus": 10
                        }
                    }
                }
            }
        ]))?),
    );
    submitted(&mut state, "/settings");
    let move_to = |state: &mut plasma_tui_core::AppState, id: &str| -> Test {
        let rows = plasma_tui_core::surface_rows(
            state,
            state.overlays.top_surface().ok_or("no settings")?,
        );
        let at = rows
            .items()
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| format!("missing row {id}"))?;
        let sel = state
            .overlays
            .top_surface()
            .ok_or("no settings")?
            .selected();
        update(
            state,
            Msg::OverlayMove {
                delta: at as isize - sel as isize,
            },
        );
        Ok(())
    };

    move_to(&mut state, "res:enabled")?;
    assert_eq!(
        update(&mut state, Msg::OverlayAccept),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                enabled: Some(true),
                memory: None,
                cpu: None,
            }
        )]
    );

    move_to(&mut state, "res:memory")?;
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: 1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                enabled: None,
                memory: Some("80%".into()),
                cpu: None,
            }
        )]
    );

    move_to(&mut state, "res:cpu")?;
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: -1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                enabled: None,
                memory: None,
                cpu: Some("70%".into()),
            }
        )]
    );

    update(
        &mut state,
        Msg::ResourceSettingsSaved(Ok(plasma_protocol::ResourceSettings {
            enabled: true,
            environment: "sandbox".into(),
            memory: "80%".into(),
            cpu: "70%".into(),
            max_processes: None,
            persisted: false,
            status: Some(plasma_protocol::ResourceStatus {
                enabled: true,
                environment: "sandbox".into(),
                active: 1,
                queued: 0,
                ..Default::default()
            }),
        })),
    );
    assert!(state.notice.as_ref().is_some_and(
        |n| n.text.contains("sandbox resource governor on") && n.text.contains("session only")
    ));
    assert_eq!(state.footer().resources.as_ref().map(|r| r.active), Some(1));

    send_json(
        &mut state,
        "live:res",
        "resources.updated",
        20_000.0,
        serde_json::json!({
            "enabled": true,
            "environment": "sandbox",
            "active": 2,
            "queued": 3,
            "queued_foreground": 1,
            "queued_background": 2,
            "mem_used_bytes": 4_294_967_296u64,
            "mem_limit_bytes": 8_589_934_592u64,
            "cpu_used_milli": 2000,
            "cpu_limit_milli": 4000,
            "total_mem_bytes": 34_359_738_368u64,
            "total_cpus": 8
        }),
    )?;
    let res = state.footer().resources.ok_or("missing live resources")?;
    assert_eq!(res.active, 2);
    assert_eq!(res.queued, 3);
    assert_eq!(res.queued_foreground, 1);
    assert_eq!(res.queued_background, 2);
    Ok(())
}

#[test]
fn queued_foreground_shell_progress_tracks_and_clears_on_admission_and_completion() -> Test {
    use plasma_tui_core::BlockKind;

    let mut state = ready();
    start_assistant(&mut state)?;
    send_json(
        &mut state,
        "evt_s",
        "session.tool.input.started",
        1001.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_q",
            "name": "shell"
        }),
    )?;
    send_json(
        &mut state,
        "evt_c",
        "session.tool.called",
        1002.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_q",
            "input": { "command": "cargo test" },
            "executed": true
        }),
    )?;
    send_json(
        &mut state,
        "evt_q",
        "session.tool.progress",
        1003.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_q",
            "metadata": {
                "output": "",
                "queued": true,
                "queue_reason": "waiting for memory (4.0G / 4.0G)"
            }
        }),
    )?;

    let call = state
        .blocks()
        .into_iter()
        .find_map(|b| match &b.kind {
            BlockKind::ToolRun(run) => run.calls.first().cloned(),
            _ => None,
        })
        .ok_or("missing tool call")?;
    assert!(call.queued);
    assert_eq!(
        call.queue_reason.as_deref(),
        Some("waiting for memory (4.0G / 4.0G)")
    );

    send_json(
        &mut state,
        "evt_admit",
        "session.tool.progress",
        1004.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_q",
            "metadata": {
                "output": "running...\n",
                "queued": false
            }
        }),
    )?;
    let admitted = state
        .blocks()
        .into_iter()
        .find_map(|b| match &b.kind {
            BlockKind::ToolRun(run) => run.calls.first().cloned(),
            _ => None,
        })
        .ok_or("missing admitted call")?;
    assert!(!admitted.queued);
    assert_eq!(admitted.queue_reason, None);

    send_json(
        &mut state,
        "evt_q2",
        "session.tool.progress",
        1005.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_q",
            "metadata": { "queued": true, "queue_reason": "re-queued" }
        }),
    )?;
    send_json(
        &mut state,
        "evt_done",
        "session.tool.success",
        1006.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_q",
            "content": [{ "type": "text", "text": "ok" }],
            "metadata": { "exit": 0 },
            "executed": true
        }),
    )?;
    let done = state
        .blocks()
        .into_iter()
        .find_map(|b| match &b.kind {
            BlockKind::ToolRun(run) => run.calls.first().cloned(),
            _ => None,
        })
        .ok_or("missing done call")?;
    assert!(!done.queued);
    assert_eq!(done.queue_reason, None);
    Ok(())
}

#[test]
fn custom_budgets_step_without_teleporting_and_format_cpu_units() -> Test {
    assert_eq!(plasma_tui_core::format_cpu_budget("4"), "4 cores");
    assert_eq!(plasma_tui_core::format_cpu_budget("1"), "1 core");
    assert_eq!(plasma_tui_core::format_cpu_budget("1.5"), "1.5 cores");
    assert_eq!(plasma_tui_core::format_cpu_budget("80%"), "80%");

    let mut state = ready();
    update(
        &mut state,
        Msg::ConfigLoaded(serde_json::from_value(serde_json::json!([
            {
                "type": "document",
                "path": "/c.toml",
                "info": {
                    "compaction": { "at": 67 },
                    "resources": {
                        "enabled": true,
                        "environment": "host",
                        "memory": "8GiB",
                        "cpu": "4",
                        "persisted": true
                    }
                }
            }
        ]))?),
    );
    submitted(&mut state, "/settings");
    assert_eq!(state.settings_custom.compact_at, Some(67));
    assert_eq!(
        state.settings_custom.resource_memory.as_deref(),
        Some("8GiB")
    );
    assert_eq!(state.settings_custom.resource_cpu.as_deref(), Some("4"));

    let select_row = |state: &mut plasma_tui_core::AppState, id: &str| -> Result<(), String> {
        let surface = state.overlays.top_surface().ok_or("no settings")?.clone();
        let rows = plasma_tui_core::surface_rows(state, &surface);
        let target = rows
            .items()
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| format!("missing row {id}"))?;
        let cur = surface.selected();
        update(
            state,
            Msg::OverlayMove {
                delta: target as isize - cur as isize,
            },
        );
        Ok(())
    };

    select_row(&mut state, "compact:at")?;
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: 1 }),
        [Effect::SetCompactionAt(70)]
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: -1 }),
        [Effect::SetCompactionAt(67)]
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: -1 }),
        [Effect::SetCompactionAt(60)]
    );

    select_row(&mut state, "res:memory")?;
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: 1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                memory: Some("50%".into()),
                ..Default::default()
            }
        )]
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: 1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                memory: Some("60%".into()),
                ..Default::default()
            }
        )]
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: -1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                memory: Some("50%".into()),
                ..Default::default()
            }
        )]
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: -1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                memory: Some("8GiB".into()),
                ..Default::default()
            }
        )]
    );

    select_row(&mut state, "res:cpu")?;
    let cpu_row =
        plasma_tui_core::surface_rows(&state, state.overlays.top_surface().ok_or("no settings")?)
            .items()
            .iter()
            .find(|r| r.id == "res:cpu")
            .and_then(|r| r.detail.clone());
    assert_eq!(cpu_row.as_deref(), Some("4 cores"));
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: 1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                cpu: Some("25%".into()),
                ..Default::default()
            }
        )]
    );
    assert_eq!(
        update(&mut state, Msg::OverlaySideways { delta: -1 }),
        [Effect::SetResourceSettings(
            plasma_protocol::ResourceSettingsPatch {
                cpu: Some("4".into()),
                ..Default::default()
            }
        )]
    );

    select_row(&mut state, "setting.subagent_rows")?;
    assert!(update(&mut state, Msg::OverlaySideways { delta: 1 }).is_empty());
    assert_eq!(
        state.overlays.top(),
        Some(plasma_tui_core::Overlay::Settings)
    );

    update(&mut state, Msg::PopOverlay);
    assert_eq!(state.settings_custom, Default::default());
    Ok(())
}

#[test]
fn settings_cursor_stays_anchored_when_skill_settings_and_config_arrive_async() -> Test {
    let mut state = ready();
    submitted(&mut state, "/settings");
    let surface = state.overlays.top_surface().ok_or("settings")?.clone();
    let rows = plasma_tui_core::surface_rows(&state, &surface);
    let target = rows
        .items()
        .iter()
        .position(|r| r.id == "res:memory")
        .ok_or("res:memory")?;
    update(
        &mut state,
        Msg::OverlayMove {
            delta: target as isize - surface.selected() as isize,
        },
    );
    update(
        &mut state,
        Msg::SkillSettingsLoaded(plasma_protocol::SkillSettings {
            enabled: true,
            model: false,
        }),
    );
    let surface = state.overlays.top_surface().ok_or("settings")?;
    let rows = plasma_tui_core::surface_rows(&state, surface);
    assert_eq!(
        rows.items().get(surface.selected()).map(|r| r.id.as_str()),
        Some("res:memory")
    );

    update(
        &mut state,
        Msg::ConfigLoaded(serde_json::from_value(serde_json::json!([
            {
                "type": "document",
                "path": "/c.toml",
                "info": {
                    "resources": {
                        "enabled": true,
                        "environment": "host",
                        "memory": "75%",
                        "cpu": "80%",
                        "persisted": false
                    }
                }
            }
        ]))?),
    );
    let surface = state.overlays.top_surface().ok_or("settings")?;
    let rows = plasma_tui_core::surface_rows(&state, surface);
    assert_eq!(
        rows.items().get(surface.selected()).map(|r| r.id.as_str()),
        Some("res:memory")
    );
    assert!(
        rows.items()
            .iter()
            .any(|r| r.title == "resources (session only)")
    );
    Ok(())
}

#[test]
fn sandbox_settings_hides_host_mutations_and_defaults_to_fifty_percent() -> Test {
    let mut state = ready();
    state.sandbox = Some("alpine:3.23".into());
    state.location.info = Some(plasma_protocol::LocationInfo {
        directory: "/workspace".into(),
    });
    let effects = submitted(&mut state, "/settings");
    assert!(effects.is_empty(), "sandbox settings skips host skill RPC");
    let surface = state.overlays.top_surface().ok_or("settings")?.clone();
    let rows = plasma_tui_core::surface_rows(&state, &surface);
    let items = rows.items();
    assert!(items.iter().all(|r| !r.id.starts_with("skill:")));
    assert!(items.iter().all(|r| r.id != "compact:at"));
    assert!(
        items
            .iter()
            .any(|r| r.title == "resources (sandbox · session only)")
    );
    assert_eq!(
        items
            .iter()
            .find(|r| r.id == "res:memory")
            .and_then(|r| r.detail.as_deref()),
        Some("50%")
    );
    assert_eq!(
        items
            .iter()
            .find(|r| r.id == "res:cpu")
            .and_then(|r| r.detail.as_deref()),
        Some("50%")
    );
    let dir_idx = items
        .iter()
        .position(|r| r.id == "info:directory")
        .ok_or("directory row")?;
    update(
        &mut state,
        Msg::OverlayMove {
            delta: dir_idx as isize - surface.selected() as isize,
        },
    );
    assert!(update(&mut state, Msg::OverlayAccept).is_empty());
    assert_eq!(
        state.overlays.top(),
        Some(plasma_tui_core::Overlay::Settings)
    );
    assert!(state.composer.draft().is_empty());
    Ok(())
}

#[test]
fn startup_config_loaded_never_overwrites_newer_live_resources_until_resync() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "live:res:1",
        "resources.updated",
        10_000.0,
        serde_json::json!({
            "enabled": true,
            "environment": "host",
            "active": 2,
            "queued": 1,
            "mem_used_bytes": 4_294_967_296u64,
            "mem_limit_bytes": 8_589_934_592u64
        }),
    )?;
    update(
        &mut state,
        Msg::ConfigLoaded(serde_json::from_value(serde_json::json!([
            {
                "type": "document",
                "path": "/c.toml",
                "info": {
                    "resources": {
                        "enabled": false,
                        "environment": "host",
                        "memory": "75%",
                        "cpu": "80%",
                        "persisted": true,
                        "status": {
                            "enabled": false,
                            "environment": "host",
                            "active": 0,
                            "queued": 0
                        }
                    }
                }
            }
        ]))?),
    );
    let live = state.footer().resources.ok_or("live resources")?;
    assert!(live.enabled);
    assert_eq!(live.active, 2);
    assert_eq!(live.queued, 1);
    assert_eq!(
        state
            .location
            .config
            .resources
            .as_ref()
            .map(|r| (r.enabled, r.memory.as_str())),
        Some((true, "75%"))
    );

    let effects = send_json(
        &mut state,
        "reset:1",
        "stream.reset",
        12_000.0,
        serde_json::json!(null),
    )?;
    assert!(effects.contains(&Effect::FetchConfig));
    update(
        &mut state,
        Msg::ConfigLoaded(serde_json::from_value(serde_json::json!([
            {
                "type": "document",
                "path": "/c.toml",
                "info": {
                    "resources": {
                        "enabled": true,
                        "environment": "host",
                        "memory": "75%",
                        "cpu": "80%",
                        "persisted": true,
                        "status": {
                            "enabled": true,
                            "environment": "host",
                            "active": 0,
                            "queued": 0
                        }
                    }
                }
            }
        ]))?),
    );
    assert_eq!(state.footer().resources.map(|r| r.active), Some(0));
    Ok(())
}

#[test]
fn an_admitted_prompt_shows_attachment_notices() -> Test {
    let mut state = ready();
    submitted(&mut state, "my prompt");
    let entry = state
        .composer
        .pending()
        .next()
        .cloned()
        .ok_or("expected a pending prompt")?;
    let before = state.notice.clone();
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id: entry.client_id.clone(),
            item: Box::new(admitted_item(&entry.prompt_id, "my prompt")?),
        },
    );
    assert_eq!(state.notice, before);
    let mut item = admitted_item(&entry.prompt_id, "my prompt")?;
    item.payload.notices = vec![
        "@/w/a.bin is binary; its contents were not sent".to_string(),
        "@/w/big.log truncated to 256 KiB of 300000 bytes".to_string(),
    ];
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id: entry.client_id,
            item: Box::new(item),
        },
    );
    let text = state.notice.as_ref().map(|n| n.text.as_str()).unwrap_or("");
    assert!(text.contains("a.bin is binary"), "{text}");
    assert!(text.contains("big.log truncated"), "{text}");
    Ok(())
}

#[test]
fn a_compaction_row_changes_in_place_and_survives_a_refetch() -> Test {
    let mut state = ready();
    let page = || -> Result<Vec<SessionMessage>, Box<dyn std::error::Error>> {
        Ok(vec![user_message("msg_u", "hello", 500.0)?])
    };
    load_messages(&mut state, "ses_1", page()?);
    let report = |state: &mut plasma_tui_core::AppState, id: &str, status: &str, at: f64| {
        send_json(
            state,
            &format!("evt_{id}_{status}"),
            "session.compaction.updated",
            at,
            serde_json::json!({
                "sessionID": "ses_1",
                "message": {
                    "type": "compaction",
                    "id": id,
                    "time": { "created": at },
                    "status": status,
                    "summary": (status == "completed").then_some("the summary"),
                },
            }),
        )
    };
    let rows = |state: &plasma_tui_core::AppState| -> Vec<(CompactionState, Option<String>)> {
        state
            .blocks()
            .iter()
            .skip(1)
            .filter_map(|block| match &block.kind {
                BlockKind::Compaction { status, summary } => Some((*status, summary.clone())),
                _ => None,
            })
            .collect()
    };

    assert!(report(&mut state, "msg_c1", "running", 1_000.0)?.is_empty());
    load_messages(&mut state, "ses_1", page()?);
    assert_eq!(rows(&state), [(CompactionState::Running, None)]);
    state.transcript.append_notice("ses_1", 1_500.0, "later");
    assert!(report(&mut state, "msg_c1", "completed", 2_000.0)?.is_empty());
    assert_eq!(
        rows(&state),
        [(CompactionState::Completed, Some("the summary".to_string()))]
    );
    assert_eq!(state.transcript.messages("ses_1")[1].id, "msg_c1");

    report(&mut state, "msg_c2", "running", 3_000.0)?;
    report(&mut state, "msg_c2", "failed", 4_000.0)?;
    assert_eq!(rows(&state).last(), Some(&(CompactionState::Failed, None)));
    Ok(())
}
