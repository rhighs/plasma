//! Colour tiers, glyph tiers and the measured bars.

use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme, nearest_256};
use ratatui::style::{Color, Modifier};
use std::collections::BTreeMap;

fn detect(pairs: &[(&str, &str)]) -> Theme {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    Theme::detect(move |name| map.get(name).cloned())
}

const ROLES: [TextRole; 20] = [
    TextRole::Dim,
    TextRole::Faint,
    TextRole::Running,
    TextRole::Waiting,
    TextRole::Done,
    TextRole::Failed,
    TextRole::Queued,
    TextRole::Blocked,
    TextRole::FeedbackWarning,
    TextRole::FeedbackError,
    TextRole::DiffAdded,
    TextRole::DiffRemoved,
    TextRole::DiffHunk,
    TextRole::Thinking,
    TextRole::FormSelected,
    TextRole::FormOrdinal,
    TextRole::Prompt,
    TextRole::ModeOn,
    TextRole::Selected,
    TextRole::Title,
];

#[test]
fn every_colour_tier_resolves_the_roles() {
    let truecolor = detect(&[("COLORTERM", "truecolor")]);
    let ansi256 = detect(&[("TERM", "xterm-256color")]);
    let ansi16 = detect(&[("PLASMA_COLOR", "16")]);
    assert_eq!(truecolor.color_tier(), ColorTier::TrueColor);
    assert_eq!(ansi256.color_tier(), ColorTier::Ansi256);
    assert_eq!(ansi16.color_tier(), ColorTier::Ansi16);
    assert!(matches!(
        truecolor.fg(TextRole::Running),
        Some(Color::Rgb(..))
    ));
    assert!(matches!(
        ansi256.fg(TextRole::Running),
        Some(Color::Indexed(_))
    ));
    assert_ne!(
        ansi256.fg(TextRole::DiffAdded),
        ansi256.fg(TextRole::DiffRemoved)
    );
    for theme in [truecolor, ansi256, ansi16] {
        for role in ROLES {
            assert!(
                theme.fg(role).is_some_and(|fg| fg != Color::Reset),
                "{role:?} in {:?}",
                theme.color_tier()
            );
        }
        for role in [
            TextRole::Primary,
            TextRole::User,
            TextRole::FormText,
            TextRole::FormOption,
        ] {
            assert_eq!(theme.fg(role), Some(Color::Reset), "{role:?}");
        }
    }
}

#[test]
fn mono_and_no_color_emit_no_colour_and_keep_emphasis() {
    let no_color = detect(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]);
    assert_eq!(no_color.color_tier(), ColorTier::Mono);
    let mono = detect(&[("PLASMA_COLOR", "mono")]);
    assert_eq!(mono.color_tier(), ColorTier::Mono);
    for theme in [mono, no_color] {
        for role in ROLES.into_iter().chain([TextRole::Primary, TextRole::Code]) {
            assert_eq!(theme.fg(role), None, "{role:?}");
        }
        let has =
            |role: TextRole, modifier: Modifier| theme.style(role).add_modifier.contains(modifier);
        assert!(theme.user_style().add_modifier.contains(Modifier::BOLD));
        assert!(
            !theme
                .reasoning_style()
                .add_modifier
                .contains(Modifier::ITALIC)
        );
        assert!(has(TextRole::ModeOn, Modifier::BOLD));
        assert!(has(TextRole::Selected, Modifier::BOLD));
        for role in [TextRole::Faint, TextRole::Queued, TextRole::OverlayBorder] {
            assert!(has(role, Modifier::DIM), "{role:?}");
        }
        assert!(!has(TextRole::Primary, Modifier::DIM));
        assert_eq!(theme.style(TextRole::ContextPartition(2)).fg, None);
    }
    let color = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    assert!(
        !color
            .style(TextRole::Faint)
            .add_modifier
            .contains(Modifier::DIM)
    );
}

