mod common;

use common as fixture;
use plasma_protocol::{MessageTime, SessionMessage, SyntheticMessage};
use plasma_tui::transcript::plain_text;
use serde_json::json;

#[test]
fn a_transcript_is_plain_logical_text_without_ids_or_ansi() {
    let mut state = fixture::ready();
    let err = fixture::tool_with_facts(
        "call_e",
        "shell",
        json!({"command": "make"}),
        true,
        "cannot open /Users/me/.local/share/plasma/tasks/task_1abc.log",
        json!({"exit": 1}),
    );
    let long = "word ".repeat(80);
    let note = SessionMessage::Synthetic(SyntheticMessage {
        id: "msg_s".into(),
        time: MessageTime {
            created: 4.0,
            completed: None,
        },
        text:
            "<task-notification>task task_1abc \"sleep 20\" completed\nexit 0</task-notification>"
                .into(),
        description: Some("task sleep 20 finished".into()),
        metadata: Some(
            json!({"source": "task", "tasks": [{"id": "task_1abc", "status": "completed"}]}),
        ),
    });
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "fix the build", 1.0),
            fixture::assistant(
                "msg_a",
                1.0,
                3.0,
                vec![fixture::text(&format!("Looking now.\n\n{long}")), err],
            ),
            note,
        ],
    );
    let lines = plain_text(&state, false, 5_000.0);
    let long = long.trim_end();
    assert_eq!(
        lines,
        vec![
            "> fix the build",
            "",
            "  Looking now.",
            "",
            &format!("  {long}"),
            "",
            "x shell $ make - exit 1",
            "  cannot open task output",
            "",
            "+ sleep 20 - finished",
        ]
    );
    let text = lines.join("\n");
    for leak in ["task_", "msg_", "call_", "ses_", "\u{1b}", ".local/share"] {
        assert!(!text.contains(leak), "{leak:?} in {text}");
    }
}

#[test]
fn an_empty_session_has_no_text() {
    let state = fixture::ready();
    assert!(plain_text(&state, false, 5_000.0).is_empty());
}
