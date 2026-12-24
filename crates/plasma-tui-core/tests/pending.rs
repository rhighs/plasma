mod common;

use common::{
    Test, assistant_message, load_messages, ready, send_json, send_receipt, submitted, user_message,
};
use plasma_protocol::{InputIntent, InputReceipt, InputState};
use plasma_tui_core::{Effect, Msg, prompt::PendingPhase, update};

fn completed_assistant(
    id: &str,
    created: f64,
    text: &str,
) -> Result<plasma_protocol::SessionMessage, Box<dyn std::error::Error>> {
    let mut message = assistant_message(id, created, text)?;
    if let plasma_protocol::SessionMessage::Assistant(message) = &mut message {
        message.time.completed = Some(created + 1.0);
    }
    Ok(message)
}

fn receipt(id: &str, state: InputState, revision: u64) -> InputReceipt {
    InputReceipt {
        session_id: "ses_1".into(),
        request_id: id.into(),
        revision,
        intent: InputIntent::Steer,
        state,
        admission: None,
        actual_delivery: None,
        message_id: Some(id.into()),
        turn_id: Some("turn_1".into()),
        first_step_id: None,
        reason: None,
    }
}

fn busy() -> Result<plasma_tui_core::AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_busy",
        "session.status",
        999.0,
        serde_json::json!({ "sessionID": "ses_1", "status": { "type": "busy" } }),
    )?;
    Ok(state)
}

#[test]
fn idle_prompt_skips_the_pending_stack() -> Test {
    let mut state = ready();
    submitted(&mut state, "hello");
    assert!(state.pending_prompts().is_empty());
    assert_eq!(state.blocks().len(), 1);
    Ok(())
}

#[test]
fn acceptance_and_assignment_are_not_consumption_and_intent_is_snapshotted() -> Test {
    let mut state = busy()?;
    assert_eq!(state.composer.delivery(), InputIntent::Steer);
    let effects = submitted(&mut state, "first prompt");
    let [
        Effect::AdmitPrompt {
            prompt_id,
            intent,
            client_id,
            ..
        },
    ] = effects.as_slice()
    else {
        return Err("missing admission effect".into());
    };
    assert_eq!(*intent, InputIntent::Steer);
    assert_eq!(state.pending_prompts()[0].phase, PendingPhase::Submitting);
    let item = serde_json::from_value(serde_json::json!({
        "id": prompt_id, "sessionID": "ses_1", "type": "user", "payload": {"text": "first prompt"}, "delivery": "steer",
        "time": {"created": 1000.0}
    }))?;
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id: client_id.clone(),
            item: Box::new(item),
        },
    );
    assert!(state.blocks().is_empty());
    state.composer.set_delivery(InputIntent::Queue);
    assert_eq!(state.composer.delivery(), InputIntent::Queue);
    assert_eq!(state.pending_prompts()[0].intent, InputIntent::Steer);
    let queued = submitted(&mut state, "later prompt");
    assert!(matches!(
        queued.as_slice(),
        [Effect::AdmitPrompt {
            intent: InputIntent::Queue,
            ..
        }]
    ));
    send_receipt(&mut state, &receipt(prompt_id, InputState::Delivered, 2));
    assert_eq!(state.pending_prompts()[0].label, "preparing");
    let consumed = receipt(prompt_id, InputState::Consumed, 3);
    send_receipt(&mut state, &consumed);
    assert_eq!(state.pending_prompts()[0].label, "checking delivery");
    assert!(state.blocks().is_empty());
    let mut consumed = consumed;
    consumed.first_step_id = Some("step_1".into());
    consumed.revision = 4;
    send_receipt(&mut state, &consumed);
    send_receipt(&mut state, &consumed);
    assert_eq!(state.blocks().len(), 1);
    assert_eq!(state.pending_prompts().len(), 1);
    assert_eq!(state.pending_prompts()[0].text, "later prompt");
    Ok(())
}

