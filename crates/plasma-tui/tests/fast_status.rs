mod common;

use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::{ContextUsage, Msg, update};

#[test]
fn context_usage_shows_percent_and_tokens_without_a_bar() {
    let input = StatusInput {
        context: Some(ContextUsage {
            used: 40_000,
            window: Some(200_000),
            free: None,
        }),
        ..StatusInput::default()
    };
    let segments = layout::status_segments(&input);
    assert_eq!(segments[0].kind, SegmentKind::Context);
    assert_eq!(segments[0].text(), "20% 40k/200k");
}

#[test]
fn model_effort_fast_and_a_missing_model_render_at_every_tier() {
    let fast = StatusInput {
        model: Some("chatgpt/gpt-6-astra#high"),
        fast: true,
        focused: true,
        ..StatusInput::default()
    };
    let dflt = StatusInput {
        model: Some("varco/glm-5.3-flash#default (medium)"),
        focused: true,
        ..StatusInput::default()
    };
    let none = StatusInput {
        no_model: true,
        focused: true,
        ..StatusInput::default()
    };
    let segments = layout::status_segments(&fast);
    let kinds: Vec<_> = segments.iter().map(|s| (s.kind, s.text())).collect();
    assert_eq!(
        kinds,
        vec![
            (SegmentKind::Model, "chatgpt/gpt-6-astra".to_string()),
            (SegmentKind::Reasoning, "high".to_string()),
            (SegmentKind::Keyword, "fast".to_string()),
        ]
    );
    assert_eq!(segments[2].parts[0].role, TextRole::Info);
    let segments = layout::status_segments(&dflt);
    assert_eq!(segments[1].parts[0].role, TextRole::Dim);
    assert!(segments.iter().all(|s| s.text() != "fast"));
    let segments = layout::status_segments(&none);
    assert_eq!(segments[0].text(), "no model");
    assert_eq!(segments[0].parts[0].role, TextRole::Warning);
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let text = |input: &StatusInput<'_>| -> String {
                layout::status_line(input, 80, theme)
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            };
            assert!(text(&fast).contains("fast"), "{color:?} {glyph:?}");
            assert!(text(&dflt).contains("default (medium)"));
            assert!(text(&none).contains("no model"));
        }
    }
}

#[test]
fn the_status_line_shows_the_model_and_never_an_agent() {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(common::session("ses_1", None, 1.0))),
    );
    let footer = state.footer();
    assert_eq!(footer.model.as_deref(), Some("anthropic/claude"));
    let input = StatusInput {
        model: footer.model.as_deref(),
        focused: true,
        ..StatusInput::default()
    };
    let text: String =
        layout::status_line(&input, 80, Theme::new(ColorTier::Mono, GlyphTier::Ascii))
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
    assert!(text.contains("anthropic/claude"), "{text}");
    assert!(!text.contains("explore") && !text.contains('·'), "{text}");
}
