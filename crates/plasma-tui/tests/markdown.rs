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
            let theme = Theme::new(color, glyph);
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
            let theme = Theme::new(color, glyph);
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
        let theme = Theme::new(color, GlyphTier::Blocks);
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

fn plain_rows(lines: &[ratatui::text::Line<'static>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect()
}

#[test]
fn blockquote_lists_task_lists_nested_quotes_and_hard_breaks_keep_nesting() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = BlockId::new("nest", 0);

    let quoted_list = plain_rows(&Markdown::new().render(
        &block,
        "> - first item\n> - [x] done task\n> - [ ] open task",
        true,
        80,
        theme,
        true,
    ));
    assert_eq!(
        quoted_list,
        vec![
            format!("│ {} first item", theme.bullet()),
            format!("│ {} done task", theme.checkbox(true)),
            format!("│ {} open task", theme.checkbox(false)),
        ]
    );

    let nested_quote =
        plain_rows(&Markdown::new().render(&block, "> outer\n>\n> > inner", true, 80, theme, true));
    assert_eq!(nested_quote, vec!["│ outer", "", "│ │ inner"]);

    let multi_para_list = plain_rows(&Markdown::new().render(
        &block,
        "1. First paragraph\n\n   Second paragraph\n\n2. Next item",
        true,
        80,
        theme,
        true,
    ));
    assert_eq!(
        multi_para_list,
        vec![
            "1. First paragraph",
            "",
            "   Second paragraph",
            "",
            "2. Next item"
        ]
    );

    let hard_breaks = plain_rows(&Markdown::new().render(
        &block,
        "> line one  \n> line two\n\n- bullet one  \n  bullet two",
        true,
        80,
        theme,
        true,
    ));
    assert_eq!(
        hard_breaks,
        vec![
            "│ line one".to_string(),
            "│ line two".to_string(),
            String::new(),
            format!("{} bullet one", theme.bullet()),
            "  bullet two".to_string(),
        ]
    );
}

#[test]
fn callout_headings_and_code_blocks_preserve_the_callout_border() {
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let block = BlockId::new("callout_code", 0);
    let md = "> [!NOTE]\n> ## Title\n>\n> ```rust\n> fn hi() {}\n> ```";
    let rows = plain_rows(&Markdown::new().render(&block, md, true, 40, theme, true));
    assert!(rows.first().is_some_and(|r| r.contains("note")), "{rows:?}");
    assert!(
        rows.iter().any(|r| r.starts_with("| Title")),
        "heading inside callout keeps the quote bar: {rows:?}"
    );
    assert!(
        rows.iter().any(|r| r.starts_with("| | fn hi() {}")),
        "code block inside callout keeps the quote bar: {rows:?}"
    );
}

#[test]
fn tables_preserve_inline_styles_br_breaks_and_fit_narrow_widths() {
    use plasma_tui::layout::measured;
    use plasma_tui::theme::TextRole;
    use ratatui::style::Modifier;

    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = BlockId::new("tbl", 0);
    let md = "| Item | Notes |\n| --- | --- |\n| `foo` | **bold**<br>line two |\n| Vec<String> | *ital* |";
    let lines = Markdown::new().render(&block, md, true, 60, theme, true);
    let rows = plain_rows(&lines);
    assert!(
        rows.iter().any(|r| r.contains("foo") && r.contains("bold")),
        "{rows:?}"
    );
    assert!(rows.iter().any(|r| r.contains("line two")), "{rows:?}");
    assert!(
        rows.iter().any(|r| r.contains("Vec<String>")),
        "non-HTML angle tokens stay visible: {rows:?}"
    );
    let code_span = lines
        .iter()
        .flat_map(|l| &l.spans)
        .find(|s| s.content.contains("foo"));
    assert_eq!(
        code_span.map(|s| s.style.fg),
        Some(theme.style(TextRole::InlineCode).fg)
    );
    let bold_span = lines
        .iter()
        .flat_map(|l| &l.spans)
        .find(|s| s.content.contains("bold"));
    assert!(
        bold_span.is_some_and(|s| s.style.add_modifier.contains(Modifier::BOLD)),
        "{bold_span:?}"
    );

    let wide = "| a | b | c | d | e | f |\n| - | - | - | - | - | - |\n| alpha | beta | gamma | delta | epsilon | zeta |";
    let narrow = Markdown::new().render(&block, wide, true, 20, theme, true);
    assert!(
        narrow.iter().all(|line| measured(line) <= 20),
        "narrow table must never exceed viewport width: {:?}",
        plain_rows(&narrow)
    );

    // Every row in a structured box table aligns its borders identically, even with wrapping.
    let multi = "| Key | Description | Count |\n| --- | --- | ---: |\n| short | A longer cell value that wraps across multiple lines inside its column | 42 |\n| longer-key | Compact | 7 |";
    for (glyphs, sep) in [(GlyphTier::Blocks, '│'), (GlyphTier::Ascii, '|')] {
        let t = Theme::new(ColorTier::TrueColor, glyphs);
        let rendered = Markdown::new().render(&block, multi, true, 54, t, true);
        let rows = plain_rows(&rendered);
        assert!(rows.len() >= 7, "{rows:?}");
        let expected_w = plasma_tui::layout::measure(&rows[0]);
        assert!(expected_w <= 54, "{rows:?}");
        for r in &rows {
            assert_eq!(
                plasma_tui::layout::measure(r),
                expected_w,
                "every table row keeps identical width: {rows:?}"
            );
        }
        let col_positions: Vec<Vec<usize>> = rows
            .iter()
            .filter(|r| r.starts_with(sep))
            .map(|r| {
                r.chars()
                    .enumerate()
                    .filter_map(|(i, c)| (c == sep).then_some(i))
                    .collect()
            })
            .collect();
        assert!(!col_positions.is_empty(), "{rows:?}");
        for pos in &col_positions[1..] {
            assert_eq!(
                pos, &col_positions[0],
                "vertical borders never shift with cell text width: {rows:?}"
            );
        }
    }
}

