mod common;

use common::{Test, load_messages, ready, submitted};
use plasma_protocol::SessionMessage;
use plasma_tui_core::{Effect, Msg, update};
use serde_json::json;

fn shell_call(id: &str, command: &str, at: f64) -> Result<SessionMessage, serde_json::Error> {
    serde_json::from_value(json!({
        "id": format!("msg_{id}"),
        "time": { "created": at },
        "type": "assistant",
        "agent": "build",
        "model": { "id": "m", "providerID": "p" },
        "content": [{
            "type": "tool",
            "id": id,
            "name": "shell",
            "executed": true,
            "state": {
                "status": "completed",
                "input": { "command": command },
                "content": [{ "type": "text", "text": "out" }]
            },
            "time": { "created": at, "completed": at + 1.0 }
        }],
        "finish": "stop"
    }))
}

#[test]
fn copy_command_copies_the_newest_exact_command_and_runs_nothing() -> Test {
    let mut state = ready();
    let exact = "echo $HOME \"$(whoami)\"\n\trm -rf \"$X\"; \u{1b}[31m # not expanded";
    load_messages(
        &mut state,
        "ses_1",
        vec![shell_call("c1", "ls", 1.0)?, shell_call("c2", exact, 3.0)?],
    );
    let before = state.composer.mode();
    let effects = submitted(&mut state, "/copy-command");
    assert_eq!(
        effects,
        vec![Effect::CopyText {
            text: exact.to_string()
        }]
    );
    assert_eq!(state.composer.mode(), before);
    assert!(state.composer.draft().is_empty());
    assert!(state.overlays.is_empty());
    Ok(())
}

#[test]
fn copy_command_without_a_shell_call_says_so() -> Test {
    let mut state = ready();
    let effects = submitted(&mut state, "/copy-command");
    assert!(effects.is_empty());
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("no shell command to copy")
    );
    update(&mut state, Msg::Tick { now: 9_000.0 });
    Ok(())
}

#[test]
fn copy_emits_the_transcript_clipboard_effect() -> Test {
    let mut state = ready();
    load_messages(&mut state, "ses_1", vec![shell_call("c1", "ls", 1.0)?]);
    let effects = submitted(&mut state, "/copy");
    assert_eq!(effects, vec![Effect::CopyTranscript]);
    assert!(state.composer.draft().is_empty());
    Ok(())
}

#[test]
fn copy_of_an_empty_transcript_says_so() -> Test {
    let mut state = ready();
    let effects = submitted(&mut state, "/copy");
    assert!(effects.is_empty());
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("nothing to copy")
    );
    Ok(())
}