#[test]
fn a_changed_diff_span_reads_reversed_in_every_tier() {
    for tier in ["truecolor", "16", "mono"] {
        let theme = detect(&[("PLASMA_COLOR", tier)]);
        for role in [TextRole::DiffAddedEmphasis, TextRole::DiffRemovedEmphasis] {
            assert!(
                theme.style(role).add_modifier.contains(Modifier::REVERSED),
                "{role:?} in {tier}"
            );
        }
        assert!(
            !theme
                .style(TextRole::DiffAdded)
                .add_modifier
                .contains(Modifier::REVERSED)
        );
    }
}

#[test]
fn the_background_polarity_is_detected_and_overridable() {
    for pairs in [
        &[("COLORFGBG", "0;15")][..],
        &[("COLORFGBG", "0;default;7")][..],
        &[("PLASMA_BACKGROUND", "light")][..],
    ] {
        assert!(detect(pairs).light(), "{pairs:?}");
    }
    assert!(!detect(&[("COLORFGBG", "15;0")]).light());
    assert!(!detect(&[("COLORFGBG", "0;15"), ("PLASMA_BACKGROUND", "dark")]).light());
}

#[test]
fn both_glyph_tiers_provide_chevrons() {
    let theme = detect(&[("COLORTERM", "truecolor")]);
    assert_eq!((theme.chevron(false), theme.chevron(true)), ("▸", "▾"));

    let ascii = detect(&[("PLASMA_GLYPHS", "ascii")]);
    assert_eq!(ascii.glyph_tier(), GlyphTier::Ascii);
    assert_eq!((ascii.chevron(false), ascii.chevron(true)), (">", "v"));
}

#[test]
fn the_context_partition_ramp_never_borrows_a_state_hue() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    for index in 0..6 {
        assert!(theme.fg(TextRole::ContextPartition(index)).is_some());
        for state in [
            TextRole::Running,
            TextRole::Waiting,
            TextRole::Done,
            TextRole::Failed,
            TextRole::Queued,
        ] {
            assert_ne!(
                TextRole::ContextPartition(index).rgb(),
                state.rgb(),
                "{state:?}"
            );
        }
    }
}

fn contrast(left: (u8, u8, u8), right: (u8, u8, u8)) -> f64 {
    let luminance = |(red, green, blue): (u8, u8, u8)| {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue)
    };
    let (a, b) = (luminance(left), luminance(right));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

const WHITE: (u8, u8, u8) = (0xff, 0xff, 0xff);

#[test]
fn roles_keep_contrast_on_dark_and_light_backgrounds() -> Result<(), String> {
    let faint = TextRole::Faint.rgb();
    assert!(contrast(faint, (0x1e, 0x1e, 0x1e)) >= 3.0);
    assert!(contrast(faint, WHITE) >= 3.0);
    assert_eq!(TextRole::Faint.ansi16(), Color::Gray);
    let light = detect(&[("PLASMA_BACKGROUND", "light"), ("COLORTERM", "truecolor")]);
    for role in ROLES {
        let Some(Color::Rgb(red, green, blue)) = light.fg(role) else {
            return Err(format!("{role:?} has no truecolor value"));
        };
        let ratio = contrast((red, green, blue), WHITE);
        assert!(ratio >= 4.5, "{role:?} is {ratio:.2}:1 on white");
    }
    let ansi = detect(&[("PLASMA_BACKGROUND", "light"), ("PLASMA_COLOR", "16")]);
    assert_eq!(ansi.fg(TextRole::Faint), Some(Color::DarkGray));
    assert_eq!(ansi.fg(TextRole::Primary), Some(Color::Reset));
    Ok(())
}

