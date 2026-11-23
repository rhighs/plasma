//! The default transcript shows labels and states, never ids, data-dir paths
//! or the model's own notes about them.

mod common;

use common as fixture;
use plasma_protocol::{MessageTime, SessionMessage, SyntheticMessage, TaskStatus};
use plasma_tui::runtime::fullscreen_tail;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::AppState;
use serde_json::json;

const LEAKS: [&str; 9] = [
    "task_",
    "ses_",
    "wf_",
    "wfr_",
    "call_",
    ".local/share/plasma",
    "tasks/",
    "in the background as task",
    "is still running in the background",
];

const CMD: &str = "sleep 20; cat /Users/me/.local/share/plasma/tasks/task_1abc.log";

fn themes() -> impl Iterator<Item = Theme> {
    [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ]
    .into_iter()
    .flat_map(|c| [GlyphTier::Blocks, GlyphTier::Ascii].map(|g| Theme::new(c, g)))
}

fn screen(messages: Vec<SessionMessage>, theme: Theme) -> String {
    let mut state: AppState = fixture::ready();
    fixture::load(&mut state, messages);
    let mut r = Renderer::new(theme);
    fullscreen_tail(&mut r, &mut state, 5_000.0, 100, 40, theme)
        .lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn clean(screen: &str) {
    for leak in LEAKS {
        assert!(!screen.contains(leak), "{leak:?} in\n{screen}");
    }
}

fn synthetic(text: &str, desc: Option<&str>, meta: serde_json::Value) -> SessionMessage {
    SessionMessage::Synthetic(SyntheticMessage {
        id: "msg_s".into(),
        time: MessageTime {
            created: 2.0,
            completed: None,
        },
        text: text.into(),
        description: desc.map(str::to_string),
        metadata: Some(meta),
    })
}

#[test]
fn a_background_shell_start_names_the_command_not_the_task() {
    let call = fixture::tool_with_facts(
        "call_9",
        "shell",
        json!({"command": CMD}),
        false,
        "Running in the background as task task_1abc. You will be notified when it finishes; do not poll with sleep. To wait now, call shell with wait: <seconds>.",
        json!({"task_id": "task_1abc"}),
    );
    for theme in themes() {
        let s = screen(
            vec![fixture::assistant("msg_a", 1.0, 2.0, vec![call.clone()])],
            theme,
        );
        clean(&s);
        assert!(s.contains("sleep 20"), "{s}");
        assert!(s.contains("started in background"), "{s}");
    }
}

#[test]
fn a_finished_task_note_is_label_and_state() {
    let note = |desc: Option<&str>| {
        synthetic(
            &format!(
                "<task-notification>task task_1abc \"{CMD}\" completed\nexit 0\nfull log: /x/.local/share/plasma/tasks/task_1abc.log</task-notification>"
            ),
            desc,
            json!({"source": "task", "tasks": [{"id": "task_1abc", "status": "completed"}]}),
        )
    };
    let described = format!("task {CMD} finished");
    for theme in themes() {
        for msg in [note(Some(&described)), note(None)] {
            let s = screen(vec![msg], theme);
            clean(&s);
            assert!(s.contains("sleep 20"), "{s}");
            assert!(s.contains("finished") || s.contains("completed"), "{s}");
        }
    }
}

#[test]
fn an_injection_without_a_description_does_not_echo_model_text() {
    let msg = synthetic(
        "Task task_1abc (\"x\") is still running in the background; you will be notified when it finishes.",
        None,
        json!({"source": "plasma"}),
    );
    for theme in themes() {
        clean(&screen(vec![msg.clone()], theme));
    }
}

#[test]
fn a_workflow_call_row_names_the_workflow_only() {
    let call = fixture::tool_completed(
        "call_w",
        "workflow",
        json!({"name": "audit-auth"}),
        r#"{"run_id":"wfr_9","script_path":null,"name":"audit-auth","phases":[]}"#,
        1.0,
        2.0,
    );
    for theme in themes() {
        let s = screen(
            vec![fixture::assistant("msg_a", 1.0, 2.0, vec![call.clone()])],
            theme,
        );
        clean(&s);
        assert!(s.contains("audit-auth"), "{s}");
    }
}

#[test]
fn a_tool_error_hides_data_paths_until_expanded() {
    let call = fixture::tool_with_facts(
        "call_e",
        "shell",
        json!({"command": "make"}),
        true,
        "cannot open /Users/me/.local/share/plasma/tasks/task_1abc.log",
        json!({"exit": 1}),
    );
    for theme in themes() {
        clean(&screen(
            vec![fixture::assistant("msg_a", 1.0, 2.0, vec![call.clone()])],
            theme,
        ));
    }
}

#[test]
fn a_subagent_row_shows_its_title_and_state() {
    let mut state: AppState = fixture::ready();
    let task = fixture::task(
        "task_77",
        "ses_1",
        "ses_child9",
        "audit auth",
        TaskStatus::Running,
        1.0,
        2.0,
    );
    plasma_tui_core::update(
        &mut state,
        plasma_tui_core::Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let mut r = Renderer::new(theme);
    let s = fullscreen_tail(&mut r, &mut state, 5_000.0, 100, 40, theme)
        .lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    clean(&s);
}
