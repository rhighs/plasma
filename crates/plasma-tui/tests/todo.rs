mod common;

use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::{home, todo};
use plasma_tui_core::{Msg, SessionStatus, TodoItem, TodoStatus, update};
use ratatui::text::Line;

fn plain(lines: &[Line<'_>]) -> Vec<String> {
    lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect()
}

#[test]
fn welcome_shows_morphing_orb_and_persists_once_messages_arrive() {
    let mut state = common::ready();
    state.location.branch = Some("main".into());
    assert!(home::welcome_visible(&state));

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let frame_a = home::welcome_lines_in(&state, "0.2.0", 0.0, 90, u16::MAX, theme);
            let frame_b = home::welcome_lines_in(&state, "0.2.0", 1_200.0, 90, u16::MAX, theme);
            let rows = plain(&frame_a);
            assert_eq!(rows.len(), plasma_tui::orb::ORB_HEIGHT, "{rows:?}");
            let joined = rows.join("\n");
            assert!(joined.contains("plasma 0.2.0"), "{rows:?}");
            assert!(joined.contains("main"), "{rows:?}");
            assert!(joined.contains("/ commands"), "{rows:?}");
            assert!(
                rows.iter().all(|r| !r.contains('…') && !r.contains('·')),
                "{rows:?}"
            );
            assert_eq!(
                frame_a == frame_b,
                color == ColorTier::Mono,
                "the plasma orb morphs over time except in mono: {color:?}/{glyph:?}"
            );
            if color == ColorTier::Mono {
                for line in &frame_a {
                    for span in &line.spans {
                        assert_eq!(span.style.fg, None, "mono leaks fg: {span:?}");
                        assert_eq!(span.style.bg, None, "mono leaks bg: {span:?}");
                    }
                }
            }
        }
    }

    common::load(&mut state, vec![common::user("u1", "hello", 100.0)]);
    assert!(home::welcome_visible(&state));
    state.overlays.push(plasma_tui_core::Overlay::Help);
    assert!(!home::welcome_visible(&state));
}

#[test]
fn multi_agent_todos_show_item_status_and_align_owners() {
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

    let rows = plain(&todo::lines(&state, 0.0, 80, theme));
    assert_eq!(rows[0], " Tasks  1/3");
    assert!(
        rows[1].contains("○ Verify surface tests") && !rows[1].contains('@'),
        "{rows:?}"
    );
    assert!(
        rows[2].contains("@api-scout") && rows[2].contains("1/1"),
        "{rows:?}"
    );
    assert!(
        rows[3].contains("└─") && rows[3].contains("● Audit API routes"),
        "{rows:?}"
    );
    assert!(
        rows[4].contains(&format!("{} @tui-worker", theme.dotted())) && rows[4].contains("0/1"),
        "{rows:?}"
    );
    assert!(
        rows[5].contains("└─")
            && rows[5].contains(&format!("{} Build TUI checklist", theme.dotted())),
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|r| !r.contains('…') && !r.contains('·')),
        "{rows:?}"
    );
}

#[test]
fn settled_todos_stay_hidden_on_resume_and_in_later_turns() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut state = common::ready();
    let mut info = common::session("ses_1", None, 100.0);
    info.todos = [TodoStatus::Done, TodoStatus::Skipped]
        .into_iter()
        .enumerate()
        .map(|(i, status)| TodoItem {
            id: i.to_string(),
            title: format!("Step {i}"),
            status,
            owner: None,
        })
        .collect();
    update(&mut state, Msg::SessionLoaded(Box::new(info.clone())));
    assert!(todo::lines(&state, 0.0, 80, theme).is_empty());
    state.composer.set_draft("follow up");
    update(&mut state, Msg::SubmitPrompt);
    assert!(state.starting_turn().is_some());
    assert!(todo::lines(&state, 0.0, 80, theme).is_empty());
    state.sessions.set_status("ses_1", SessionStatus::Running);
    assert!(todo::lines(&state, 0.0, 80, theme).is_empty());
    info.todos[0].status = TodoStatus::Failed;
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    let rows = plain(&todo::lines(&state, 0.0, 80, theme));
    assert_eq!(rows[0], " Tasks  1/2");
    assert!(rows[1].contains("Step 0"));
}

