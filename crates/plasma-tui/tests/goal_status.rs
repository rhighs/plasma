mod common;

use plasma_tui::layout::{self, SegmentKind, StatusInput, fitted_segments, measured};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::goal::{GoalFooter, GoalState};
use ratatui::layout::{Position, Rect};

#[test]
fn active_goal_badge_and_running_count_survive_long_models_and_done_goals_leave_the_footer()
-> Result<(), Box<dyn std::error::Error>> {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            for (state, badge) in [
                (GoalState::Active, Some(TextRole::Running)),
                (GoalState::Paused, Some(TextRole::Waiting)),
                (GoalState::Done, None),
            ] {
                let goal = GoalFooter {
                    text: "verify the complete release".into(),
                    state,
                    used: 25,
                    reason: Some("25 continuations used".into()),
                };
                for model in [
                    "sonnet",
                    "anthropic/a-very-long-model-name-that-does-not-fit-the-footer",
                ] {
                    for width in [40, 60, 80, 120, 200] {
                        let input = StatusInput {
                            model: Some(model),
                            goal: Some(&goal),
                            subagents: 3,
                            directory: Some("/Users/dev/plasma"),
                            branch: Some("main"),
                            waiting: 2,
                            cost: Some(1.84),
                            focused: true,
                            ..StatusInput::default()
                        };
                        let line = layout::status_line(&input, width, theme);
                        let shown: String = line
                            .spans
                            .iter()
                            .map(|span| span.content.as_ref())
                            .collect();
                        assert!(measured(&line) <= usize::from(width), "{shown}");
                        assert!(shown.contains("3 subagents"), "{width}: {shown}");
                        assert!(!shown.contains(&goal.text));
                        assert!(!shown.contains("continuations"));
                        assert!(!shown.contains("achieved"), "{width}: {shown}");
                        let segments = fitted_segments(&input, width, theme);
                        let found = segments
                            .iter()
                            .find(|segment| segment.kind == SegmentKind::Goal);
                        let status = Rect::new(7, 19, width, 1);
                        let hit = layout::goal_area(status, Some(&goal));
                        let Some(role) = badge else {
                            assert!(found.is_none(), "{width}: {shown}");
                            assert!(!shown.contains("goal"), "{width}: {shown}");
                            assert_eq!(hit.width, 0);
                            continue;
                        };
                        let label = "goal active";
                        assert_eq!(measured(&line), usize::from(width), "{shown}");
                        assert!(shown.ends_with(label), "{width}: {shown}");
                        let found = found.ok_or("missing goal badge")?;
                        assert_eq!(found.text(), label);
                        assert_eq!(found.parts[0].role, role);
                        assert_eq!(hit.right(), status.right());
                        assert_eq!(hit.width as usize, label.len());
                        assert!(hit.contains(Position::new(status.right() - 1, status.y)));
                        assert!(hit.contains(Position::new(hit.x, status.y)));
                        assert!(!hit.contains(Position::new(hit.x - 1, status.y)));
                        assert!(!hit.contains(Position::new(hit.x, status.y - 1)));
                    }
                }
            }
        }
    }
    assert_eq!(layout::goal_area(Rect::new(0, 0, 80, 1), None).width, 0);
    Ok(())
}