#[test]
fn receipt_before_admission_and_history_keeps_one_copy() -> Test {
    let mut state = busy()?;
    let effects = submitted(&mut state, "do not duplicate");
    let [
        Effect::AdmitPrompt {
            prompt_id,
            client_id,
            ..
        },
    ] = effects.as_slice()
    else {
        return Err("missing admission".into());
    };
    let mut consumed = receipt(prompt_id, InputState::Consumed, 3);
    consumed.first_step_id = Some("step_1".into());
    send_receipt(&mut state, &consumed);
    let wire = serde_json::json!({
        "id": prompt_id, "sessionID": "ses_1", "type": "user", "text": "do not duplicate", "time": {"created": 1000.0}
    });
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id: client_id.clone(),
            item: Box::new(serde_json::from_value(serde_json::json!({
                "id": prompt_id, "sessionID": "ses_1", "type": "user", "payload": {"text": "do not duplicate"}, "delivery": "steer", "time": {"created": 1000.0}
            }))?),
        },
    );
    send_json(
        &mut state,
        "late_enqueue",
        "session.inbox.enqueued",
        1001.0,
        serde_json::json!({
            "sessionID": "ses_1", "inboxID": prompt_id,
            "item": { "type": "user", "payload": { "text": "do not duplicate" }, "delivery": "steer" }
        }),
    )?;
    let generation = state
        .message_fetches
        .get("ses_1")
        .copied()
        .unwrap_or_default();
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            messages: vec![serde_json::from_value(wire)?],
            cursor: None,
            generation,
        },
    );
    send_receipt(&mut state, &receipt(prompt_id, InputState::Admitted, 1));
    assert_eq!(state.blocks().len(), 1);
    assert!(state.pending_prompts().is_empty());
    Ok(())
}

#[test]
fn remote_receipt_before_content_is_reapplied() -> Test {
    let mut state = busy()?;
    let mut consumed = receipt("msg_remote", InputState::Consumed, 4);
    consumed.first_step_id = Some("step_1".into());
    send_receipt(&mut state, &consumed);
    send_json(
        &mut state,
        "remote",
        "session.inbox.enqueued",
        1000.0,
        serde_json::json!({
            "sessionID": "ses_1", "inboxID": "msg_remote",
            "item": { "type": "user", "payload": { "text": "remote full text" }, "delivery": "steer" }
        }),
    )?;
    assert_eq!(state.blocks().len(), 1);
    assert!(state.pending_prompts().is_empty());
    Ok(())
}

#[test]
fn actual_delivery_wins_and_history_does_not_promote_pending() -> Test {
    let mut state = busy()?;
    let effects = submitted(&mut state, "still pending");
    let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
        return Err("missing admission".into());
    };
    let mut queued = receipt(prompt_id, InputState::Admitted, 1);
    queued.actual_delivery = Some(plasma_protocol::InputDelivery::NextTurn);
    send_receipt(&mut state, &queued);
    let generation = state
        .message_fetches
        .get("ses_1")
        .copied()
        .unwrap_or_default();
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            messages: vec![serde_json::from_value(serde_json::json!({
                "type": "user", "id": prompt_id, "text": "still pending", "time": { "created": 1000.0 }
            }))?],
            cursor: None,
            generation,
        },
    );
    assert!(state.blocks().is_empty());
    assert_eq!(state.pending_prompts().len(), 1);
    assert_eq!(state.pending_prompts()[0].label, "queued next turn");
    Ok(())
}

