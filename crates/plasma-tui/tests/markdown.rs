use plasma_tui::markdown::Markdown;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::BlockId;

#[test]
fn streaming_paragraphs_keep_their_spacing_without_reparsing_the_prefix() {
    let block = BlockId::new("msg_a", 0);
    let stream = "**Locating agent test definitions**\n\nThe backoff doubles each attempt, \
                  so the third attempt waits four times the base delay.\n\nDone.";
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph, true);
            for width in [24, 80] {
                let mut markdown = Markdown::new();
                let mut text = String::new();
                for value in stream.chars() {
                    text.push(value);
                    let before = markdown.parses();
                    let lines = markdown.render(&block, &text, false, width, theme, true);
                    assert_eq!(
                        markdown.parses() - before,
                        1 + u64::from(text.ends_with("\n\n")),
                        "only new stable paragraphs and the live tail are parsed: {text:?}"
                    );
                    assert_eq!(
                        lines,
                        Markdown::new().render(&block, &text, true, width, theme, true),
                        "after {text:?}, width {width}, theme {theme:?}"
                    );
                }
            }
        }
    }
}
