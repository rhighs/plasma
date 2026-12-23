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
                    assert!(
                        markdown.parses() - before <= 1,
                        "only new stable paragraphs or the live tail are parsed: {text:?}"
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
                    match word {
                        "literal" => theme.style(TextRole::InlineCode).fg,
                        "link" => theme.style(TextRole::Link).fg,
                        _ => strong,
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

    let _ = markdown.render(&block, "```rust\n", false, 60, theme, true);
    assert!(!markdown.highlighter().loaded());
    assert_eq!(markdown.highlighter().computed(), 0);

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
fn streamed_multi_paragraph_lists_match_the_closed_rows_at_every_character() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = BlockId::new("list_stream", 0);
    let stream = (1..=3)
        .map(|n| {
            format!(
                "{n}. **Step {n}**\n\n   Explain why this step matters.\n\n   - check the result\n\n"
            )
        })
        .collect::<String>();
    let shown = |lines: Vec<_>| {
        plain_rows(&lines)
            .into_iter()
            .filter(|row| !row.trim().is_empty())
            .collect::<Vec<_>>()
    };
    for width in [24, 60] {
        let mut markdown = Markdown::new();
        for end in 1..=stream.len() {
            let text = &stream[..end];
            let (before, last) = text.split_at(text.rfind('\n').map_or(0, |i| i + 1));
            let held = !last.is_empty() && last.chars().all(|c| c.is_ascii_digit());
            let expected = if held { before } else { text };
            assert_eq!(
                shown(markdown.render(&block, text, false, width, theme, true)),
                shown(Markdown::new().render(&block, expected, true, width, theme, true)),
                "after {text:?}, width {width}"
            );
        }
    }
}

#[test]
fn streamed_list_markers_never_turn_the_intro_into_a_heading_or_drop_rows() {
    let block = BlockId::new("marker_stream", 0);
    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            for stream in [
                "Things to do:\n- first\n- second\n",
                "Steps:\n\n1. **One** a\n\n2. **Two** b\n",
            ] {
                let mut markdown = Markdown::new();
                let mut prev = 0;
                for end in 1..=stream.len() {
                    let text = &stream[..end];
                    let intro = text.lines().next().unwrap_or_default();
                    let rows = plain_rows(&markdown.render(&block, text, false, 40, theme, true));
                    assert_eq!(
                        rows.first().map(|row| row.trim_end()),
                        Some(intro.trim_end()),
                        "after {text:?}, theme {theme:?}"
                    );
                    assert!(
                        rows.len() >= prev,
                        "rows dropped from {prev} after {text:?}, theme {theme:?}: {rows:?}"
                    );
                    prev = rows.len();
                }
                assert_eq!(
                    markdown.render(&block, stream, false, 40, theme, true),
                    Markdown::new().render(&block, stream, true, 40, theme, true)
                );
            }
        }
    }
}

#[test]
fn marker_like_last_lines_show_once_closed_or_inside_an_open_fence() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = BlockId::new("marker_end", 0);
    let rows =
        |text, closed| plain_rows(&Markdown::new().render(&block, text, closed, 40, theme, true));

    assert_eq!(rows("Total:\n\n2", true), ["Total:", "", "2"]);
    assert_eq!(
        rows("Things to do:\n-", true),
        rows("## Things to do:", true)
    );
    let fenced = rows("```\nanswer\n42", false);
    assert!(fenced.iter().any(|row| row.contains("42")), "{fenced:?}");
}