fn history(
    state: &mut plasma_tui_core::AppState,
    ids: &[&str],
) -> Result<Vec<Effect>, Box<dyn std::error::Error>> {
    let messages = ids
        .iter()
        .map(|id| {
            serde_json::from_value(serde_json::json!({
                "type": "user", "id": id, "text": id, "time": { "created": 1000.0 }
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let generation = state
        .message_fetches
        .get("ses_1")
        .copied()
        .unwrap_or_default();
    Ok(update(
        state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            messages,
            cursor: None,
            generation,
        },
    ))
}

#[test]
fn internal_message_id_never_becomes_the_transcript_id() -> Test {
    let mut state = busy()?;
    let effects = submitted(&mut state, "distinct ids");
    let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
        return Err("missing admission".into());
    };
    let mut pending = receipt(prompt_id, InputState::Delivered, 1);
    pending.message_id = Some("internal_message".into());
    send_receipt(&mut state, &pending);
    history(&mut state, &[prompt_id])?;
    assert!(state.blocks().is_empty());
    pending.state = InputState::Consumed;
    pending.first_step_id = Some("step_1".into());
    pending.revision = 2;
    send_receipt(&mut state, &pending);
    assert!(state.transcript.message("ses_1", prompt_id).is_some());
    assert!(
        state
            .transcript
            .message("ses_1", "internal_message")
            .is_none()
    );
    history(&mut state, &[prompt_id])?;
    assert_eq!(state.blocks().len(), 1);
    assert!(state.pending_prompts().is_empty());
    Ok(())
}

#[test]
fn fresh_history_is_visible_until_receipts_demote_it_and_legacy_stays_visible() -> Test {
    let mut state = busy()?;
    history(&mut state, &["persisted_pending", "legacy"])?;
    assert_eq!(state.blocks().len(), 2);
    let mut pending = receipt("persisted_pending", InputState::Delivered, 1);
    pending.message_id = Some("internal_message".into());
    send_receipt(&mut state, &pending);
    assert_eq!(state.blocks().len(), 1);
    assert_eq!(state.pending_prompts().len(), 1);
    assert_eq!(state.pending_prompts()[0].text, "persisted_pending");
    history(&mut state, &["persisted_pending", "legacy"])?;
    assert_eq!(state.blocks().len(), 1);
    pending.state = InputState::Consumed;
    pending.first_step_id = Some("step_1".into());
    pending.revision = 2;
    send_receipt(&mut state, &pending);
    history(&mut state, &["persisted_pending", "legacy"])?;
    assert_eq!(state.blocks().len(), 2);
    assert!(state.pending_prompts().is_empty());
    Ok(())
}

#[test]
fn rejected_or_cancelled_persisted_user_never_returns_and_retry_keeps_attachments() -> Test {
    for terminal in [InputState::Rejected, InputState::Cancelled] {
        let mut state = busy()?;
        state
            .composer
            .attach_file("note.txt".into(), "/work/note.txt".into());
        let effects = submitted(&mut state, "keep @note.txt attachment");
        let [
            Effect::AdmitPrompt {
                prompt_id,
                files: attached,
                ..
            },
        ] = effects.as_slice()
        else {
            return Err("missing admission".into());
        };
        history(&mut state, &[prompt_id])?;
        send_receipt(&mut state, &receipt(prompt_id, terminal, 2));
        history(&mut state, &[prompt_id])?;
        assert!(state.pending_prompts().is_empty());
        let messages = state.transcript.messages("ses_1");
        assert_eq!(messages.len(), 1);
        let plasma_tui_core::transcript::MessageKind::Rejected { files, .. } = &messages[0].kind
        else {
            return Err("missing failure row".into());
        };
        assert_eq!(files, attached);
        assert_eq!(files.len(), 1);
        let rejection_id = messages[0].id.clone();
        assert!(
            matches!(update(&mut state, Msg::RetryPrompt { rejection_id }).as_slice(),
            [Effect::AdmitPrompt { files, .. }] if files == attached)
        );
    }
    Ok(())
}

#[test]
fn remote_rejection_demotes_existing_history_and_survives_refresh() -> Test {
    for terminal in [InputState::Rejected, InputState::Cancelled] {
        let mut state = busy()?;
        history(&mut state, &["remote_rejected"])?;
        send_receipt(&mut state, &receipt("remote_rejected", terminal, 1));
        history(&mut state, &["remote_rejected"])?;
        send_receipt(&mut state, &receipt("remote_rejected", terminal, 1));
        let messages = state.transcript.messages("ses_1");
        assert_eq!(messages.len(), 1);
        assert!(matches!(
            messages[0].kind,
            plasma_tui_core::transcript::MessageKind::Rejected { .. }
        ));
        assert!(state.pending_prompts().is_empty());
    }
    Ok(())
}

#[test]
fn queue_order_merges_remote_and_local_chronologically_not_by_id() -> Test {
    let mut state = busy()?;
    state.composer.set_delivery(InputIntent::Queue);
    send_json(
        &mut state,
        "remote_first",
        "session.inbox.enqueued",
        900.0,
        serde_json::json!({
            "sessionID": "ses_1", "inboxID": "z_earlier",
            "item": { "type": "user", "payload": { "text": "earlier remote" }, "delivery": "queue" }
        }),
    )?;
    let local = submitted(&mut state, "later local");
    let [Effect::AdmitPrompt { prompt_id, .. }] = local.as_slice() else {
        return Err("missing admission".into());
    };
    send_json(
        &mut state,
        "local_echo",
        "session.inbox.enqueued",
        1000.0,
        serde_json::json!({
            "sessionID": "ses_1", "inboxID": prompt_id,
            "item": { "type": "user", "payload": { "text": "later local" }, "delivery": "queue" }
        }),
    )?;
    send_json(
        &mut state,
        "remote_last",
        "session.inbox.enqueued",
        1100.0,
        serde_json::json!({
            "sessionID": "ses_1", "inboxID": "a_later",
            "item": { "type": "user", "payload": { "text": "last remote" }, "delivery": "queue" }
        }),
    )?;
    let pending = state.pending_prompts();
    assert_eq!(
        pending
            .iter()
            .map(|prompt| prompt.text.as_str())
            .collect::<Vec<_>>(),
        ["earlier remote", "later local", "last remote"]
    );
    Ok(())
}

#[test]
fn history_before_consumption_reveals_the_original_prompt_slot_once() -> Test {
    for local in [true, false] {
        let mut state = busy()?;
        state.screen = plasma_tui_core::config::ScreenMode::Inline;
        let effects = if local {
            submitted(&mut state, "pending prompt")
        } else {
            Vec::new()
        };
        let id = match effects.as_slice() {
            [Effect::AdmitPrompt { prompt_id, .. }] => prompt_id.as_str(),
            [] => "remote_prompt",
            _ => return Err("unexpected submission".into()),
        };
        let messages = vec![
            completed_assistant("previous", 3000.0, "earlier history")?,
            user_message(id, "pending prompt", 1000.0)?,
            completed_assistant("answer", 2000.0, "the answer")?,
        ];
        load_messages(&mut state, "ses_1", messages.clone());
        let mut pending = receipt(id, InputState::Admitted, 1);
        pending.actual_delivery = Some(plasma_protocol::InputDelivery::NextTurn);
        send_receipt(&mut state, &pending);
        for _ in 0..2 {
            load_messages(&mut state, "ses_1", messages.clone());
            assert_eq!(state.pending_prompts().len(), 1);
            assert_eq!(state.pending_prompts()[0].label, "queued next turn");
            assert_eq!(
                state
                    .transcript
                    .messages("ses_1")
                    .iter()
                    .map(|message| message.id.as_str())
                    .collect::<Vec<_>>(),
                ["previous", id, "answer"]
            );
            let blocks = state.blocks();
            assert_eq!(
                blocks
                    .iter()
                    .map(|block| block.id.message_id.as_str())
                    .collect::<Vec<_>>(),
                ["previous", "answer"]
            );
            assert!(blocks.iter().all(|block| !block.complete));
            assert!(state.emission().is_none());
        }
        let mut consumed = receipt(id, InputState::Consumed, 2);
        send_receipt(&mut state, &consumed);
        assert_eq!(state.pending_prompts().len(), 1);
        assert!(state.emission().is_none());
        consumed.first_step_id = Some("step_1".into());
        consumed.revision = 3;
        send_receipt(&mut state, &consumed);
        let mut block_ids = None;
        for refresh in 0..3 {
            if refresh > 0 {
                load_messages(&mut state, "ses_1", messages.clone());
            }
            if refresh == 2 {
                send_receipt(&mut state, &consumed);
            }
            let blocks = state.blocks();
            let ids = blocks
                .iter()
                .map(|block| block.id.clone())
                .collect::<Vec<_>>();
            assert_eq!(block_ids.get_or_insert_with(|| ids.clone()), &ids);
            assert_eq!(
                blocks
                    .iter()
                    .map(|block| block.id.message_id.as_str())
                    .collect::<Vec<_>>(),
                ["previous", id, "answer"]
            );
            assert!(blocks.iter().all(|block| block.complete));
            assert!(state.pending_prompts().is_empty());
            assert_eq!(
                state
                    .emission()
                    .ok_or("missing history emission")?
                    .blocks
                    .iter()
                    .map(|block| block.id.message_id.as_str())
                    .collect::<Vec<_>>(),
                ["previous", id, "answer"]
            );
        }
    }
    Ok(())
}

#[test]
fn local_pending_blocks_inline_commit_before_its_history_slot_is_known() -> Test {
    let mut state = busy()?;
    state.screen = plasma_tui_core::config::ScreenMode::Inline;
    let effects = submitted(&mut state, "waiting for receipt");
    let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
        return Err("missing admission".into());
    };
    load_messages(
        &mut state,
        "ses_1",
        vec![completed_assistant("answer", 2000.0, "arrived first")?],
    );
    assert_eq!(state.blocks().len(), 1);
    assert!(!state.blocks()[0].complete);
    assert!(state.emission().is_none());
    assert!(state.transcript.blocks("ses_1", true)[0].complete);
    load_messages(
        &mut state,
        "ses_1",
        vec![
            user_message(prompt_id, "waiting for receipt", 1000.0)?,
            completed_assistant("answer", 2000.0, "arrived first")?,
        ],
    );
    assert_eq!(state.blocks().len(), 1);
    assert!(!state.blocks()[0].complete);
    let mut consumed = receipt(prompt_id, InputState::Consumed, 1);
    consumed.first_step_id = Some("step_1".into());
    send_receipt(&mut state, &consumed);
    let blocks = state.blocks();
    assert_eq!(
        blocks
            .iter()
            .map(|block| block.id.message_id.as_str())
            .collect::<Vec<_>>(),
        [prompt_id, "answer"]
    );
    assert!(blocks.iter().all(|block| block.complete));
    Ok(())
}

#[test]
fn pending_history_refresh_keeps_the_streamed_answer() -> Test {
    let mut state = busy()?;
    let effects = submitted(&mut state, "stream this");
    let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
        return Err("missing admission".into());
    };
    let messages = vec![user_message(prompt_id, "stream this", 1000.0)?];
    load_messages(&mut state, "ses_1", messages.clone());
    send_json(
        &mut state,
        "stream_step",
        "session.step.started",
        2000.0,
        serde_json::json!({
            "sessionID": "ses_1", "assistantMessageID": "answer",
            "agent": "build", "model": { "id": "m", "providerID": "p" },
            "started": 2000.0
        }),
    )?;
    send_json(
        &mut state,
        "stream_text",
        "session.text.started",
        2001.0,
        serde_json::json!({
            "sessionID": "ses_1", "assistantMessageID": "answer", "ordinal": 0
        }),
    )?;
    send_json(
        &mut state,
        "stream_delta",
        "session.text.delta",
        2002.0,
        serde_json::json!({
            "sessionID": "ses_1", "assistantMessageID": "answer", "ordinal": 0,
            "delta": "keep the streamed answer"
        }),
    )?;
    load_messages(&mut state, "ses_1", messages);
    let mut consumed = receipt(prompt_id, InputState::Consumed, 1);
    consumed.first_step_id = Some("step_1".into());
    send_receipt(&mut state, &consumed);
    let blocks = state.blocks();
    assert_eq!(
        blocks
            .iter()
            .map(|block| block.id.message_id.as_str())
            .collect::<Vec<_>>(),
        [prompt_id, "answer"]
    );
    assert!(matches!(
        &blocks[1].kind,
        plasma_tui_core::BlockKind::Text { text, .. } if text == "keep the streamed answer"
    ));
    Ok(())
}

#[test]
fn a_direct_prompt_confirmed_queued_does_not_show_starting_after_idle() -> Test {
    let mut state = ready();
    let effects = submitted(&mut state, "queued before busy arrived");
    let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
        return Err("missing admission".into());
    };
    assert!(state.starting_turn().is_some());
    let mut queued = receipt(prompt_id, InputState::Admitted, 1);
    queued.admission = Some(plasma_protocol::InputAdmission::Queued);
    send_receipt(&mut state, &queued);
    for status in ["busy", "idle"] {
        send_json(
            &mut state,
            status,
            "session.status",
            1200.0,
            serde_json::json!({ "sessionID": "ses_1", "status": { "type": status } }),
        )?;
    }
    assert!(!state.sessions.is_running("ses_1"));
    assert_eq!(state.composer.pending().count(), 1);
    assert!(state.starting_turn().is_none());
    Ok(())
}

