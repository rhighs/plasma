//! Compact goal badges stay at the right edge across terminal tiers.

use plasma_tui::layout::{self, SegmentKind, StatusInput, fitted_segments, measured};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::goal::{GoalFooter, GoalState};
use ratatui::layout::{Position, Rect};

#[test]
fn goal_badge_and_running_count_survive_long_models_at_every_tier()
-> Result<(), Box<dyn std::error::Error>> {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph, true);
            for (state, label, role) in [
                (GoalState::Active, "goal active", TextRole::Running),
                (GoalState::Paused, "goal active", TextRole::Waiting),
                (GoalState::Done, "goal achieved", TextRole::Done),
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
                            directory: Some("/Users/rhighs/repos/plasma"),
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
                        assert_eq!(measured(&line), usize::from(width), "{shown}");
                        assert!(shown.ends_with(label), "{width}: {shown}");
                        assert!(shown.contains("3 subagents"), "{width}: {shown}");
                        assert!(!shown.contains(&goal.text));
                        assert!(!shown.contains("continuations"));
                        let segments = fitted_segments(&input, width, theme);
                        let badge = segments
                            .iter()
                            .find(|segment| segment.kind == SegmentKind::Goal)
                            .ok_or("missing goal badge")?;
                        assert_eq!(badge.text(), label);
                        assert_eq!(badge.parts[0].role, role);
                        let status = Rect::new(7, 19, width, 1);
                        let hit = layout::goal_area(status, Some(&goal));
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
