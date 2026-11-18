//! Recorded event streams replay to the same transcript, block order and IDs.

mod common;

use common::{Test, admitted_item, ready, replay, submitted};
use plasma_tui_core::{BlockKind, Effect, Msg, SessionStatus, update};
use std::error::Error;

fn prompt_then_replay() -> Result<plasma_tui_core::AppState, Box<dyn Error>> {
    let mut state = ready();
    let effects = submitted(&mut state, "Fix it");
    assert!(matches!(effects.as_slice(), [Effect::AdmitPrompt { .. }]));
    let [Effect::AdmitPrompt { prompt_id, .. }] = effects.as_slice() else {
        return Err("expected an admission effect".into());
    };
    let item = admitted_item(prompt_id, "Fix it")?;
    update(
        &mut state,
        Msg::PromptAdmitted {
            client_id: "local-1".to_string(),
            item: Box::new(item),
        },
    );
    let receipt = serde_json::from_value(serde_json::json!({
        "sessionID": "ses_1", "requestID": prompt_id, "messageID": "msg_user",
        "intent": "steer", "state": "consumed", "revision": 3,
        "firstStepID": "step_1", "turnID": "turn_1"
    }))?;
    update(&mut state, Msg::InputReceiptLoaded(receipt));
    replay(&mut state, "stream.jsonl")?;
    Ok(state)
}

#[test]
fn replay_produces_ordered_stable_blocks() -> Test {
    let state = prompt_then_replay()?;
    let blocks = state.blocks();
    let ids: Vec<String> = blocks.iter().map(|block| block.id.to_string()).collect();
    assert_eq!(ids, ["msg_tui_local-1:0", "msg_a:0", "msg_a:1", "msg_a:2"]);
    assert!(matches!(
        &blocks[0].kind,
        BlockKind::User { text } if text == "Fix it"
    ));
    assert!(matches!(
        &blocks[1].kind,
        BlockKind::Reasoning { text, streaming: false } if text == "Read the failing test first."
    ));
    let BlockKind::ToolRun(run) = &blocks[2].kind else {
        return Err("expected one tool run".into());
    };
    assert_eq!(run.count(), 1);
    assert_eq!(run.kinds(), vec!["read"]);
    assert!(run.complete);
    assert!(run.duration().is_some());
    assert!(matches!(
        &blocks[3].kind,
        BlockKind::Text { text, streaming: false } if text == "The test passes now."
    ));
    assert!(blocks.iter().all(|block| block.complete));
    assert_eq!(state.sessions.status("ses_1"), Some(SessionStatus::Idle));
    let summary = state
        .sessions
        .get("ses_1")
        .ok_or("missing session summary")?;
    assert_eq!(summary.cost, 0.01);
    assert_eq!(summary.tokens.input, 10.0);
    Ok(())
}

#[test]
fn unknown_events_are_ignored() -> Test {
    let mut state = prompt_then_replay()?;
    let before = format!("{:?}", state.blocks());
    replay(&mut state, "unknown.jsonl")?;
    assert_eq!(before, format!("{:?}", state.blocks()));
    Ok(())
}

fn suggestion_frame(
    state: &mut plasma_tui_core::AppState,
    id: &str,
    kind: &str,
    turn: &str,
) -> Test {
    let event = serde_json::from_value(serde_json::json!({
        "id": id, "type": kind,
        "data": {"sessionID": "ses_1", "turnID": turn, "text": "Test reconnect next."}
    }))?;
    update(state, Msg::Event(Box::new(event)));
    Ok(())
}

#[test]
fn replay_accepts_only_the_current_suggestion_into_an_empty_draft() -> Test {
    let mut state = ready();
    let success = "session.execution.succeeded";
    let suggest = "session.prompt.suggested";
    suggestion_frame(&mut state, "1", success, "old")?;
    suggestion_frame(&mut state, "2", "session.execution.started", "new")?;
    suggestion_frame(&mut state, "3", success, "new")?;
    suggestion_frame(&mut state, "4", suggest, "old")?;
    assert_eq!(state.prompt_suggestion(), None);
    suggestion_frame(&mut state, "5", suggest, "new")?;
    assert_eq!(state.prompt_suggestion(), Some("Test reconnect next."));
    assert!(update(&mut state, Msg::AcceptPromptSuggestion).is_empty());
    assert_eq!(state.composer.draft(), "Test reconnect next.");
    assert_eq!(state.prompt_suggestion(), None);
    state.composer.set_draft("My own draft");
    suggestion_frame(&mut state, "6", success, "third")?;
    suggestion_frame(&mut state, "7", suggest, "third")?;
    assert!(update(&mut state, Msg::AcceptPromptSuggestion).is_empty());
    assert_eq!(state.composer.draft(), "My own draft");
    state.composer.clear_draft();
    suggestion_frame(&mut state, "8", success, "fourth")?;
    suggestion_frame(&mut state, "9", "stream.reset", "fourth")?;
    suggestion_frame(&mut state, "10", suggest, "fourth")?;
    assert_eq!(state.prompt_suggestion(), None);
    Ok(())
}