fn step(
    state: &mut plasma_tui_core::AppState,
    id: &str,
    started: f64,
) -> Result<(), Box<dyn std::error::Error>> {
    send_json(
        state,
        &format!("evt_{id}"),
        "session.step.started",
        started,
        serde_json::json!({
            "sessionID": "ses_1", "assistantMessageID": id,
            "agent": "build", "model": { "id": "m", "providerID": "p" },
            "started": started
        }),
    )?;
    Ok(())
}

fn message_ids(state: &plasma_tui_core::AppState) -> Vec<String> {
    state
        .transcript
        .messages("ses_1")
        .iter()
        .map(|message| message.id.clone())
        .collect()
}

#[test]
fn a_consumed_steer_sits_before_the_step_that_answers_it() -> Test {
    for local in [true, false] {
        let mut state = busy()?;
        step(&mut state, "first", 1100.0)?;
        let id = if local {
            let effects = submitted(&mut state, "steer me");
            let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
                return Err("missing admission".into());
            };
            prompt_id.clone()
        } else {
            send_json(
                &mut state,
                "remote",
                "session.inbox.enqueued",
                1150.0,
                serde_json::json!({
                    "sessionID": "ses_1", "inboxID": "remote_steer",
                    "item": { "type": "user", "payload": { "text": "steer me" }, "delivery": "steer" }
                }),
            )?;
            "remote_steer".to_string()
        };
        step(&mut state, "answer", 1200.0)?;
        update(&mut state, Msg::Tick { now: 1300.0 });
        let mut consumed = receipt(&id, InputState::Consumed, 3);
        consumed.first_step_id = Some("answer".into());
        send_receipt(&mut state, &consumed);
        assert_eq!(message_ids(&state), ["first", id.as_str(), "answer"]);
    }
    Ok(())
}

