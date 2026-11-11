//! Reducer behaviour: duplicates, tool grouping, the window, rejection.

mod common;

use common::{
    Test, admitted_item, assistant_message, event, load_messages, ready, send, send_json,
    submitted, user_message,
};
use plasma_protocol::SessionMessage;
use plasma_tui_core::{BlockKind, Effect, MESSAGE_WINDOW, Msg, PAGE_SIZE, ToolRunBlock, update};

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
fn stale_turn_admission_is_dropped() -> Test {
    let mut state = ready();
    let before = format!("{:?}", state.transcript.messages("ses_1"));
    let effects = update(
        &mut state,
        Msg::PromptAdmitted {
            client_id: "local-99".to_string(),
            item: Box::new(admitted_item("msg_user", "Stale")?),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(before, format!("{:?}", state.transcript.messages("ses_1")));
    assert_eq!(state.composer.outbox_len(), 0);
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
fn reasoning_is_its_own_block() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    tool(&mut state, "before", "read", 1100.0)?;
    send_json(
        &mut state,
        "evt_reasoning_started",
        "session.reasoning.started",
        1200.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0
        }),
    )?;
    send_json(
        &mut state,
        "evt_reasoning_ended",
        "session.reasoning.ended",
        1201.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "ordinal": 0,
            "text": "Consider the parser."
        }),
    )?;
    tool(&mut state, "after", "grep", 1300.0)?;
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 3);
    assert!(matches!(&blocks[0].kind, BlockKind::ToolRun(_)));
    assert!(matches!(
        &blocks[1].kind,
        BlockKind::Reasoning { text, streaming: false } if text == "Consider the parser."
    ));
    assert!(matches!(&blocks[2].kind, BlockKind::ToolRun(_)));
    assert_eq!(format!("{}", blocks[1].id), "msg_a:1");
    Ok(())
}

#[test]
fn window_trims_only_past_twice_the_window() -> Test {
    let exact: Vec<SessionMessage> = (0..400)
        .map(|index| user_message(&format!("msg_{index}"), "hello", index as f64))
        .collect::<Result<_, _>>()?;
    let mut state = ready();
    load_messages(&mut state, "ses_1", exact);
    // Twice the window is still retained.
    assert_eq!(state.transcript.len("ses_1"), 400);

    let messages: Vec<SessionMessage> = (0..401)
        .map(|index| user_message(&format!("msg_{index}"), "hello", index as f64))
        .collect::<Result<_, _>>()?;
    load_messages(&mut state, "ses_1", messages.clone());
    assert_eq!(state.transcript.len("ses_1"), MESSAGE_WINDOW);
    assert_eq!(
        state.transcript.messages("ses_1")[0].id,
        format!("msg_{}", 401 - MESSAGE_WINDOW)
    );
    assert!(state.transcript.truncated("ses_1"));

    update(
        &mut state,
        Msg::HoldTranscript {
            session_id: "ses_1".to_string(),
        },
    );
    load_messages(&mut state, "ses_1", messages);
    assert_eq!(state.transcript.len("ses_1"), 401);
    update(
        &mut state,
        Msg::ReleaseTranscript {
            session_id: "ses_1".to_string(),
        },
    );
    assert_eq!(state.transcript.len("ses_1"), MESSAGE_WINDOW);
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
    assert_eq!(state.composer.outbox_len(), 1);
    assert!(state.composer.draft().is_empty());
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 1);
    assert!(matches!(&blocks[0].kind, BlockKind::User { text } if text == "Please fix the test"));
    Ok(())
}

#[test]
fn blank_prompt_is_not_admitted() -> Test {
    let mut state = ready();
    let effects = submitted(&mut state, "   ");
    assert!(effects.is_empty());
    assert_eq!(state.composer.draft(), "   ");
    assert!(state.transcript.is_empty("ses_1"));
    Ok(())
}

#[test]
fn pages_are_twenty_messages_from_the_newest() -> Test {
    let messages: Vec<SessionMessage> = (0..45)
        .map(|index| user_message(&format!("msg_{index}"), "hello", index as f64))
        .collect::<Result<_, _>>()?;
    let mut state = ready();
    load_messages(&mut state, "ses_1", messages);
    assert_eq!(state.transcript.page_size(), PAGE_SIZE);
    assert_eq!(state.transcript.page("ses_1", 0).len(), 20);
    assert_eq!(state.transcript.page("ses_1", 1).len(), 20);
    assert_eq!(state.transcript.page("ses_1", 2).len(), 5);
    assert_eq!(state.transcript.page("ses_1", 0)[0].id, "msg_25");
    Ok(())
}

