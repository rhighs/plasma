//! Colour and glyph tiers, and the width rules the
//! TypeScript `string-width` helper applied by hand.

use plasma_tui::layout::{grapheme_width, measure};
use plasma_tui::terminal;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use std::collections::BTreeMap;

fn detect(pairs: &[(&str, &str)]) -> Theme {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    Theme::detect(move |name| map.get(name).cloned())
}

#[test]
fn the_four_tiers_resolve_console_in_precedence_order() {
    assert_eq!(
        detect(&[("COLORTERM", "truecolor"), ("TERM", "xterm-256color")]).color_tier(),
        ColorTier::TrueColor
    );
    assert_eq!(
        detect(&[("TERM", "xterm-256color")]).color_tier(),
        ColorTier::Ansi256
    );
    assert_eq!(detect(&[("TERM", "xterm")]).color_tier(), ColorTier::Ansi16);
    assert_eq!(detect(&[]).color_tier(), ColorTier::Ansi16);
    assert_eq!(detect(&[("NO_COLOR", "1")]).color_tier(), ColorTier::Mono);
    assert_eq!(detect(&[("TERM", "dumb")]).color_tier(), ColorTier::Mono);
    assert_eq!(detect(&[("TERM", "dumb")]).glyph_tier(), GlyphTier::Ascii);

    // An explicit override wins over every ambient signal.
    assert_eq!(
        detect(&[
            ("PLASMA_COLOR", "256"),
            ("NO_COLOR", "1"),
            ("COLORTERM", "truecolor")
        ])
        .color_tier(),
        ColorTier::Ansi256
    );
    assert_eq!(
        detect(&[("PLASMA_COLOR", "mono"), ("COLORTERM", "truecolor")]).color_tier(),
        ColorTier::Mono
    );
}

#[test]
fn a_dumb_terminal_is_refused_with_a_plain_message() {
    let get = |name: &str| (name == "TERM").then(|| "dumb".to_string());
    let message = terminal::require_capable(&get).err().unwrap_or_default();
    assert!(message.contains("TERM=dumb"));
    assert!(message.contains("xterm-256color"));
    assert!(
        !message.contains('\u{1b}'),
        "the refusal is plain text: {message:?}"
    );
    assert!(
        terminal::require_capable(&|name: &str| {
            (name == "TERM").then(|| "xterm-256color".to_string())
        })
        .is_ok()
    );
}

#[test]
fn glyph_tiers_follow_the_terminal_and_locale() {
    assert_eq!(
        detect(&[("PLASMA_GLYPHS", "blocks"), ("LC_ALL", "C")]).glyph_tier(),
        GlyphTier::Blocks,
        "an explicit tier wins over a C locale"
    );
    for pairs in [
        &[("TERM", "linux")][..],
        &[("TERM", "vt100")],
        &[("TERM", "vt220")],
        &[("TERM", "xterm-256color"), ("LANG", "en_US.ISO-8859-1")],
        &[("TERM", "xterm-256color"), ("LC_CTYPE", "POSIX")],
        &[
            ("TERM", "xterm-256color"),
            ("LC_ALL", "C"),
            ("LANG", "en_US.UTF-8"),
        ],
    ] {
        let theme = detect(pairs);
        assert_eq!(theme.glyph_tier(), GlyphTier::Ascii, "{pairs:?}");
    }
    for pairs in [
        &[("TERM", "xterm-256color"), ("LANG", "en_US.UTF-8")][..],
        &[("TERM", "xterm-256color"), ("LC_ALL", "C.utf8")],
        &[("TERM", "vte-256color")],
        &[("TERM", "xterm-256color")],
    ] {
        let theme = detect(pairs);
        assert_eq!(theme.glyph_tier(), GlyphTier::Blocks, "{pairs:?}");
    }
}

#[test]
fn the_width_corrections_match_the_ported_rules() {
    // Text presentation is one cell; adding VS16 makes it two.
    assert_eq!(measure("☀"), 1);
    assert_eq!(measure("☀\u{fe0f}"), 2);
    assert_eq!(measure("❤"), 1);
    assert_eq!(measure("❤\u{fe0f}"), 2);
    // ZWJ families and flags are one two-cell cluster each.
    assert_eq!(measure("👨\u{200d}👩\u{200d}👧"), 2);
    assert_eq!(measure("🇯🇵"), 2);
    // Keycaps stay two cells; without VS16 the cluster is text presentation.
    assert_eq!(measure("1\u{fe0f}\u{20e3}"), 2);
    assert_eq!(measure("#\u{20e3}"), 1);
    // East-Asian wide characters keep their two columns.
    assert_eq!(measure("中"), 2);
    assert_eq!(measure("日本語"), 6);
    // Skin-tone modifiers stay inside the cluster.
    assert_eq!(measure("👩🏽"), 2);
    assert_eq!(grapheme_width("a"), 1);
    assert_eq!(measure("\x1b[31mred\x1b[0m"), 3, "escapes never count");
}
