mod common;

use plasma_tui::{
    composer, layout,
    theme::{ColorTier, GlyphTier, TextRole, Theme},
};
use plasma_tui_core::prompt::{PendingPhase, PendingPrompt};
use ratatui::layout::Rect;

fn pending(phase: PendingPhase, text: &str) -> PendingPrompt {
    PendingPrompt {
        text: text.into(),
        label: phase.label().into(),
        attachments: 0,
        phase,
        intent: if phase == PendingPhase::Steer {
            plasma_protocol::InputIntent::Steer
        } else {
            plasma_protocol::InputIntent::Queue
        },
    }
}

fn text(lines: &[ratatui::text::Line<'_>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn pending_stack_has_two_previews_and_an_overflow_count_in_every_tier() {
    let prompts = vec![
        pending(PendingPhase::Queued, "Update docs"),
        pending(PendingPhase::Steer, "Keep the public API"),
        pending(PendingPhase::Queued, "Check migrations"),
        pending(PendingPhase::Queued, "Run tests"),
    ];
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let lines = composer::pending_lines(&prompts, 90, 3, 0.0, theme);
            assert_eq!(lines.len(), 3);
            let mark = theme.user_mark();
            assert_eq!(
                text(&lines),
                format!(
                    "{mark} Keep the public API\n1 queued next turn: Update docs\n  +2 pending"
                )
            );
            assert_eq!(lines[0].spans[0].style, theme.style(TextRole::Faint));
            assert_eq!(lines[0].spans[1].style, theme.user_style());
            let compact = composer::pending_lines(&prompts, 45, 1, 0.0, theme);
            assert_eq!(
                text(&compact),
                format!("{mark} 4 pending: Keep the public API")
            );
            for width in 0..45 {
                for line in composer::pending_lines(&prompts, width, 3, 0.0, theme) {
                    assert!(line.width() <= usize::from(width));
                }
            }
        }
    }
}

#[test]
fn pending_user_row_keeps_the_attachment_count_when_the_preview_is_clipped() {
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let mut prompt = pending(PendingPhase::Steer, "Keep the public API");
    prompt.attachments = 2;
    let lines = composer::pending_lines(&[prompt], 18, 1, 0.0, theme);
    assert_eq!(text(&lines), "> 2 attached: Kee~");
}

#[test]
fn pending_spinner_moves_without_animating_the_prompt_and_is_static_in_mono() {
    let prompts = vec![pending(PendingPhase::Submitting, "Original prompt")];
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Ascii);
    let first = composer::pending_lines(&prompts, 90, 1, 0.0, theme);
    let next = composer::pending_lines(&prompts, 90, 1, 200.0, theme);
    assert_ne!(first[0].spans[0].content, next[0].spans[0].content);
    assert_eq!(first[0].spans[1], next[0].spans[1]);
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    assert_eq!(
        composer::pending_lines(&prompts, 90, 1, 0.0, mono),
        composer::pending_lines(&prompts, 90, 1, 200.0, mono)
    );
}

#[test]
fn compact_pending_layout_keeps_working_prompt_status_and_transcript() {
    for height in 6..=10 {
        for agents in 0..=4 {
            for prompt in 1..=8 {
                let view = layout::viewport_with_pending(
                    Rect::new(0, 0, 80, height),
                    prompt,
                    0,
                    true,
                    agents,
                    3,
                );
                assert_eq!(view.live.height, 1);
                assert!(view.pending.height >= 1);
                assert!(view.prompt.height >= 1);
                assert!(view.tail.height >= 1);
                assert_eq!(view.status.height, 1);
                assert!(view.live.bottom() <= view.pending.y);
                assert_eq!(view.pending.bottom(), view.rule.y);
            }
        }
    }
}

#[test]
fn pending_layout_is_safe_for_zero_and_offset_rectangles() {
    for height in 0..32 {
        for width in 0..8 {
            let area = Rect::new(4, 7, width, height);
            let view = layout::viewport_with_pending(area, 100, 100, true, 100, 100);
            let rects = [
                view.tail,
                view.request,
                view.live,
                view.pending,
                view.rule,
                view.prompt,
                view.bottom,
                view.agents,
                view.status,
            ];
            for rect in rects {
                assert_eq!(rect.intersection(area), rect);
            }
            for pair in rects.windows(2) {
                assert!(pair[0].bottom() <= pair[1].y);
            }
        }
    }
}

#[test]
fn pending_stack_is_above_the_composer_in_the_drawn_screen()
-> Result<(), Box<dyn std::error::Error>> {
    use plasma_tui::runtime::{Screen, render_screen};
    use ratatui::{Terminal, backend::TestBackend, text::Line};
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Ascii);
    let prompts = vec![
        pending(PendingPhase::Steer, "Keep API"),
        pending(PendingPhase::Queued, "Update docs"),
        pending(PendingPhase::Queued, "More"),
    ];
    for height in 6..=12 {
        let rows = layout::viewport_with_pending(Rect::new(0, 0, 80, height), 1, 0, true, 2, 3)
            .pending
            .height;
        let screen = Screen {
            tail: vec![Line::from("transcript")],
            live: Some(Line::from("Working")),
            pending: composer::pending_lines(&prompts, 80, rows, 0.0, theme),
            rule: Some(layout::rule_line(80, theme)),
            prompt: vec![Line::from("draft")],
            agents: vec![Line::from("agent")],
            status: Line::from("status"),
            ..Screen::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(80, height))?;
        terminal.draw(|frame| render_screen(frame, &screen, theme))?;
        let buffer = terminal.backend().buffer();
        let lines: Vec<String> = (0..height)
            .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        let position = |needle: &str| lines.iter().position(|line| line.contains(needle));
        assert!(position("Working") < position("Keep API"), "{lines:?}");
        assert!(position("Keep API") < position("draft"), "{lines:?}");
        assert!(position("transcript").is_some(), "{lines:?}");
        assert!(position("status").is_some(), "{lines:?}");
    }
    Ok(())
}

#[test]
fn a_prompt_renders_without_a_step_label() {
    use plasma_tui::transcript::Renderer;
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Ascii);
    let mut state = common::ready();
    common::load(
        &mut state,
        vec![common::user("msg_prompt", "A visible prompt", 1.0)],
    );
    let mut renderer = Renderer::new(theme);
    let blocks = state.blocks();
    let history = renderer.render_item(plasma_tui::transcript::Item::Block(&blocks[0]), 0.0, 80);
    assert!(!text(&history).contains("You"));
    assert!(!text(&history).contains("included in step"));
    assert_eq!(text(&history).matches("A visible prompt").count(), 1);
}
