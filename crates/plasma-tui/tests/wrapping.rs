use plasma_tui::layout::{
    blank, clip_line, expand_tabs, measure, measured, shorten_with, wrap_text,
};
use plasma_tui::sanitise::{is_clean, sanitise};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use ratatui::style::Style;
use ratatui::text::Line;

fn text(line: &Line<'static>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn joined(lines: &[Line<'static>], sep: &str) -> String {
    lines.iter().map(text).collect::<Vec<_>>().join(sep)
}

#[test]
fn every_line_fits_and_keeps_every_word() {
    let src = "Refactor the upload client so retry waits on Retry-After, otherwise exponential backoff from 250 ms capped at 8 s. The header parse lives in client.ts and the jitter stays untouched.";
    for width in [40u16, 80, 200] {
        let lines = wrap_text(src, width, Style::default());
        assert!(
            lines
                .iter()
                .all(|line| measure(&text(line)) <= usize::from(width))
        );
        let words: Vec<&str> = src.split_whitespace().collect();
        assert_eq!(
            joined(&lines, "\n").split_whitespace().collect::<Vec<_>>(),
            words
        );
    }
    let lines = wrap_text("alpha beta gamma delta", 11, Style::default());
    assert_eq!(joined(&lines, ""), "alpha betagamma delta");
    let word = "supercalifragilisticexpialidocious";
    let lines = wrap_text(word, 10, Style::default());
    assert_eq!(joined(&lines, ""), word);
    assert!(lines.iter().all(|line| measure(&text(line)) <= 10));
}

#[test]
fn cjk_and_emoji_never_split_a_grapheme() {
    for width in [2u16, 5, 7, 13] {
        for src in ["日本語のテキストです", "👨‍👩‍👧‍👦👩‍🚀🏳️‍🌈", "a日本語b👨‍👩‍👧‍👦c"]
        {
            let lines = wrap_text(src, width, Style::default());
            assert!(
                lines
                    .iter()
                    .all(|line| measure(&text(line)) <= usize::from(width)),
                "{src} at {width}: {lines:?}"
            );
            assert_eq!(joined(&lines, ""), src);
        }
    }
}

#[test]
fn tabs_expand_to_four_column_stops() {
    assert_eq!(expand_tabs("a\tb"), "a   b");
    assert_eq!(expand_tabs("日本\tx"), "日本    x");
}

#[test]
fn code_lines_are_clipped_with_an_overflow_marker() {
    for (theme, marker) in [
        (Theme::new(ColorTier::TrueColor, GlyphTier::Blocks), '→'),
        (Theme::new(ColorTier::Mono, GlyphTier::Ascii), '>'),
    ] {
        let clipped = text(&clip_line(Line::from("x".repeat(200)), 40, theme));
        assert_eq!(measure(&clipped), 40);
        assert!(clipped.ends_with(marker));
    }
}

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
    for (src, width) in WIDTH_CASES {
        assert_eq!(measure(src), *width, "{src:?}");
        assert_eq!(measure(&sanitise(src)), *width, "sanitised {src:?}");
        assert_eq!(is_clean(src), sanitise(src) == *src, "{src:?}");
        let line = Line::from(vec![
            ratatui::text::Span::raw(src.to_string()),
            ratatui::text::Span::raw("\u{200b}"),
        ]);
        assert_eq!(blank(&line), measured(&line) == 0, "{src:?}");
    }
}

#[test]
fn shorten_bounds_single_long_component_and_zero_room() {
    let cases = [
        "/",
        "/日本語ディレクトリ名テストテストテストテストテスト",
        "/a_very_long_directory_component_exceeding_32_columns",
        "/tmp/\x1b[31mred\x1b[0m/dir\tname\nline",
    ];
    for dir in cases {
        for room in [0usize, 1, 2, 3, 5, 20, 32, 40] {
            let out = shorten_with(dir, room, "…");
            assert!(
                measure(&out) <= room,
                "dir={dir:?} room={room} out={out:?} width={}",
                measure(&out)
            );
            assert!(is_clean(&out), "dir={dir:?} room={room} out={out:?}");
            assert!(!out.contains('\n'), "dir={dir:?} room={room} out={out:?}");
            assert!(!out.contains('\t'), "dir={dir:?} room={room} out={out:?}");
        }
    }
    assert_eq!(shorten_with("/tmp/abc", 0, "…"), "");
    assert_eq!(
        shorten_with(
            "/日本語ディレクトリ名テストテストテストテストテスト",
            20,
            "…"
        ),
        "日本語ディレクトリ…"
    );
}
