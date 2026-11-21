use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};

fn low(texts: &[String]) -> StatusInput<'_> {
    StatusInput {
        model: Some("anthropic/claude"),
        resources: texts,
        focused: true,
        ..StatusInput::default()
    }
}

#[test]
fn a_low_resource_is_a_warning_segment_until_it_clears() {
    let texts = vec!["disk low: 3.1 GiB free".to_string()];
    let segments = layout::status_segments(&low(&texts));
    let seg = segments
        .iter()
        .find(|s| s.kind == SegmentKind::Resources)
        .map(|s| (s.text(), s.parts[0].role));
    assert_eq!(
        seg,
        Some(("disk low: 3.1 GiB free".to_string(), TextRole::Warning))
    );
    assert!(
        layout::status_segments(&low(&[]))
            .iter()
            .all(|s| s.kind != SegmentKind::Resources)
    );
}

#[test]
fn every_low_resource_shows_in_every_tier_and_width() {
    let texts = vec![
        "disk low: 3.1 GiB free".to_string(),
        "memory low: 0.8 GiB available".to_string(),
    ];
    for colors in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(colors, glyphs);
            for width in [58u16, 60, 100] {
                let line = layout::status_line(&low(&texts), width, theme).to_string();
                assert!(
                    line.contains("disk low: 3.1 GiB free"),
                    "{colors:?} {width}: {line}"
                );
            }
            let line = layout::status_line(&low(&texts), 120, theme).to_string();
            assert!(line.contains("memory low: 0.8 GiB available"), "{line}");
        }
    }
}
