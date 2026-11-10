//! The goal segment of the status line: its states, its width fitting and the
//! order things give way in.

use plasma_tui::layout::{self, SegmentKind, StatusInput, fitted_segments, measured};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::ContextUsage;
use plasma_tui_core::goal::{GoalFooter, GoalState};

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];
const GLYPHS: [GlyphTier; 2] = [GlyphTier::Blocks, GlyphTier::Ascii];
const TEXT: &str = "make a.txt contain hello and then verify it with a second check";

fn themes() -> Vec<Theme> {
    TIERS
        .iter()
        .flat_map(|color| GLYPHS.iter().map(|glyph| Theme::new(*color, *glyph, true)))
        .collect()
}

fn goal(state: GoalState, used: u64, reason: Option<&str>) -> GoalFooter {
    GoalFooter {
        text: TEXT.to_string(),
        state,
        used,
        reason: reason.map(str::to_string),
    }
}

fn input<'a>(goal: Option<&'a GoalFooter>, place: bool) -> StatusInput<'a> {
    StatusInput {
        model: Some("varco/claude-5"),
        no_model: false,
        context: Some(ContextUsage {
            used: 36_200,
            window: Some(200_000),
            free: None,
        }),
        directory: place.then_some("/Users/rhighs/repos/dithered"),
        branch: place.then_some("main"),
        goal,
        focused: true,
        ..StatusInput::default()
    }
}

fn text(input: &StatusInput<'_>, width: u16, theme: Theme) -> String {
    layout::status_line(input, width, theme)
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn the_goal_shows_at_every_width_and_tier_without_overflowing() {
    let g = goal(GoalState::Active, 3, None);
    for theme in themes() {
        for width in [40u16, 80, 120, 200] {
            let line = layout::status_line(&input(Some(&g), true), width, theme);
            assert!(measured(&line) <= usize::from(width), "{width}");
            let shown = text(&input(Some(&g), true), width, theme);
            assert!(shown.contains("varco/claude-5"), "{width}: {shown}");
            assert!(shown.contains("ctx"), "{width}: {shown}");
        }
        let wide = text(&input(Some(&g), true), 200, theme);
        assert!(wide.contains("goal 3"), "{wide}");
        assert!(wide.contains(TEXT), "{wide}");
        assert!(wide.contains("dithered"), "{wide}");
    }
}

#[test]
fn the_place_drops_before_the_goal_text_shortens() -> Result<(), Box<dyn std::error::Error>> {
    let g = goal(GoalState::Active, 3, None);
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let bare = input(Some(&g), false);
    let full = measured(&layout::status_line(&bare, 500, theme));
    let with_place = input(Some(&g), true);

    let at_full = text(&with_place, u16::try_from(full)?, theme);
    assert!(at_full.contains(TEXT), "{at_full}");
    assert!(!at_full.contains("dithered"), "{at_full}");

    let cut = text(&with_place, u16::try_from(full - 6)?, theme);
    assert!(!cut.contains(TEXT), "{cut}");
    assert!(cut.contains(theme.overflow()), "{cut}");
    assert!(cut.contains("make a.txt"), "{cut}");
    assert!(
        cut.contains("varco/claude-5") && cut.contains("ctx"),
        "{cut}"
    );
    Ok(())
}

#[test]
fn a_goal_that_cannot_fit_gives_way_and_the_model_and_context_stay() {
    let g = goal(GoalState::Active, 12, None);
    let theme = Theme::new(ColorTier::Ansi16, GlyphTier::Ascii, true);
    let base = measured(&layout::status_line(&input(None, false), 500, theme));
    for width in 20..=60u16 {
        let shown = text(&input(Some(&g), true), width, theme);
        let line = layout::status_line(&input(Some(&g), true), width, theme);
        assert!(measured(&line) <= usize::from(width), "{width}: {shown}");
        if usize::from(width) >= base {
            assert!(shown.contains("varco/claude-5"), "{width}: {shown}");
            assert!(shown.contains("ctx"), "{width}: {shown}");
        }
    }
}

#[test]
fn each_state_has_its_own_role_and_wording() -> Result<(), Box<dyn std::error::Error>> {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let cases = [
        (goal(GoalState::Active, 0, None), "goal", TextRole::Running),
        (
            goal(GoalState::Active, 7, None),
            "goal 7",
            TextRole::Running,
        ),
        (
            goal(GoalState::Paused, 25, Some("interrupted")),
            "goal paused",
            TextRole::Waiting,
        ),
        (goal(GoalState::Done, 4, None), "goal done", TextRole::Done),
    ];
    for (g, label, role) in cases {
        let segments = fitted_segments(&input(Some(&g), true), 200, theme);
        let segment = segments
            .iter()
            .find(|segment| segment.kind == SegmentKind::Goal)
            .ok_or("goal segment")?;
        assert_eq!(segment.parts[0].text, label);
        assert_eq!(segment.parts[0].role, role);
        assert!(
            segment.parts[1..]
                .iter()
                .all(|part| part.role == TextRole::Dim)
        );
    }
    Ok(())
}

#[test]
fn a_pause_reason_shows_while_there_is_room_and_gives_way_to_the_text() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let g = goal(GoalState::Paused, 25, Some("25 continuations used"));
    let wide = text(&input(Some(&g), false), 200, theme);
    assert!(
        wide.contains("goal paused (25 continuations used)"),
        "{wide}"
    );
    let narrow = text(&input(Some(&g), false), 70, theme);
    assert!(narrow.contains("goal paused"), "{narrow}");
    assert!(!narrow.contains("continuations used"), "{narrow}");
    assert!(narrow.contains("make a.txt"), "{narrow}");
}

#[test]
fn no_goal_leaves_the_status_line_as_it_was() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let shown = text(&input(None, true), 120, theme);
    assert!(!shown.contains("goal"), "{shown}");
    let segments = fitted_segments(&input(None, true), 120, theme);
    assert!(
        segments
            .iter()
            .all(|segment| segment.kind != SegmentKind::Goal)
    );
}

#[test]
fn control_characters_in_a_goal_never_reach_the_line() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let g = GoalFooter {
        text: "fix \u{1b}[31mred\u{1b}[0m thing".to_string(),
        state: GoalState::Active,
        used: 0,
        reason: None,
    };
    let shown = text(&input(Some(&g), false), 120, theme);
    assert!(!shown.contains('\u{1b}'), "{shown:?}");
}