#[test]
fn emission_is_last_fifty_plus_the_whole_last_turn() -> Test {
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
    assert_eq!(emission.omitted, 100);
    assert_eq!(emission.omitted_line(), Some(plasma_tui_core::OMITTED_LINE));
    assert_eq!(emission.blocks.len(), 81);
    assert!(matches!(&emission.blocks[0].kind, BlockKind::User { text } if text == "latest turn"));
    Ok(())
}

#[test]
fn an_unknown_tool_id_is_ignored() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    let effects = send_json(
        &mut state,
        "evt_late_tool",
        "session.tool.called",
        1100.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "missing",
            "input": {},
            "executed": true
        }),
    )?;
    assert!(effects.is_empty());
    assert!(state.blocks().is_empty());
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
fn tool_run_summary_counts_kinds_and_duration() -> Test {
    let mut state = ready();
    start_assistant(&mut state)?;
    tool(&mut state, "one", "read", 1100.0)?;
    tool(&mut state, "two", "grep", 1110.0)?;
    let blocks = state.blocks();
    let BlockKind::ToolRun(ToolRunBlock {
        calls,
        started,
        completed,
        ..
    }) = &blocks[0].kind
    else {
        return Err("expected a tool run".into());
    };
    assert_eq!(calls.len(), 2);
    assert_eq!(blocks[0].id.to_string(), "msg_a:0");
    assert!(started.is_some());
    assert!(completed.is_some());
    Ok(())
}

#[test]
fn config_loaded_applies_the_last_document() -> Test {
    let mut state = ready();
    let entries: Vec<plasma_protocol::ConfigEntry> = serde_json::from_value(serde_json::json!([{
        "type": "document",
        "path": "/home/operator/.config/plasma/plasma.json",
        "info": {
            "default_agent": "build",
            "model": "anthropic/claude-sonnet-4-6"
        }
    }]))?;
    update(&mut state, Msg::ConfigLoaded(entries));
    assert!(state.location.config.loaded);
    assert_eq!(
        state.location.config.default_agent.as_deref(),
        Some("build")
    );
    assert_eq!(
        state.location.config.model.as_deref(),
        Some("anthropic/claude-sonnet-4-6")
    );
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
    send_json(
        &mut state,
        "evt_retry",
        "session.status",
        1001.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "status": { "type": "retry", "attempt": 1, "of": 8, "message": "limited", "next": 2000, "wait": 3500 }
        }),
    )?;
    assert!(state.sessions.is_running("ses_1"));
    assert_eq!(
        state.notice.as_ref().map(|n| n.text.as_str()),
        Some("retrying in 4s · attempt 1 of 8 · /retry now: limited")
    );
    send_json(
        &mut state,
        "evt_idle",
        "session.status",
        1002.0,
        serde_json::json!({ "sessionID": "ses_1", "status": { "type": "idle" } }),
    )?;
    assert!(!state.sessions.is_running("ses_1"));
    Ok(())
}

