mod common;

use common as fixture;
use plasma_protocol::{TaskStatus, TaskUsage, TokenUsage};
use plasma_tui::agents;
use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{Effect, Msg, update};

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

#[test]
fn subagent_tokens_follow_refreshed_usage_without_double_counting_steps() {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "status_a",
            "session.status",
            1_000.0,
            serde_json::json!({ "sessionID": "ses_a", "status": { "type": "busy" } }),
        ))),
    );
    assert!(state.sessions.get("ses_a").is_some());
    let mut task = fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        "explore",
        TaskStatus::Running,
        1_000.0,
        1_000.0,
    );
    task.usage = Some(TaskUsage {
        cost: 0.0,
        tokens: TokenUsage {
            input: 12_000.0,
            output: 1_200.0,
            ..TokenUsage::default()
        },
    });
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task.clone()],
        },
    );
    let rows = agents::panel(&state);
    assert_eq!(
        (rows.agents[1].input, rows.agents[1].output),
        (12_000, 1_200)
    );
    for index in 1..=2 {
        let effects = update(
            &mut state,
            Msg::Event(Box::new(fixture::event(
                &format!("step_{index}"),
                "session.step.ended",
                2_000.0 + index as f64,
                serde_json::json!({
                    "sessionID": "ses_a",
                    "assistantMessageID": format!("msg_{index}"),
                    "finish": "stop",
                    "cost": 0.0,
                    "tokens": TokenUsage {
                        input: 15_000.0,
                        output: 2_500.0,
                        ..TokenUsage::default()
                    }
                }),
            ))),
        );
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::FetchTasks { session_id } if session_id == "ses_1"
        )));
        let input = 12_000 + 15_000 * (index - 1);
        let output = 1_200 + 2_500 * (index - 1);
        let rows = agents::panel(&state);
        assert_eq!(
            (rows.agents[1].input, rows.agents[1].output),
            (input, output)
        );
        let stale = task.clone();
        if let Some(usage) = &mut task.usage {
            usage.tokens.input = (input + 15_000) as f64;
            usage.tokens.output = (output + 2_500) as f64;
        }
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![task.clone()],
            },
        );
        let rows = agents::panel(&state);
        assert_eq!(
            (rows.agents[1].input, rows.agents[1].output),
            (input + 15_000, output + 2_500)
        );
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![stale],
            },
        );
        let rows = agents::panel(&state);
        assert_eq!(
            (rows.agents[1].input, rows.agents[1].output),
            (input + 15_000, output + 2_500)
        );
    }
}

#[test]
fn subagent_time_stays_at_the_right_edge_beside_token_counts() {
    let mut state = fixture::ready();
    let mut task = fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        &"探索 long subagent title ".repeat(10),
        TaskStatus::Running,
        1_000.0,
        1_000.0,
    );
    task.usage = Some(TaskUsage {
        cost: 0.0,
        tokens: TokenUsage {
            input: 12_000.0,
            output: 1_200.0,
            ..TokenUsage::default()
        },
    });
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let rows = agents::panel(&state);
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            for width in [20, 40, 80, 120] {
                for (now, elapsed) in [(3_000.0, "2.0s"), (4_000.0, "3.0s")] {
                    let lines = agents::panel_lines(
                        &rows,
                        None,
                        None,
                        now,
                        width,
                        Theme::new(color, glyph, true),
                    );
                    let line = &lines[1];
                    let text = line.to_string();
                    assert!(text.ends_with(elapsed), "{text}");
                    assert_eq!(line.width(), usize::from(width - 2));
                    if width >= 40 {
                        assert!(text.contains("12k in 1.2k out"), "{text}");
                    }
                }
            }
        }
    }
}