#[test]
fn inline_compact_groups_consecutive_tool_runs_and_still_holds_when_awaiting_input() -> Test {
    let tool_msg = |id: &str,
                    call_id: &str,
                    created: f64|
     -> Result<plasma_protocol::SessionMessage, serde_json::Error> {
        serde_json::from_value(serde_json::json!({
            "type": "assistant",
            "id": id,
            "agent": "build",
            "model": { "id": "m", "providerID": "p" },
            "time": { "created": created, "completed": created + 10.0 },
            "finish": "tool-calls",
            "content": [{
                "type": "tool",
                "id": call_id,
                "name": "read",
                "executed": true,
                "state": {
                    "status": "completed",
                    "input": { "path": "a.rs" },
                    "content": [{ "type": "text", "text": "ok" }]
                },
                "time": { "created": created, "completed": created + 5.0 }
            }]
        }))
    };

    let mut state = busy()?;
    state.screen = plasma_tui_core::config::ScreenMode::Inline;
    load_messages(
        &mut state,
        "ses_1",
        vec![tool_msg("a1", "c1", 1000.0)?, tool_msg("a2", "c2", 1100.0)?],
    );
    let blocks = state.blocks();
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0].complete);
    assert!(matches!(
        &blocks[0].kind,
        plasma_tui_core::BlockKind::ToolRun(run) if run.calls.len() == 2
    ));

    let effects = submitted(&mut state, "pending prompt");
    let [Effect::AdmitPrompt { .. }] = effects.as_slice() else {
        return Err("missing admission".into());
    };
    let held = state.blocks();
    assert_eq!(held.len(), 1);
    assert!(!held[0].complete);
    assert!(matches!(
        &held[0].kind,
        plasma_tui_core::BlockKind::ToolRun(run) if run.calls.len() == 2
    ));
    Ok(())
}