fn fresh() -> plasma_tui_core::AppState {
    let mut state = plasma_tui_core::AppState::default();
    update(
        &mut state,
        Msg::Connection {
            status: plasma_tui_core::ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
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
    assert_eq!(state.creating.as_deref(), Some("Start the refactor"));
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
    assert!(submitted(&mut state, "ls -la").is_empty());
    assert_eq!(state.active_session(), None);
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
    assert_eq!(state.composer.outbox_len(), 1);
    let messages = state.transcript.messages("ses_new");
    assert_eq!(messages.len(), 1);
    assert_eq!(&messages[0].id, client_id);
    assert!(messages[0].local);
    Ok(())
}

#[test]
fn a_created_session_keeps_text_typed_while_the_create_was_in_flight() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    state.composer.editor_mut().insert("and then run the tests");
    let effects = update(
        &mut state,
        Msg::SessionCreated {
            info: Box::new(common::session_info("ses_new", None, "", 1000.0, 0.0)?),
            text: "Start the refactor".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "and then run the tests");
    assert!(matches!(
        effects.last(),
        Some(Effect::AdmitPrompt { text, .. }) if text == "Start the refactor"
    ));
    Ok(())
}

#[test]
fn a_failed_create_restores_the_prompt_and_surfaces_the_error() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    state.sessions.begin();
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
    assert!(
        state.sessions.loading(),
        "the session list read is untouched"
    );
    assert_eq!(state.sessions.error(), None);
    assert_eq!(state.active_session(), None);
    assert!(matches!(
        update(&mut state, Msg::SubmitPrompt).as_slice(),
        [Effect::CreateSession { text, .. }] if text == "Start the refactor"
    ));
    assert_eq!(state.notice, None);
    Ok(())
}

#[test]
fn a_failed_create_keeps_a_newer_draft() -> Test {
    let mut state = fresh();
    submitted(&mut state, "Start the refactor");
    state.composer.set_draft("something else");
    update(
        &mut state,
        Msg::SessionCreateFailed {
            text: "Start the refactor".to_string(),
            message: "server unreachable".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "something else");
    assert!(
        state
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str())
            .is_some_and(|notice| notice.ends_with("server unreachable"))
    );
    Ok(())
}

#[test]
fn session_idle_clears_the_running_state() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_busy",
        "session.status",
        1000.0,
        serde_json::json!({ "sessionID": "ses_1", "status": { "type": "busy" } }),
    )?;
    assert!(state.sessions.is_running("ses_1"));
    send_json(
        &mut state,
        "evt_idle",
        "session.idle",
        1001.0,
        serde_json::json!({ "sessionID": "ses_1" }),
    )?;
    assert!(!state.sessions.is_running("ses_1"));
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
    let message = state
        .transcript
        .message("ses_1", "msg_gui")
        .ok_or("expected the delivered prompt")?;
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
fn this_clients_own_delivery_adds_no_second_row() -> Test {
    let mut state = ready();
    submitted(&mut state, "mine");
    let prompt_id = state
        .composer
        .pending()
        .next()
        .map(|entry| entry.prompt_id.clone())
        .ok_or("expected a pending prompt")?;
    let effects = common::send_json(
        &mut state,
        "evt_delivered_own",
        "session.inbox.delivered",
        2001.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": prompt_id }),
    )?;
    assert!(effects.is_empty());
    assert_eq!(state.transcript.messages("ses_1").len(), 1);
    Ok(())
}

#[test]
fn another_processes_prompt_with_the_same_client_id_is_not_ours() -> Test {
    let mut state = ready();
    state.composer.set_process("aaa".to_string());
    submitted(&mut state, "mine");
    let client_id = state
        .composer
        .pending()
        .next()
        .map(|entry| entry.client_id.clone())
        .ok_or("expected a pending prompt")?;
    let theirs = plasma_tui_core::prompt::prompt_id("bbb", &client_id);
    common::send_json(
        &mut state,
        "evt_enqueued_theirs",
        "session.inbox.enqueued",
        2000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "inboxID": theirs,
            "item": { "type": "user", "payload": { "text": "theirs" }, "delivery": "steer" }
        }),
    )?;
    common::send_json(
        &mut state,
        "evt_delivered_theirs",
        "session.inbox.delivered",
        2001.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": theirs }),
    )?;
    assert!(
        state.transcript.message("ses_1", &theirs).is_some(),
        "the other client's prompt shows on delivery"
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
    assert!(
        state.transcript.message("ses_new", &prompt_id).is_some(),
        "an empty page read before delivery must not drop the admitted prompt"
    );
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
fn a_delivery_without_its_enqueue_reads_the_page() -> Test {
    let mut state = ready();
    let effects = common::send_json(
        &mut state,
        "evt_delivered_unknown",
        "session.inbox.delivered",
        2001.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": "msg_elsewhere" }),
    )?;
    assert!(matches!(
        effects.as_slice(),
        [Effect::FetchMessages { session_id, cursor: None, .. }] if session_id == "ses_1"
    ));
    Ok(())
}

#[test]
fn screen_commands_switch_the_screen_without_a_session() {
    use plasma_tui_core::{AppState, ScreenMode};
    let mut state = AppState::default();
    assert_eq!(
        submitted(&mut state, "/mode"),
        vec![Effect::SetScreen { mode: None }]
    );
    assert!(state.composer.draft().is_empty());
    assert_eq!(
        submitted(&mut state, "/inline"),
        vec![Effect::SetScreen {
            mode: Some(ScreenMode::Inline)
        }]
    );
    assert_eq!(
        submitted(&mut state, "/mode fullscreen"),
        vec![Effect::SetScreen {
            mode: Some(ScreenMode::Fullscreen)
        }]
    );
    assert!(submitted(&mut state, "/mode sideways").is_empty());
    assert!(
        state
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str())
            .is_some_and(|notice| notice.contains("fullscreen or inline"))
    );
    assert!(state.composer.draft().is_empty());
}

