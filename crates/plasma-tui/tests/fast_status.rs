use plasma_tui::layout::{self, SegmentKind, StatusInput, fitted_segments};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];
const GLYPHS: [GlyphTier; 2] = [GlyphTier::Blocks, GlyphTier::Ascii];

fn input(fast: bool) -> StatusInput<'static> {
    StatusInput {
        model: Some("chatgpt/gpt-6-astra#high"),
        no_model: false,
        fast,
        focused: true,
        ..StatusInput::default()
    }
}

#[test]
fn fast_shows_as_a_word_after_the_effort_at_every_tier() {
    let segments = layout::status_segments(
        &input(true),
        Theme::new(ColorTier::Mono, GlyphTier::Blocks, true),
    );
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
    assert!(
        layout::status_segments(
            &input(false),
            Theme::new(ColorTier::Mono, GlyphTier::Blocks, true)
        )
        .iter()
        .all(|s| s.text() != "fast")
    );
    for color in TIERS {
        for glyph in GLYPHS {
            let theme = Theme::new(color, glyph, true);
            let line: String = layout::status_line(&input(true), 80, theme)
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(line.contains("fast"), "{color:?} {glyph:?}: {line}");
            assert!(
                fitted_segments(&input(true), 80, theme)
                    .iter()
                    .any(|s| s.text() == "fast")
            );
        }
    }
}

fn status_text(input: &StatusInput<'_>, theme: Theme) -> String {
    layout::status_line(input, 80, theme)
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn a_default_effort_and_a_missing_model_render_at_every_tier() {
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
    let segments =
        layout::status_segments(&dflt, Theme::new(ColorTier::Mono, GlyphTier::Blocks, true));
    assert_eq!(segments[1].text(), "default (medium)");
    assert_eq!(segments[1].parts[0].role, TextRole::Dim);
    let segments =
        layout::status_segments(&none, Theme::new(ColorTier::Mono, GlyphTier::Blocks, true));
    assert_eq!(segments[0].text(), "no model");
    assert_eq!(segments[0].parts[0].role, TextRole::Warning);
    for color in TIERS {
        for glyph in GLYPHS {
            let theme = Theme::new(color, glyph, true);
            assert!(status_text(&dflt, theme).contains("default (medium)"));
            assert!(status_text(&none, theme).contains("no model"));
        }
    }
}