#[test]
fn persisted_goal_lifecycle_matches_fresh_session_reads() -> Result<(), Box<dyn std::error::Error>>
{
    use plasma_tui_core::{Msg, update};
    use serde_json::json;

    let mut state = common::ready();
    let mut info = common::session("ses_1", None, 1.0);
    update(&mut state, Msg::SessionLoaded(Box::new(info.clone())));
    for (index, (status, expected)) in [
        ("active", Some("goal active")),
        ("paused", Some("goal active")),
        ("active", Some("goal active")),
        ("completed", None),
        ("failed", None),
        ("active", Some("goal active")),
        ("cleared", None),
        ("active", Some("goal active")),
    ]
    .into_iter()
    .enumerate()
    {
        let metadata = if status == "cleared" {
            json!({})
        } else {
            json!({ "goal": {
                "text": "verify the release",
                "status": status,
                "reason": "continuation budget reached",
                "loop": { "n": 25 },
                "evidence": { "tests": "passed" }
            } })
        };
        let time = (index + 2) as f64;
        update(
            &mut state,
            Msg::Event(Box::new(serde_json::from_value(json!({
                "id": format!("goal_{index}"),
                "type": "session.updated",
                "created": time,
                "data": { "sessionID": "ses_1", "metadata": metadata }
            }))?)),
        );
        info.time.updated = time;
        info.metadata = Some(metadata.clone());
        let mut reloaded = common::ready();
        update(&mut reloaded, Msg::SessionLoaded(Box::new(info.clone())));
        assert_eq!(state.footer().goal, reloaded.footer().goal, "{status}");
        assert_eq!(
            state
                .sessions
                .get("ses_1")
                .and_then(|session| session.metadata.as_ref()),
            Some(&metadata)
        );
        if status == "completed" {
            assert!(
                plasma_tui_core::goal::summary(Some(&metadata))
                    .starts_with("goal completed: verify the release")
            );
        }
        for current in [&state, &reloaded] {
            let footer = current.footer();
            for color in [
                ColorTier::TrueColor,
                ColorTier::Ansi256,
                ColorTier::Ansi16,
                ColorTier::Mono,
            ] {
                for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                    let theme = Theme::new(color, glyph);
                    for width in [20, 40, 80] {
                        let input = StatusInput {
                            goal: footer.goal.as_ref(),
                            ..StatusInput::default()
                        };
                        let line = layout::status_line(&input, width, theme);
                        let shown: String = line
                            .spans
                            .iter()
                            .map(|span| span.content.as_ref())
                            .collect();
                        match expected {
                            Some(label) => assert!(shown.ends_with(label), "{status}: {shown}"),
                            None => assert!(shown.is_empty(), "{status}: {shown}"),
                        }
                        assert!(
                            !layout::fitted_segments(&input, u16::MAX, theme).iter().any(
                                |segment| {
                                    segment.kind == SegmentKind::Connection
                                        || segment
                                            .parts
                                            .iter()
                                            .any(|part| part.role == TextRole::Attention)
                                }
                            )
                        );
                        let area =
                            layout::goal_area(Rect::new(7, 19, width, 1), footer.goal.as_ref());
                        assert_eq!(area.width > 0, expected.is_some());
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn message_text_cannot_complete_a_goal_and_keyboard_details_keep_pause_reason()
-> Result<(), Box<dyn std::error::Error>> {
    use plasma_tui_core::{Msg, Overlay, update};
    use serde_json::json;

    let mut state = common::ready();
    let mut info = common::session("ses_1", None, 1.0);
    info.metadata = Some(json!({ "goal": {
        "text": "verify the release",
        "status": "paused",
        "reason": "continuation budget reached",
        "loop": { "n": 25 }
    } }));
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".into(),
            messages: vec![common::assistant(
                "completed",
                2.0,
                3.0,
                vec![common::text("Goal achieved. All done.")],
            )],
            cursor: None,
            generation: 0,
        },
    );
    assert_eq!(
        state.footer().goal.ok_or("paused goal")?.state,
        GoalState::Paused
    );
    state.composer.set_draft("/goal");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.overlays.top(), Some(Overlay::Goal));
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            for width in [20, 40, 80] {
                let details =
                    plasma_tui::overlays::view(&state, 5_000.0, width, Theme::new(color, glyph))
                        .ok_or("goal details")?;
                let text = details
                    .lines
                    .iter()
                    .flat_map(|line| line.spans.iter().map(|span| span.content.as_ref()))
                    .collect::<String>();
                let compact = text.split_whitespace().collect::<String>();
                assert!(compact.contains("verifytherelease"), "{text}");
                assert!(compact.contains("continuationbudgetreached"), "{text}");
                assert!(
                    details
                        .lines
                        .iter()
                        .all(|line| measured(line) <= usize::from(width))
                );
            }
        }
    }
    Ok(())
}
