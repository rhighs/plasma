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

#[test]
fn strong_prose_has_its_own_style_without_recoloring_code() -> Result<(), Box<dyn std::error::Error>>
{
    use plasma_tui::theme::TextRole;
    use ratatui::style::Modifier;

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph, true);
            let block = BlockId::new("strong", 0);
            let mut markdown = Markdown::new();
            let text = "plain **bold *nested* `literal` [link](https://example.com)** plain";
            let live = markdown.render(&block, text, false, 80, theme, true);
            let done = markdown.render(&block, text, true, 80, theme, true);
            assert_eq!(live, done);
            let spans: Vec<_> = done.iter().flat_map(|line| &line.spans).collect();
            let strong = theme.style(TextRole::ProseStrong).fg;
            assert_eq!(
                strong == theme.style(TextRole::Primary).fg,
                color == ColorTier::Mono
            );
            for word in ["bold", "nested", "link", "literal"] {
                let span = spans
                    .iter()
                    .find(|span| span.content.contains(word))
                    .ok_or(word)?;
                assert!(span.style.add_modifier.contains(Modifier::BOLD), "{span:?}");
                assert_eq!(
                    span.style.fg,
                    if word == "literal" {
                        theme.style(TextRole::InlineCode).fg
                    } else {
                        strong
                    }
                );
            }
        }
    }
    Ok(())
}

#[test]
fn tab_indented_code_keeps_its_indentation() {
    let text = "```go\nfunc main() {\n\tif ok {\n\t\treturn\n\t}\n}\n```\n\n```\n\tplain\n```";
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        let theme = Theme::new(color, GlyphTier::Blocks, true);
        let block = BlockId::new("tabs", 0);
        let lines = Markdown::new().render(&block, text, true, 80, theme, true);
        let rows: Vec<String> = lines
            .iter()
            .map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(rows.iter().all(|row| !row.contains('\t')), "{rows:?}");
        let col = |code: &str| rows.iter().find_map(|row| row.find(code));
        let base = col("func main() {").unwrap_or_default();
        assert_eq!(col("if ok {"), Some(base + 4), "{rows:?}");
        assert_eq!(col("return"), Some(base + 8), "{rows:?}");
        assert_eq!(col("plain"), Some(base + 4), "{rows:?}");
    }
}
