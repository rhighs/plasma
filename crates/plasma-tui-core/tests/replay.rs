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
