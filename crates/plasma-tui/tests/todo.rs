//! Tests for the live multi-agent todo checklist and empty-transcript welcome.

mod common;

use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::{home, todo};
use plasma_tui_core::{SessionStatus, TodoItem, TodoStatus};
use ratatui::text::Line;

fn plain(lines: &[Line<'_>]) -> Vec<String> {
    lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect()
}

#[test]
fn welcome_shows_on_empty_session_and_hides_once_messages_arrive() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut state = common::ready();
    state.location.branch = Some("main".into());
    assert!(home::welcome_visible(&state));

    let rows = plain(&home::welcome_lines(&state, "0.2.0", 90, theme));
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows[0].contains("plasma 0.2.0"), "{rows:?}");
    assert!(rows[1].contains("main"), "{rows:?}");
    assert!(rows[2].contains("/ commands"), "{rows:?}");
    assert!(rows.iter().all(|r| !r.contains('…') && !r.contains('·')), "{rows:?}");

    common::load(&mut state, vec![common::user("u1", "hello", 100.0)]);
    assert!(!home::welcome_visible(&state));
}

#[test]
fn multi_agent_todos_resolve_from_child_to_root_and_collapse_when_settled() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut state = common::ready();
    state.sessions.set_status("ses_1", SessionStatus::Running);
    state.todos.insert(
        "ses_1".into(),
        vec![
            TodoItem {
                id: "1".into(),
                title: "Audit API routes".into(),
                status: TodoStatus::Done,
                owner: Some("api-scout".into()),
            },
            TodoItem {
                id: "2".into(),
                title: "Build TUI checklist".into(),
                status: TodoStatus::InProgress,
                owner: Some("tui-worker".into()),
            },
            TodoItem {
                id: "3".into(),
                title: "Verify surface tests".into(),
                status: TodoStatus::Pending,
                owner: Some("lead".into()),
            },
        ],
    );

    let rows = plain(&todo::lines(&state, 80, theme));
    assert_eq!(rows[0], " Tasks  1/3");
    assert!(
        rows[1].contains("✓ Audit API routes") && rows[1].contains("@api-scout"),
        "{rows:?}"
    );
    assert!(
        rows[2].contains("▸ Build TUI checklist") && rows[2].contains("@tui-worker"),
        "{rows:?}"
    );
    assert!(
        rows[3].contains("○ Verify surface tests") && rows[3].contains("@lead"),
        "{rows:?}"
    );
    // `@owner` stays pinned to one fixed column regardless of task title width.
    let col = |r: &str| r.find('@');
    assert_eq!(col(&rows[1]), col(&rows[2]), "{rows:?}");
    assert_eq!(col(&rows[2]), col(&rows[3]), "{rows:?}");
    assert!(rows.iter().all(|r| !r.contains('…') && !r.contains('·')), "{rows:?}");

    // Once every item finishes and the session goes idle, fold to one line.
    if let Some(list) = state.todos.get_mut("ses_1") {
        for item in list {
            item.status = TodoStatus::Done;
        }
    }
    state.sessions.set_status("ses_1", SessionStatus::Idle);
    let settled = plain(&todo::lines(&state, 80, theme));
    assert_eq!(settled, vec![" ✓ 3/3 tasks completed"]);
}