#[test]
fn plain_code_identifiers_use_the_terminal_foreground() -> Result<(), String> {
    use plasma_tui::highlight::{Code, Highlighter};
    let block = plasma_tui_core::BlockId::new("msg_1", 0);
    for theme in [
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks),
        detect(&[("COLORTERM", "truecolor"), ("PLASMA_BACKGROUND", "light")]),
        Theme::new(ColorTier::Ansi256, GlyphTier::Blocks),
    ] {
        let lines = Highlighter::new().highlight(
            Code {
                block: &block,
                fence: 0,
                language: Some("rust"),
                text: "let total = count + 1;",
            },
            80,
            theme,
            true,
        );
        let spans = &lines.first().ok_or("one highlighted line")?.spans;
        let identifier = spans
            .iter()
            .find(|span| span.content.contains("total"))
            .ok_or_else(|| format!("no identifier span in {spans:?}"))?;
        assert_eq!(identifier.style.fg, Some(Color::Reset), "{theme:?}");
        assert!(
            spans
                .iter()
                .any(|span| span.content.contains("let") && span.style.fg != Some(Color::Reset))
        );
    }
    Ok(())
}

#[test]
fn opaque_background_respects_tiers_and_polarity() {
    for (tier, dark, light) in [
        (
            "truecolor",
            Color::Rgb(30, 30, 30),
            Color::Rgb(255, 255, 255),
        ),
        (
            "256",
            Color::Indexed(nearest_256(30, 30, 30)),
            Color::Indexed(nearest_256(255, 255, 255)),
        ),
        ("16", Color::Black, Color::White),
    ] {
        for (polarity, expected, foreground) in
            [("dark", dark, Color::White), ("light", light, Color::Black)]
        {
            let theme = detect(&[
                ("PLASMA_COLOR", tier),
                ("PLASMA_THEME_BACKGROUND", "opaque"),
                ("PLASMA_BACKGROUND", polarity),
            ]);
            assert_eq!(theme.background(), Some(expected));
            assert_eq!(theme.fg(TextRole::Primary), Some(foreground));
            assert_eq!(theme.with_color_tier(ColorTier::Mono).background(), None);
        }
    }
    assert_eq!(detect(&[]).background(), None);
    assert_eq!(
        detect(&[("NO_COLOR", "1"), ("PLASMA_THEME_BACKGROUND", "opaque")]).background(),
        None
    );
}

#[test]
fn plasma_emission_roles_and_gradient_respect_all_tiers_and_contrast() -> Result<(), String> {
    let roles = [
        TextRole::PlasmaPurple,
        TextRole::PlasmaGreen,
        TextRole::PlasmaOrange,
        TextRole::PlasmaCore,
    ];
    let light = detect(&[("PLASMA_BACKGROUND", "light"), ("COLORTERM", "truecolor")]);
    for role in roles {
        let Some(Color::Rgb(r, g, b)) = light.fg(role) else {
            return Err(format!("{role:?} has no light truecolor value"));
        };
        let ratio = contrast((r, g, b), WHITE);
        assert!(ratio >= 4.5, "{role:?} light contrast is {ratio:.2}:1");
    }
    for (tier, check) in [
        ("truecolor", true),
        ("256", true),
        ("16", true),
        ("mono", false),
    ] {
        let theme = detect(&[("PLASMA_COLOR", tier)]);
        for phase in [0.0f32, 0.33, 0.66, 0.95] {
            let color = theme.plasma_color(phase, 0.7);
            assert_eq!(color.is_some(), check, "{tier} at {phase}");
        }
    }
    let no_color = detect(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]);
    assert_eq!(no_color.plasma_color(0.25, 0.8), None);
    Ok(())
}

#[test]
fn force_color_output_controls_crossterm_sgr_emission() {
    use ratatui::crossterm::style::{Color as CtColor, SetForegroundColor, force_color_output};

    let prev = !std::env::var("NO_COLOR").is_ok_and(|v| !v.is_empty());
    force_color_output(true);
    let colored = format!("{}", SetForegroundColor(CtColor::AnsiValue(42)));
    assert_eq!(colored, "\x1b[38;5;42m");

    force_color_output(false);
    let suppressed = format!("{}", SetForegroundColor(CtColor::AnsiValue(42)));
    assert_eq!(suppressed, "\x1b[m");

    force_color_output(prev);
}

