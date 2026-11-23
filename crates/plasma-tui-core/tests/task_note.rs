mod common;

use common::{Test, load_messages, ready};
use plasma_protocol::{SessionMessage, TaskStatus};
use plasma_tui_core::BlockKind;
use serde_json::json;

fn note(id: &str, desc: &str, tasks: serde_json::Value) -> serde_json::Value {
    json!({
        "type": "synthetic", "id": id, "time": { "created": 1400.0 },
        "text": "<task-notification>task t1 \"x\" failed\nexit 3</task-notification>",
        "description": desc,
        "metadata": { "source": "task", "tasks": tasks }
    })
}

fn notes(state: &plasma_tui_core::AppState) -> Vec<(String, TaskStatus, String)> {
    state
        .transcript
        .blocks("ses_1", false)
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::TaskNote { text, status, body } => {
                Some((text.clone(), *status, body.clone()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_task_notification_is_one_line_with_its_result_as_the_body() -> Test {
    let mut state = ready();
    let msgs: Vec<SessionMessage> = vec![
        serde_json::from_value(note(
            "m1",
            "task x failed",
            json!([{ "id": "t1", "status": "failed" }]),
        ))?,
        serde_json::from_value(note(
            "m2",
            "task y finished",
            json!([{ "id": "t2", "status": "completed" }]),
        ))?,
        serde_json::from_value(note(
            "m3",
            "task z cancelled",
            json!([{ "id": "t3", "status": "cancelled" }]),
        ))?,
    ];
    load_messages(&mut state, "ses_1", msgs);
    let n = notes(&state);
    assert_eq!(n.len(), 3);
    assert_eq!(
        (n[0].0.as_str(), n[0].1),
        ("x \u{b7} failed", TaskStatus::Failed)
    );
    assert_eq!(n[1].1, TaskStatus::Completed);
    assert_eq!(n[2].1, TaskStatus::Cancelled);
    assert_eq!(n[0].2, "task t1 \"x\" failed\nexit 3");
    Ok(())
}
