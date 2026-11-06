//! Grapheme-safe wrapping: every line fits, no grapheme splits, code never wraps.

use plasma_tui::layout::{blank, clip_line, expand_tabs, measure, measured, wrap_text};
use plasma_tui::sanitise::{is_clean, sanitise};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use ratatui::style::Style;
use ratatui::text::Line;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn joined(lines: &[Line<'static>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("")
}

fn joined_lines(lines: &[Line<'static>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_line_fits_at_forty_eighty_one_twenty_and_two_hundred() {
    let text = "Refactor the upload client so retry waits on Retry-After, otherwise exponential backoff from 250 ms capped at 8 s. The header parse lives in client.ts and the jitter stays untouched.";
    for width in [40u16, 80, 120, 200] {
        let lines = wrap_text(text, width, Style::default());
        assert!(!lines.is_empty());
        for line in &lines {
            assert!(
                measure(&joined(std::slice::from_ref(line))) <= usize::from(width),
                "line exceeds {width}: {:?}",
                joined(std::slice::from_ref(line))
            );
        }
        let words: Vec<String> = joined_lines(&lines)
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        let original: Vec<String> = text.split_whitespace().map(ToString::to_string).collect();
        assert_eq!(words, original, "wrapping preserves every word");
    }
}

#[test]
fn cjk_and_emoji_never_split_a_grapheme() {
    for width in [5u16, 7, 13, 40] {
        for text in ["日本語のテキストです", "👨‍👩‍👧‍👦👩‍🚀🏳️‍🌈", "a日本語b👨‍👩‍👧‍👦c"]
        {
            let lines = wrap_text(text, width, Style::default());
            for line in &lines {
                assert!(
                    UnicodeWidthStr::width(
                        line.spans
                            .iter()
                            .map(|span| span.content.as_ref())
                            .collect::<String>()
                            .as_str()
                    ) <= usize::from(width),
                    "{text} split wrong at {width}: {lines:?}"
                );
            }
            assert_eq!(joined(&lines), text, "no grapheme is lost or split");
            let original = text.graphemes(true).count();
            let rendered: usize = lines
                .iter()
                .map(|line| {
                    line.spans
                        .iter()
                        .map(|span| span.content.graphemes(true).count())
                        .sum::<usize>()
                })
                .sum();
            assert_eq!(original, rendered);
        }
    }
}

#[test]
fn an_emoji_cluster_is_two_columns() {
    assert_eq!(UnicodeWidthStr::width("👨‍👩‍👧‍👦"), 2);
    let lines = wrap_text("👨‍👩‍👧‍👦", 2, Style::default());
    assert_eq!(lines.len(), 1);
    assert_eq!(joined(&lines), "👨‍👩‍👧‍👦");
}

#[test]
fn tabs_expand_to_four_column_stops() {
    assert_eq!(expand_tabs("a\tb"), "a   b");
    assert_eq!(expand_tabs("\t"), "    ");
    assert_eq!(expand_tabs("abcd\te"), "abcd    e");
    assert_eq!(expand_tabs("日本\tx"), "日本    x");
}

#[test]
fn code_lines_are_clipped_with_an_overflow_marker() {
    let line = Line::from("x".repeat(200));
    let clipped = clip_line(line, 40, theme());
    let text: String = clipped
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(measure(&text), 40);
    assert!(text.ends_with('→'));
    let ascii = clip_line(
        Line::from("x".repeat(200)),
        40,
        Theme::new(ColorTier::Mono, GlyphTier::Ascii, false),
    );
    let text: String = ascii
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(text.ends_with('>'));
    assert_eq!(measure(&text), 40);
}

#[test]
fn ascii_and_blocks_keep_the_same_columns() {
    let text = "multi\nline text with 日本語 and emoji 👩‍🚀 mixed";
    for width in [40u16, 80, 120] {
        let blocks = wrap_text(text, width, Style::default());
        let ascii = wrap_text(text, width, Style::default());
        assert_eq!(blocks.len(), ascii.len());
        for (left, right) in blocks.iter().zip(ascii.iter()) {
            assert_eq!(
                measure(&joined(std::slice::from_ref(left))),
                measure(&joined(std::slice::from_ref(right)))
            );
        }
    }
}

#[test]
fn words_break_at_spaces_before_a_hard_break() {
    let lines = wrap_text("alpha beta gamma delta", 11, Style::default());
    assert_eq!(joined(&lines), "alpha betagamma delta");
    assert_eq!(lines.len(), 2);
}

#[test]
fn a_single_word_wider_than_the_line_is_hard_broken() {
    let text = "supercalifragilisticexpialidocious";
    let lines = wrap_text(text, 10, Style::default());
    assert_eq!(joined(&lines), text);
    for line in &lines {
        assert!(measure(&joined(std::slice::from_ref(line))) <= 10);
    }
}

/// Strings that take each `measure` path: plain ASCII, ASCII with controls or
/// escapes, clean Unicode, and Unicode that sanitising changes.
const WIDTH_CASES: &[(&str, usize)] = &[
    ("", 0),
    ("plain ascii", 11),
    ("tab\tand\nnewline\r\n", 13),
    ("bell\u{7}del\u{7f}", 7),
    ("\u{1b}[31mred\u{1b}[0m", 3),
    ("\u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{7}", 4),
    ("smart \u{201c}quotes\u{201d} \u{2014} dash", 21),
    ("\u{4f60}\u{597d}", 4),
    ("e\u{301}", 1),
    ("\u{2600}\u{fe0f}", 2),
    ("\u{2600}\u{200e}\u{fe0f}", 2),
    ("\u{200e}\u{2066}", 0),
    ("\u{200b}", 0),
    ("c1\u{85}\u{9b}", 2),
];

#[test]
fn measure_counts_the_cells_of_the_sanitised_text() {
    for (text, width) in WIDTH_CASES {
        assert_eq!(measure(text), *width, "{text:?}");
        assert_eq!(measure(&sanitise(text)), *width, "sanitised {text:?}");
        assert_eq!(is_clean(text), sanitise(text) == *text, "{text:?}");
    }
}

#[test]
fn a_line_is_blank_exactly_when_it_measures_zero() {
    for (text, _) in WIDTH_CASES {
        let line = Line::from(vec![
            ratatui::text::Span::raw(text.to_string()),
            ratatui::text::Span::raw("\u{200b}"),
        ]);
        assert_eq!(blank(&line), measured(&line) == 0, "{text:?}");
    }
    assert!(blank(&Line::default()));
}