#[test]
fn transcript_dot_icons_pulse_and_stay_distinct_in_mono_and_ascii() {
    for tier in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        let blocks = Theme::new(tier, GlyphTier::Blocks);
        assert_eq!(blocks.check(), "●");
        assert_eq!(blocks.user_mark(), "❯");
        assert_eq!(
            blocks.cross(),
            if tier == ColorTier::Mono { "×" } else { "●" }
        );
        let frames: Vec<_> = (0..6)
            .map(|i| blocks.spinner(f64::from(i) * 160.0))
            .collect();
        assert_eq!(frames, ["●", "◉", "◎", "○", "◎", "◉"]);

        let ascii = Theme::new(tier, GlyphTier::Ascii);
        assert_eq!(ascii.check(), "*");
        assert_eq!(ascii.cross(), "x");
        assert_eq!(ascii.user_mark(), ">");
        let a_frames: Vec<_> = (0..6)
            .map(|i| ascii.spinner(f64::from(i) * 160.0))
            .collect();
        assert_eq!(a_frames, ["*", "O", "o", ".", "o", "O"]);
        assert!(a_frames.iter().all(|s| s.is_ascii()));
    }
}

#[test]
fn ssh_modern_and_direct_terms_detect_truecolor_without_colorterm() {
    for term in [
        "xterm-ghostty",
        "xterm-kitty",
        "alacritty",
        "foot",
        "foot-extra",
        "wezterm",
        "rio",
        "contour",
        "mintty",
        "tmux-direct",
        "xterm-direct",
    ] {
        let theme = detect(&[("TERM", term), ("SSH_CONNECTION", "1.2.3.4 22 5.6.7.8 22")]);
        assert_eq!(
            theme.color_tier(),
            ColorTier::TrueColor,
            "TERM={term} over SSH without COLORTERM should detect TrueColor"
        );
    }
    assert_eq!(detect(&[("TERM", "xterm")]).color_tier(), ColorTier::Ansi16);
    assert_eq!(
        detect(&[("TERM", "xterm-ghostty"), ("NO_COLOR", "1")]).color_tier(),
        ColorTier::Mono
    );
}

#[test]
fn inline_code_omits_background_when_non_opaque_and_reads_cleanly_in_all_tiers() {
    for (tier_str, tier) in [
        ("truecolor", ColorTier::TrueColor),
        ("256", ColorTier::Ansi256),
        ("16", ColorTier::Ansi16),
        ("mono", ColorTier::Mono),
    ] {
        for polarity in ["dark", "light"] {
            // Transparent/SSH terminals (!opaque) must never paint a dark background box
            // behind InlineCode or pair Color::Reset fg with a forced bg.
            let transparent =
                detect(&[("PLASMA_COLOR", tier_str), ("PLASMA_BACKGROUND", polarity)]);
            let style = transparent.style(TextRole::InlineCode);
            assert_eq!(
                style.bg, None,
                "{tier:?} {polarity} non-opaque must omit InlineCode bg"
            );
            if tier == ColorTier::Mono {
                assert_eq!(style.fg, None);
            } else {
                assert!(
                    style.fg.is_some() && style.fg != Some(Color::Reset),
                    "{tier:?} {polarity} should have explicit contrasting fg, got {:?}",
                    style.fg
                );
            }

            // Opaque mode explicitly owns the terminal background, so code_background applies.
            let opaque = detect(&[
                ("PLASMA_COLOR", tier_str),
                ("PLASMA_BACKGROUND", polarity),
                ("PLASMA_THEME_BACKGROUND", "opaque"),
            ]);
            let opaque_style = opaque.style(TextRole::InlineCode);
            if tier == ColorTier::Mono {
                assert_eq!(opaque_style.bg, None);
                assert_eq!(opaque_style.fg, None);
            } else {
                assert!(
                    opaque_style.bg.is_some(),
                    "{tier:?} {polarity} opaque should apply code_background"
                );
                assert!(
                    opaque_style.fg.is_some() && opaque_style.fg != Some(Color::Reset),
                    "{tier:?} {polarity} opaque fg must not be Color::Reset: {:?}",
                    opaque_style.fg
                );
            }
        }
    }
}
