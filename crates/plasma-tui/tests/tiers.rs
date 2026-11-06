//! Colour and glyph tiers, the fixed emoji inventory, and the width rules the
//! TypeScript `string-width` helper applied by hand.

use plasma_tui::layout::{grapheme_width, measure, wrap_text};
use plasma_tui::terminal;
use plasma_tui::theme::{ColorTier, GlyphTier, Role, THEME_NAME, TextRole, Theme};
use ratatui::style::{Color, Modifier};
use std::collections::BTreeMap;

fn detect(pairs: &[(&str, &str)]) -> Theme {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    Theme::detect(move |name| map.get(name).cloned())
}

fn named(name: &str, pairs: &[(&str, &str)]) -> Theme {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    Theme::from_config(Some(name), None, move |key| map.get(key).cloned())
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
fn mono_emits_no_foreground_or_background_and_keeps_attributes() {
    let mono = detect(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]);
    for role in [
        TextRole::Primary,
        TextRole::Dim,
        TextRole::Faint,
        TextRole::User,
        TextRole::Running,
        TextRole::Waiting,
        TextRole::Done,
        TextRole::Failed,
        TextRole::Queued,
        TextRole::Blocked,
        TextRole::FeedbackWarning,
        TextRole::FeedbackError,
        TextRole::BarFill,
        TextRole::BarTrack,
        TextRole::Code,
        TextRole::Info,
        TextRole::Attention,
        TextRole::OverlayBorder,
    ] {
        let style = mono.style(role);
        assert_eq!(style.fg, None, "{role:?} must not emit a foreground");
        assert_eq!(style.bg, None, "{role:?} must not emit a background");
    }
    assert!(mono.user_style().add_modifier.contains(Modifier::BOLD));
    assert!(
        mono.reasoning_style()
            .add_modifier
            .contains(Modifier::ITALIC)
    );
    assert!(!mono.user_style().sub_modifier.contains(Modifier::BOLD));
}

#[test]
fn a_theme_name_maps_to_console() {
    assert_eq!(THEME_NAME, "console");
    let console = named(THEME_NAME, &[("COLORTERM", "truecolor")]);
    let brightened = named("brightened", &[("COLORTERM", "truecolor")]);
    assert_eq!(console.color_tier(), brightened.color_tier());
    assert_eq!(
        brightened.fg(TextRole::Done),
        Some(Color::Rgb(0x6f, 0xd3, 0x9a)),
        "an unknown name still resolves the Console palette"
    );
    let mono = named("tokyonight", &[("NO_COLOR", "1")]);
    assert_eq!(mono.color_tier(), ColorTier::Mono);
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
fn glyph_tiers_and_the_ascii_fallback_keep_columns() {
    assert_eq!(
        detect(&[("TERM", "xterm-256color")]).glyph_tier(),
        GlyphTier::Blocks
    );
    assert_eq!(
        detect(&[("PLASMA_GLYPHS", "ascii")]).glyph_tier(),
        GlyphTier::Ascii
    );
    assert_eq!(
        detect(&[("PLASMA_GLYPHS", "blocks"), ("LC_ALL", "C")]).glyph_tier(),
        GlyphTier::Blocks,
        "an explicit tier wins over a C locale"
    );
    assert_eq!(detect(&[("LC_ALL", "C")]).glyph_tier(), GlyphTier::Ascii);

    let ascii = detect(&[("PLASMA_GLYPHS", "ascii")]);
    assert!(!ascii.emoji_enabled());
    for role in [
        Role::Planner,
        Role::Explore,
        Role::Build,
        Role::Review,
        Role::Verify,
        Role::Run,
    ] {
        let mark = ascii.mark(role);
        assert!(mark.text.is_ascii());
        assert_eq!(mark.cells, 2);
        assert_eq!(measure(&mark.padded()), 2);
    }
    assert_eq!(ascii.rule(6), "------");
    assert_eq!(ascii.hbar(2, 5), ("==".to_string(), "---".to_string()));
}

#[test]
fn untrusted_terminals_and_non_utf8_locales_fall_back_to_ascii_without_emoji() {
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
        assert!(!theme.emoji_enabled(), "{pairs:?}");
    }
    for pairs in [
        &[("TERM", "xterm-256color"), ("LANG", "en_US.UTF-8")][..],
        &[("TERM", "xterm-256color"), ("LC_ALL", "C.utf8")],
        &[("TERM", "vte-256color")],
        &[("TERM", "xterm-256color")],
    ] {
        let theme = detect(pairs);
        assert_eq!(theme.glyph_tier(), GlyphTier::Blocks, "{pairs:?}");
        assert!(theme.emoji_enabled(), "{pairs:?}");
    }
}

#[test]
fn terminal_emoji_in_cli_json_turns_emoji_off_and_the_env_wins() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |key: &str| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
        }
    };
    let config = plasma_tui_core::CliConfig::parse(r#"{ "terminal": { "emoji": false } }"#)
        .unwrap_or_default();
    assert_eq!(config.terminal.emoji, Some(false));
    let off = Theme::from_config(None, config.terminal.emoji, env(&[("TERM", "xterm")]));
    assert!(!off.emoji_enabled());
    assert_eq!(off.glyph_tier(), GlyphTier::Blocks, "only emoji change");
    let forced = Theme::from_config(
        None,
        config.terminal.emoji,
        env(&[("TERM", "xterm"), ("PLASMA_EMOJI", "on")]),
    );
    assert!(forced.emoji_enabled());
}

#[test]
fn the_emoji_inventory_is_fixed_and_reserves_two_cells() {
    let theme = detect(&[("COLORTERM", "truecolor")]);
    let inventory = [
        (Role::Planner, "🧭"),
        (Role::Explore, "🔎"),
        (Role::Build, "🛠\u{fe0f}"),
        (Role::Review, "🔍"),
        (Role::Verify, "🧪"),
        (Role::Run, "⚙\u{fe0f}"),
    ];
    for (role, text) in inventory {
        let mark = theme.mark(role);
        assert_eq!(mark.text, text);
        assert_eq!(mark.cells, 2);
        assert_eq!(measure(&mark.padded()), 2);
    }
    assert_eq!(Role::from_agent("plan"), Role::Planner);
    assert_eq!(Role::from_agent("code"), Role::Build);
    assert_eq!(Role::from_agent("unknown-role"), Role::Run);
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

#[test]
fn wrapping_never_splits_a_cluster_and_keeps_columns() {
    let ascii = detect(&[("PLASMA_GLYPHS", "ascii")]);
    for width in [8u16, 12, 20, 40] {
        let lines = wrap_text(
            "a 中文 mixed ☀️ emoji 👨‍👩‍👧 text",
            width,
            ascii.style(TextRole::Primary),
        );
        for line in &lines {
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(
                measure(&text) <= usize::from(width),
                "{text:?} overflows {width}"
            );
            assert!(!text.contains('\u{200d}') || text.contains("👨"));
        }
        let joined: String = lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect();
        assert!(joined.contains('中'));
        assert!(joined.contains("👨"));
    }
}
