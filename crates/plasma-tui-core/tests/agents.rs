mod common;
use common::{Test, load_messages, ready};
use plasma_protocol::SessionMessage;
use plasma_tui_core::transcript::{BlockKind, task_notification};
use serde_json::json;

const NOTIFICATION: &str = "<task-notification>\n<task-id>tsk_1</task-id>\n<status>completed</status>\n<summary>Agent \"map auth\" completed</summary>\n<result>done</result>\n</task-notification>";

#[test]
fn a_task_notification_reads_as_its_summary() {
    assert_eq!(
        task_notification(NOTIFICATION).as_deref(),
        Some("Agent \"map auth\" completed")
    );
    assert_eq!(task_notification("please <task-notification>"), None);
}

#[test]
fn a_task_notification_prompt_renders_as_a_notice_not_a_user_message() -> Test {
    let mut state = ready();
    let message: SessionMessage = serde_json::from_value(json!({
        "id": "msg_1",
        "type": "user",
        "text": NOTIFICATION,
        "time": { "created": 1.0 }
    }))?;
    load_messages(&mut state, "ses_1", vec![message]);
    let kinds: Vec<BlockKind> = state
        .blocks()
        .into_iter()
        .map(|block| block.kind.clone())
        .collect();
    assert_eq!(
        kinds,
        vec![BlockKind::System {
            text: "Agent \"map auth\" completed".to_string()
        }]
    );
    Ok(())
}
