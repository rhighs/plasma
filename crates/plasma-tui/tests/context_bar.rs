//! The status line's context bar: fill, the compaction marker, both glyph
//! tiers and every colour tier.

use plasma_tui::layout::{self, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::ContextUsage;

fn bar(used: u64, free: Option<u64>, glyphs: GlyphTier, color: ColorTier) -> String {
    let input = StatusInput {
        context: Some(ContextUsage {
            used,
            window: Some(100_000),
            free,
        }),
        focused: true,
        ..StatusInput::default()
    };
    layout::status_line(&input, 120, Theme::new(color, glyphs, true))
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect()
}

#[test]
fn the_bar_fills_with_the_context_and_marks_where_compaction_starts() {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        assert!(
            bar(30_000, Some(20_000), GlyphTier::Blocks, color)
                .contains("ctx ▰▰▰▱▱▱▱▱│▱ 30.0%/100k"),
            "{color:?}"
        );
        assert!(
            bar(30_000, Some(20_000), GlyphTier::Ascii, color)
                .contains("ctx ###-----|- 30.0%/100k"),
            "{color:?}"
        );
        assert!(
            bar(30_000, None, GlyphTier::Ascii, color).contains("ctx ###------- 30.0%/100k"),
            "no marker while the buffer is unknown"
        );
    }
}