#[test]
fn a_shell_draft_named_like_a_screen_command_stays_a_shell_command() {
    let mut state = ready();
    state.composer.set_mode(plasma_tui_core::Mode::Shell);
    let effects = submitted(&mut state, "/mode");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SetScreen { .. })),
        "{effects:?}"
    );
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

#[test]
fn a_goal_line_shows_its_description_and_refreshes_the_session() -> Test {
    let mut state = ready();
    common::send_json(
        &mut state,
        "evt_goal_enqueued",
        "session.inbox.enqueued",
        2000.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "inboxID": "msg_goal",
            "item": {
                "type": "synthetic",
                "payload": {
                    "text": "Session goal: ship\n\nWork toward it until done.",
                    "description": "Goal set: ship",
                    "metadata": { "goal": "start", "source": "goal" }
                }
            }
        }),
    )?;
    let effects = common::send_json(
        &mut state,
        "evt_goal_delivered",
        "session.inbox.delivered",
        2001.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": "msg_goal" }),
    )?;
    assert!(
        effects.contains(&Effect::FetchSession {
            session_id: "ses_1".to_string()
        }),
        "{effects:?}"
    );
    let blocks = state.blocks();
    assert!(
        matches!(&blocks[..], [b] if matches!(&b.kind, plasma_tui_core::BlockKind::System { text } if text == "Goal set: ship")),
        "{blocks:?}"
    );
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
fn agent_notices_land_above_a_queued_prompt() -> Test {
    let mut state = ready();
    submitted(&mut state, "my prompt");
    let client_id = state
        .composer
        .pending()
        .next()
        .map(|entry| entry.client_id.clone())
        .ok_or("expected a pending prompt")?;
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id,
            item: Box::new(admitted_item("msg_mine", "my prompt")?),
        },
    );
    notice(&mut state, "msg_n1", 2000.0)?;
    notice(&mut state, "msg_n2", 2001.0)?;
    assert_eq!(order(&state), ["msg_n1", "msg_n2", "msg_mine"]);
    Ok(())
}

#[test]
fn a_delivered_prompt_releases_its_place_and_replies_follow_it() -> Test {
    let mut state = ready();
    submitted(&mut state, "my prompt");
    let client_id = state
        .composer
        .pending()
        .next()
        .map(|entry| entry.client_id.clone())
        .ok_or("expected a pending prompt")?;
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id,
            item: Box::new(admitted_item("msg_mine", "my prompt")?),
        },
    );
    notice(&mut state, "msg_n1", 2000.0)?;
    send_json(
        &mut state,
        "evt_del_mine",
        "session.inbox.delivered",
        2002.0,
        serde_json::json!({ "sessionID": "ses_1", "inboxID": "msg_mine" }),
    )?;
    notice(&mut state, "msg_n2", 2003.0)?;
    assert_eq!(order(&state), ["msg_n1", "msg_mine", "msg_n2"]);
    Ok(())
}

#[test]
fn a_local_prompt_stays_last_until_its_admission() -> Test {
    let mut state = ready();
    submitted(&mut state, "typed while agents run");
    notice(&mut state, "msg_n1", 2000.0)?;
    let ids = order(&state);
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0], "msg_n1");
    let last = state
        .transcript
        .messages("ses_1")
        .last()
        .ok_or("expected a last message")?;
    assert!(last.local);
    Ok(())
}

#[test]
fn a_page_read_keeps_an_undelivered_prompt_below_new_messages() -> Test {
    let mut state = ready();
    submitted(&mut state, "queued");
    let client_id = state
        .composer
        .pending()
        .next()
        .map(|entry| entry.client_id.clone())
        .ok_or("expected a pending prompt")?;
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id,
            item: Box::new(admitted_item("msg_mine", "queued")?),
        },
    );
    load_messages(
        &mut state,
        "ses_1",
        vec![
            assistant_message("msg_a", 3000.0, "earlier answer")?,
            user_message("msg_old", "older", 2999.0)?,
        ],
    );
    let ids = order(&state);
    assert_eq!(ids.last().map(String::as_str), Some("msg_mine"), "{ids:?}");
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