#[test]
fn bare_url_marks_balanced_delimiters_but_not_surrounding_punctuation() {
    use plasma_tui::link;
    use unicode_segmentation::UnicodeSegmentation;

    let theme = Theme::detect(|name| (name == "PLASMA_HYPERLINKS").then(|| "on".into()));
    let block = BlockId::new("url", 0);
    for (url, suffix) in [
        ("https://example.test/wiki/Function_(math)", ""),
        ("https://example.test/(a_(b))", ")."),
        ("http://[::1]", "],"),
        ("https://example.test/plain", ")!"),
    ] {
        let source = format!("See ({url}{suffix}");
        let lines = Markdown::new().render(&block, &source, true, 80, theme, true);
        let mut visible = String::new();
        let mut linked = String::new();
        for span in lines.iter().flat_map(|line| &line.spans) {
            for cell in span.content.graphemes(true) {
                let (text, target) = link::split(cell);
                visible.push_str(text);
                if let Some(target) = target {
                    assert_eq!(target, url);
                    linked.push_str(text);
                }
            }
        }
        assert_eq!(visible, source);
        assert_eq!(linked, url);
    }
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
                && s.style.fg == theme.style(TextRole::Link).fg
        }),
        "{url_span:?}"
    );
}

#[test]
fn left_aligned_headings_and_compact_fences_and_tables() {
    use plasma_tui::layout::measured;

    let h1_rule = |t: Theme| t.heavy_rule(1).chars().next().unwrap_or('=');
    let h2_rule = |t: Theme| t.rule(1).chars().next().unwrap_or('-');

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            for width in [40u16, 160u16] {
                let expected_prose = usize::from(width.min(120));
                let md = "# Alpha Heading\n\n## Beta Heading";
                let lines =
                    Markdown::new().render(&BlockId::new("hd", 0), md, true, width, theme, true);
                let rows = plain_rows(&lines);
                assert_eq!(rows.len(), 3, "{color:?} {glyphs:?} w={width}: {rows:?}");
                assert!(rows[0].starts_with("Alpha Heading "), "{rows:?}");
                assert!(rows[0].ends_with(h1_rule(theme)), "{rows:?}");
                assert_eq!(measured(&lines[0]), expected_prose, "{rows:?}");
                assert!(rows[1].is_empty(), "{rows:?}");
                assert!(rows[2].starts_with("Beta Heading "), "{rows:?}");
                assert!(rows[2].ends_with(h2_rule(theme)), "{rows:?}");
                assert_eq!(measured(&lines[2]), expected_prose, "{rows:?}");

                let lang_fence = "```rust\nlet a = 1;\nlet b = 2;\n```";
                let lang_lines = Markdown::new().render(
                    &BlockId::new("cf1", 0),
                    lang_fence,
                    true,
                    width,
                    theme,
                    true,
                );
                let lang_rows = plain_rows(&lang_lines);
                assert_eq!(
                    lang_rows.len(),
                    2,
                    "{color:?} non-opaque uses bar prefix without dark bg box, w={width}: {lang_rows:?}"
                );
                assert!(
                    lang_rows.iter().all(|r| !r.trim().is_empty()),
                    "no empty padding rows in language fence: {lang_rows:?}"
                );

                let plain_fence = "```\nplain one\nplain two\n```";
                let plain_lines = Markdown::new().render(
                    &BlockId::new("cf2", 0),
                    plain_fence,
                    true,
                    width,
                    theme,
                    true,
                );
                let plain_f_rows = plain_rows(&plain_lines);
                assert_eq!(
                    plain_f_rows.len(),
                    2,
                    "{color:?} w={width}: {plain_f_rows:?}"
                );
                assert!(
                    plain_f_rows.iter().all(|r| !r.trim().is_empty()),
                    "no empty padding rows in unlabeled fence: {plain_f_rows:?}"
                );

                let tbl = "| Key | Description |\n| --- | --- |\n| k1 | First multi word description that wraps cleanly |\n| k2 | Second multi word description that wraps cleanly |";
                let tbl_lines =
                    Markdown::new().render(&BlockId::new("tb", 0), tbl, true, 40, theme, true);
                let tbl_rows = plain_rows(&tbl_lines);
                let mid_char = match glyphs {
                    GlyphTier::Blocks => '├',
                    GlyphTier::Ascii => '+',
                };
                let divider_rows: Vec<&String> = tbl_rows
                    .iter()
                    .enumerate()
                    .filter(|(i, r)| *i > 0 && *i + 1 < tbl_rows.len() && r.starts_with(mid_char))
                    .map(|(_, r)| r)
                    .collect();
                assert_eq!(
                    divider_rows.len(),
                    1,
                    "only one divider below header, zero mid-body dividers: {tbl_rows:?}"
                );
                assert!(tbl_lines.iter().all(|l| measured(l) <= 40), "{tbl_rows:?}");
            }
        }
    }
}

