use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::ContextUsage;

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
    let segments = layout::fitted_segments(&input, u16::MAX, Theme::default());
    assert_eq!(segments[0].kind, SegmentKind::Context);
    assert_eq!(segments[0].text(), "20% 40k/200k");
}

#[test]
fn model_effort_and_a_missing_model_render_at_every_tier() {
    let explicit = StatusInput {
        model: Some("openai/gpt-6-astra#high"),
        focused: true,
        ..StatusInput::default()
    };
    let dflt = StatusInput {
        model: Some("gateway/glm-5.3-flash#default (medium)"),
        focused: true,
        ..StatusInput::default()
    };
    let none = StatusInput {
        no_model: true,
        focused: true,
        ..StatusInput::default()
    };
    let segments = layout::fitted_segments(&explicit, u16::MAX, Theme::default());
    let kinds: Vec<_> = segments.iter().map(|s| (s.kind, s.text())).collect();
    assert_eq!(
        kinds,
        vec![
            (SegmentKind::Model, "openai/gpt-6-astra".to_string()),
            (SegmentKind::Reasoning, "high".to_string()),
        ]
    );
    let segments = layout::fitted_segments(&dflt, u16::MAX, Theme::default());
    assert_eq!(segments[1].parts[0].role, TextRole::Dim);
    let segments = layout::fitted_segments(&none, u16::MAX, Theme::default());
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
            assert!(text(&explicit).contains("high"), "{color:?} {glyph:?}");
            assert!(text(&dflt).contains("default (medium)"));
            assert!(text(&none).contains("no model"));
        }
    }
}
#[test]
fn status_line_retains_shortened_long_cjk_directory_and_branch_at_80_cols() {
    let long_cjk = "/日本語ディレクトリ名テストテストテストテストテスト";
    let input = StatusInput {
        model: Some("anthropic/claude-sonnet-4"),
        directory: Some(long_cjk),
        branch: Some("main"),
        focused: true,
        ..StatusInput::default()
    };
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let line = layout::status_line(&input, 80, theme);
            let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            assert!(
                layout::measure(&text) <= 80,
                "{color:?} {glyph:?}: {text:?}"
            );
            assert!(text.contains("anthropic/claude-sonnet-4"), "{text:?}");
            assert!(text.contains("日本語"), "{color:?} {glyph:?}: {text:?}");
            assert!(text.contains("main"), "{color:?} {glyph:?}: {text:?}");
            assert!(
                text.contains(theme.overflow()),
                "{color:?} {glyph:?}: {text:?}"
            );
        }
    }

    let long_ascii = "/a_very_long_directory_component_exceeding_32_columns";
    let ascii_input = StatusInput {
        model: Some("anthropic/claude-sonnet-4"),
        directory: Some(long_ascii),
        branch: Some("main"),
        focused: true,
        ..StatusInput::default()
    };
    let ascii_line = layout::status_line(
        &ascii_input,
        80,
        Theme::new(ColorTier::Mono, GlyphTier::Ascii),
    );
    let ascii_text: String = ascii_line
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(ascii_text.is_ascii(), "{ascii_text:?}");
    assert!(ascii_text.contains("a_very_long"), "{ascii_text:?}");
    assert!(ascii_text.contains("main"), "{ascii_text:?}");
}

#[test]
fn status_line_normalizes_newlines_and_tabs_without_joining_words() {
    let input = StatusInput {
        model: Some("provider/\nmodel\tv2#high\teffort\nmode"),
        directory: Some("/tmp/proj\nname\tdir"),
        branch: Some("feat\nbranch\t1"),
        focused: true,
        ..StatusInput::default()
    };
    let segments = layout::fitted_segments(&input, u16::MAX, Theme::default());
    let model = segments
        .iter()
        .find(|s| s.kind == SegmentKind::Model)
        .map(layout::Segment::text);
    let reasoning = segments
        .iter()
        .find(|s| s.kind == SegmentKind::Reasoning)
        .map(layout::Segment::text);
    let place = segments
        .iter()
        .find(|s| s.kind == SegmentKind::Place)
        .map(layout::Segment::text);
    assert_eq!(model.as_deref(), Some("provider/ model v2"));
    assert_eq!(reasoning.as_deref(), Some("high effort mode"));
    assert_eq!(place.as_deref(), Some("/tmp/proj name dir feat branch 1"));

    for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyph);
        for width in [40u16, 120] {
            let line = layout::status_line(&input, width, theme);
            let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            assert!(!text.contains('\t') && !text.contains('\n'), "{text:?}");
            assert!(
                layout::measure(&text) <= usize::from(width),
                "w={width}: {text:?}"
            );
        }
    }
}