#[test]
fn streaming_opening_fence_and_nested_four_backtick_fence_never_prematurely_highlight() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = BlockId::new("fence_stream", 0);
    let mut markdown = Markdown::new();

    // A bare opening fence line must NOT be treated as closed.
    let _ = markdown.render(&block, "```rust\n", false, 60, theme, true);
    assert!(!markdown.highlighter().loaded());
    assert_eq!(markdown.highlighter().computed(), 0);

    // A 4-backtick outer fence containing a 3-backtick example stays open across blank lines.
    let nested = "````markdown\n```rust\nfn main() {}\n```\n\nStill inside outer fence\n";
    let live = markdown.render(&block, nested, false, 60, theme, true);
    let full = Markdown::new().render(&block, nested, false, 60, theme, true);
    assert_eq!(plain_rows(&live), plain_rows(&full));
    assert!(!markdown.highlighter().loaded());
}

#[test]
fn frozen_prefix_invalidates_when_earlier_text_changes_at_same_width() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = BlockId::new("edit_prefix", 0);
    let mut markdown = Markdown::new();

    let first = "Alpha paragraph.\n\nTail one.";
    let _ = markdown.render(&block, first, false, 60, theme, true);
    let edited = "Bravo paragraph.\n\nTail two.";
    let rendered = plain_rows(&markdown.render(&block, edited, false, 60, theme, true));
    assert!(rendered.iter().any(|r| r.contains("Bravo")), "{rendered:?}");
    assert!(
        !rendered.iter().any(|r| r.contains("Alpha")),
        "{rendered:?}"
    );
}

#[test]
fn streaming_indented_continuation_reopens_the_last_frozen_list_item() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = BlockId::new("list_continuation", 0);
    let mut markdown = Markdown::new();
    let prefix = "Intro.\n\n1. First paragraph\n\n";
    markdown.render(&block, prefix, false, 60, theme, true);

    let text = format!("{prefix}   Second paragraph");
    assert_eq!(
        plain_rows(&markdown.render(&block, &text, false, 60, theme, true)),
        [
            "Intro.",
            "",
            "1. First paragraph",
            "",
            "   Second paragraph"
        ]
    );
}

#[test]
fn bare_url_inside_bold_keeps_strong_style() {
    use plasma_tui::link;
    use plasma_tui::theme::TextRole;
    use ratatui::style::Modifier;

    let theme = Theme::detect(|name| match name {
        "PLASMA_COLOR" => Some("truecolor".into()),
        "PLASMA_HYPERLINKS" => Some("on".into()),
        _ => None,
    });
    let block = BlockId::new("bold_url", 0);
    let lines =
        Markdown::new().render(&block, "**See https://example.com**", true, 80, theme, true);
    let url_span = lines
        .iter()
        .flat_map(|l| &l.spans)
        .find(|s| link::marked(&s.content));
    assert!(
        url_span.is_some_and(|s| {
            s.style.add_modifier.contains(Modifier::BOLD)
                && s.style.add_modifier.contains(Modifier::UNDERLINED)
                && s.style.fg == theme.style(TextRole::ProseStrong).fg
        }),
        "{url_span:?}"
    );
}