#[test]
fn narrow_code_fence_language_headers_empty_fences_and_tabbed_headings_stay_bounded_and_clean() {
    use plasma_tui::layout::measured;

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);

            let empty_rust = Markdown::new().render(
                &BlockId::new("empty_rust", 0),
                "```rust\n```",
                true,
                40,
                theme,
                true,
            );
            let empty_rows = plain_rows(&empty_rust);
            assert_eq!(
                empty_rows.len(),
                1,
                "{color:?} {glyphs:?} non-opaque empty rust fence: {empty_rows:?}"
            );
            assert!(
                empty_rust.iter().all(|l| measured(l) <= 40),
                "{empty_rows:?}"
            );
            assert!(
                empty_rust
                    .iter()
                    .flat_map(|l| &l.spans)
                    .all(|s| s.style.bg.is_none()),
                "non-opaque fence must never emit a dark bg box: {empty_rust:?}"
            );

            let opaque = Theme::detect(|k| match k {
                "PLASMA_THEME_BACKGROUND" => Some("opaque".into()),
                "PLASMA_GLYPHS" => Some(match glyphs {
                    GlyphTier::Blocks => "blocks".into(),
                    GlyphTier::Ascii => "ascii".into(),
                }),
                _ => None,
            })
            .with_color_tier(color);
            let empty_opaque = Markdown::new().render(
                &BlockId::new("empty_rust_opaque", 0),
                "```rust\n```",
                true,
                40,
                opaque,
                true,
            );
            let expected_opaque = if color == ColorTier::Mono { 1 } else { 2 };
            assert_eq!(
                empty_opaque.len(),
                expected_opaque,
                "{color:?} {glyphs:?} opaque empty rust fence: {empty_opaque:?}"
            );

            for width in [10u16, 20u16, 39u16] {
                for md in [
                    "```typescript\nconst a = 1;\n```",
                    "```javascript-very-long-language-tag-name\nx\n```",
                    "> ```typescript\n> const a = 1;\n> ```",
                ] {
                    let lines = Markdown::new().render(
                        &BlockId::new("long_lang", 0),
                        md,
                        true,
                        width,
                        theme,
                        true,
                    );
                    let rows = plain_rows(&lines);
                    for (line, row) in lines.iter().zip(&rows) {
                        assert!(
                            measured(line) <= usize::from(width),
                            "{color:?} {glyphs:?} w={width} overflow {}: {row:?}",
                            measured(line)
                        );
                        assert!(!row.contains('\t'), "raw tab leaked: {row:?}");
                    }
                }
            }

            let tabbed =
                "# First\tTabbed\tHeading\n\n## Second\tHeading\n\nBody\tprose and `inline\tcode`.";
            for width in [20u16, 80u16] {
                let lines = Markdown::new().render(
                    &BlockId::new("tab_md", 0),
                    tabbed,
                    true,
                    width,
                    theme,
                    true,
                );
                let rows = plain_rows(&lines);
                for (line, row) in lines.iter().zip(&rows) {
                    assert!(
                        measured(line) <= usize::from(width),
                        "{color:?} {glyphs:?} w={width} overflow: {row:?}"
                    );
                    assert!(
                        !row.contains('\t'),
                        "{color:?} {glyphs:?} w={width} raw tab in markdown: {row:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn streaming_prose_with_pipes_renders_immediately_while_unclosed_tables_wait() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut md = Markdown::new();
    let id = BlockId::new("pipe_prose", 0);
    let prose = "Compare modes: A | B | C while streaming";
    let rendered = plain_rows(&md.render(&id, prose, false, 80, theme, true)).join("\n");
    assert!(
        rendered.contains("Compare modes: A | B | C while streaming"),
        "ordinary streaming prose with pipes must not be hidden: {rendered:?}"
    );

    let table_id = BlockId::new("open_table", 0);
    let open_table = "Intro line.\n\n| Key | Value |\n| --- | --- |\n| one | 1 |";
    let table_rendered =
        plain_rows(&md.render(&table_id, open_table, false, 80, theme, true)).join("\n");
    assert!(table_rendered.contains("Intro line."), "{table_rendered:?}");
    assert!(
        !table_rendered.contains("one"),
        "genuinely unclosed GFM table should still wait until closed: {table_rendered:?}"
    );

    let closed_table =
        plain_rows(&md.render(&table_id, open_table, true, 80, theme, true)).join("\n");
    assert!(closed_table.contains("one"), "{closed_table:?}");
}

#[test]
fn committed_boundary_and_prefix_rows_stay_immutable_as_streaming_extends() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut md = Markdown::new();
    let id = BlockId::new("stream_boundary", 0);

    assert_eq!(
        plasma_tui::markdown::committed_boundary("First para\n\n"),
        0
    );
    assert_eq!(
        plasma_tui::markdown::committed_boundary("- item\n\n  continuation"),
        0
    );

    let step1 = "First paragraph here.\n\nSecond paragraph starts";
    let b1 = plasma_tui::markdown::committed_boundary(step1);
    assert!(b1 > 0 && &step1[..b1] == "First paragraph here.\n\n");
    let lines1 = md.render(&id, step1, false, 80, theme, true);
    let prefix1 = md.committed_prefix_rows(&id, step1, 80, theme);
    assert!(prefix1 > 0 && prefix1 < lines1.len());

    let step2 = "First paragraph here.\n\nSecond paragraph starts and grows.\n\nThird begins";
    let lines2 = md.render(&id, step2, false, 80, theme, true);
    assert_eq!(
        plain_rows(&lines1[..prefix1]),
        plain_rows(&lines2[..prefix1]),
        "committed prefix rows must never shift when later paragraphs arrive"
    );
}

#[test]
fn rules_inside_quotes_callouts_and_lists_keep_their_container_prefix() {
    use unicode_width::UnicodeWidthStr;

    let cases = [
        ("quote", "> above\n>\n> ---\n>\n> below"),
        ("callout", "> [!NOTE]\n> above\n>\n> ---\n>\n> below"),
        ("list", "- above\n\n  ---\n\n  below"),
        ("nested", "> > above\n> >\n> > ---\n> >\n> > below"),
    ];
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let unit = theme.rule(1);
            for width in [24u16, 80] {
                for (name, text) in cases {
                    let block = BlockId::new("rule", 0);
                    let rows: Vec<String> = Markdown::new()
                        .render(&block, text, true, width, theme, true)
                        .iter()
                        .map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect())
                        .collect();
                    let ctx = format!("{name} {color:?} {glyph:?} {width}: {rows:#?}");
                    for row in &rows {
                        assert!(row.width() <= usize::from(width), "{ctx}");
                    }
                    let below = rows.iter().find(|r| r.ends_with("below")).expect(&ctx);
                    let prefix = below.trim_end_matches("below");
                    assert!(!prefix.trim().is_empty() || name == "list", "{ctx}");
                    let rule = rows
                        .iter()
                        .find(|r| {
                            r.starts_with(prefix) && r.ends_with(unit.as_str()) && {
                                let rest = &r[prefix.len()..];
                                rest.len() > 1 && rest.chars().all(|c| unit.starts_with(c))
                            }
                        })
                        .expect(&ctx);
                    assert_eq!(rule.width(), usize::from(width), "{ctx}");
                }
            }
        }
    }
}