#[test]
fn todo_panel_preserves_rails_and_owner_alignment_at_40_and_160_cols() {
    use plasma_tui::layout::measure;

    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyphs);
        for width in [40u16, 160u16] {
            let mut state = common::ready();
            state.sessions.set_status("ses_1", SessionStatus::Running);
            let items: Vec<TodoItem> = (0..7)
                .map(|i| TodoItem {
                    id: format!("{i}"),
                    title: format!("Task item {i} with details"),
                    status: match i {
                        0 => TodoStatus::Done,
                        1 => TodoStatus::InProgress,
                        _ => TodoStatus::Pending,
                    },
                    owner: Some(if i % 2 == 0 {
                        "scout".to_string()
                    } else {
                        "worker".to_string()
                    }),
                })
                .collect();
            state.todos.insert("ses_1".into(), items);

            let active = plain(&todo::lines(&state, 0.0, width, theme));
            assert_eq!(active.len(), 7, "header + 5 rows + +4 more: {active:?}");
            for row in &active {
                assert!(
                    measure(row) <= usize::from(width),
                    "w={width} overflow: {row:?}"
                );
            }
            assert!(
                active[0].starts_with(" Tasks  1/7"),
                "w={width}: {:?}",
                active[0]
            );
            for item_row in &active[1..=5] {
                assert!(
                    item_row.starts_with("   ") && !item_row.starts_with("    "),
                    "w={width} row glyph at col 3: {item_row:?}"
                );
            }
            assert!(
                active[1..=5]
                    .iter()
                    .any(|r| r.contains("@worker") && r.contains("0/3")),
                "w={width} missing @worker header: {active:?}"
            );
            assert!(
                active[6].starts_with("   +4 more"),
                "w={width} +N more at col 3: {:?}",
                active[6]
            );
        }
    }
}

#[test]
fn todo_panel_stays_bounded_at_narrow_widths_and_strips_raw_tabs() {
    use plasma_tui::layout::measure;

    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyphs);
        let mut state = common::ready();
        state.sessions.set_status("ses_1", SessionStatus::Running);
        state.todos.insert(
            "ses_1".into(),
            vec![
                TodoItem {
                    id: "1".into(),
                    title: "Audit\trail\talignment".into(),
                    status: TodoStatus::InProgress,
                    owner: Some("worker\t0".into()),
                },
                TodoItem {
                    id: "2".into(),
                    title: "Verify\tno\ttabs".into(),
                    status: TodoStatus::Done,
                    owner: Some("lead\t1".into()),
                },
            ],
        );
        for width in [10u16, 20u16, 39u16, 80u16] {
            let rows = plain(&todo::lines(&state, 0.0, width, theme));
            assert!(!rows.is_empty());
            for row in &rows {
                assert!(
                    measure(row) <= usize::from(width),
                    "w={width} {glyphs:?} overflow: {row:?}"
                );
                assert!(
                    !row.contains('\t'),
                    "w={width} {glyphs:?} leaked raw tab: {row:?}"
                );
            }
        }
    }
}

#[test]
fn in_progress_todo_animates_across_frames_in_blocks_ascii_and_mono() {
    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            let mut state = common::ready();
            state.sessions.set_status("ses_1", SessionStatus::Running);
            state.todos.insert(
                "ses_1".into(),
                vec![
                    TodoItem {
                        id: "1".into(),
                        title: "Running step".into(),
                        status: TodoStatus::InProgress,
                        owner: None,
                    },
                    TodoItem {
                        id: "2".into(),
                        title: "Waiting step".into(),
                        status: TodoStatus::Pending,
                        owner: None,
                    },
                ],
            );

            let mut frames = Vec::new();
            for now in [0.0, 160.0, 320.0] {
                let lines = todo::lines(&state, now, 80, theme);
                let rows = plain(&lines);
                assert!(
                    rows[1].contains(&format!("{} Running step", theme.spinner(now))),
                    "{color:?} {glyphs:?} now={now}: {rows:?}"
                );
                assert!(
                    rows[2].contains(&format!("{} Waiting step", theme.pending_circle())),
                    "{color:?} {glyphs:?} now={now}: {rows:?}"
                );
                if color == ColorTier::Mono {
                    for line in &lines {
                        for span in &line.spans {
                            assert_eq!(span.style.fg, None, "mono leaks fg: {span:?}");
                            assert_eq!(span.style.bg, None, "mono leaks bg: {span:?}");
                        }
                    }
                }
                frames.push(rows[1].clone());
            }
            assert_ne!(frames[0], frames[1], "{color:?} {glyphs:?}: {frames:?}");
            assert_ne!(frames[1], frames[2], "{color:?} {glyphs:?}: {frames:?}");
        }
    }
}