#[test]
fn terminal_input_receipts_are_bounded_while_non_terminal_receipts_remain() {
    let mut state = ready();
    let active_1 = receipt("active_1", InputState::Admitted, 1);
    let active_2 = receipt("active_2", InputState::Consumed, 1);
    send_receipt(&mut state, &active_1);
    send_receipt(&mut state, &active_2);

    for i in 0..320 {
        let mut done = receipt(&format!("done_{i}"), InputState::Consumed, 2);
        done.first_step_id = Some(format!("step_{i}"));
        send_receipt(&mut state, &done);
    }

    assert!(state.input_receipts.contains_key("active_1"));
    assert!(state.input_receipts.contains_key("active_2"));
    assert!(
        !state.input_receipts.contains_key("done_0"),
        "oldest terminal receipts must be evicted"
    );
    assert!(
        state.input_receipts.contains_key("done_319"),
        "newest terminal receipts remain"
    );
    assert_eq!(state.input_receipts.len(), 256 + 2);
}

#[test]
fn a_turn_counts_from_its_own_prompt_or_its_own_start() -> Test {
    let mut state = ready();
    let effects = submitted(&mut state, "hello");
    let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
        return Err("missing admission effect".into());
    };
    let start = |state: &mut plasma_tui_core::AppState, at: f64| {
        send_json(
            state,
            &format!("evt_start_{at}"),
            "session.execution.started",
            at,
            serde_json::json!({ "sessionID": "ses_1" }),
        )
    };
    send_receipt(&mut state, &receipt(prompt_id, InputState::Delivered, 2));
    start(&mut state, 1_400.0)?;
    let mut consumed = receipt(prompt_id, InputState::Consumed, 3);
    consumed.first_step_id = Some("step_1".into());
    send_receipt(&mut state, &consumed);
    assert_eq!(state.turn_since("ses_1"), Some(1_000.0));

    send_json(
        &mut state,
        "evt_idle",
        "session.idle",
        2_000.0,
        serde_json::json!({ "sessionID": "ses_1" }),
    )?;
    start(&mut state, 26_000.0)?;
    assert_eq!(state.turn_since("ses_1"), Some(26_000.0));

    let mut joined = busy()?;
    load_messages(
        &mut joined,
        "ses_1",
        vec![
            user_message("msg_u", "hello", 500.0)?,
            assistant_message("msg_a", 600.0, "hi")?,
        ],
    );
    assert_eq!(joined.turn_since("ses_1"), Some(500.0));
    Ok(())
}
