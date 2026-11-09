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
        fast,
        focused: true,
        ..StatusInput::default()
    }
}

#[test]
fn fast_shows_as_a_word_after_the_effort_at_every_tier() {
    let segments = layout::status_segments(&input(true));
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
        layout::status_segments(&input(false))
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
