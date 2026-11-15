mod common;

use common as fixture;
use plasma_protocol::TaskStatus;
use plasma_tui::agents;
use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{Msg, update};

#[test]
fn active_sub_count_excludes_main_and_terminal_tasks() {
    let mut state = fixture::ready();
    let mut shell = fixture::task(
        "shell",
        "ses_1",
        "shell_session",
        "shell",
        TaskStatus::Running,
        100.0,
        200.0,
    );
    shell.kind = Some("shell".into());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![
                shell,
                fixture::task(
                    "running",
                    "ses_1",
                    "ses_a",
                    "running",
                    TaskStatus::Running,
                    100.0,
                    200.0,
                ),
                fixture::task(
                    "waiting",
                    "ses_1",
                    "ses_b",
                    "waiting",
                    TaskStatus::Waiting,
                    100.0,
                    200.0,
                ),
                fixture::task(
                    "done",
                    "ses_1",
                    "ses_c",
                    "done",
                    TaskStatus::Completed,
                    100.0,
                    200.0,
                ),
                fixture::task(
                    "failed",
                    "ses_1",
                    "ses_d",
                    "failed",
                    TaskStatus::Failed,
                    100.0,
                    200.0,
                ),
            ],
        },
    );
    assert_eq!(agents::panel(&state).running_subs(), 2);
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 100.0))),
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_a".into(),
        },
    );
    assert_eq!(agents::panel(&state).running_subs(), 2);
}

#[test]
fn status_count_is_visible_in_all_theme_tiers_and_hidden_at_zero() {
    for count in [0, 1, 2, 3] {
        let input = StatusInput {
            model: Some("anthropic/claude-sonnet-with-an-extra-long-model-name"),
            directory: Some("/Users/developer/projects/a-long-project-directory"),
            branch: Some("long-feature-branch"),
            cost: Some(12.34),
            waiting: 2,
            subagents: count,
            ..StatusInput::default()
        };
        let segments = layout::status_segments(&input);
        let sub = segments
            .iter()
            .find(|segment| segment.kind == SegmentKind::Subagents);
        if count == 0 {
            assert!(sub.is_none());
            continue;
        }
        let expected = format!(
            "{count} {}",
            if count == 1 { "subagent" } else { "subagents" }
        );
        assert_eq!(
            sub.map(|segment| segment.text()).as_deref(),
            Some(expected.as_str())
        );
        for color in [
            ColorTier::TrueColor,
            ColorTier::Ansi256,
            ColorTier::Ansi16,
            ColorTier::Mono,
        ] {
            for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                for width in [40, 60, 80, 120] {
                    let line = layout::status_line(&input, width, Theme::new(color, glyph, true));
                    let text: String = line
                        .spans
                        .iter()
                        .map(|span| span.content.as_ref())
                        .collect();
                    assert!(
                        text.contains(&expected),
                        "{width} {color:?} {glyph:?}: {text}"
                    );
                    assert!(line.width() <= usize::from(width));
                }
            }
        }
    }
}
