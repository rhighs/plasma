//! Colour tiers, glyph tiers, the emoji inventory and the measured marks.

use plasma_tui::layout::measure;
use plasma_tui::theme::{
    ColorTier, GlyphTier, Mark, Role, TextRole, Theme, nearest_16, nearest_256,
};
use ratatui::style::{Color, Modifier};
use std::collections::BTreeMap;

fn detect(pairs: &[(&str, &str)]) -> Theme {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    Theme::detect(move |name| map.get(name).cloned())
}

#[test]
fn truecolor_resolves_the_console_palette() {
    let theme = detect(&[("COLORTERM", "truecolor")]);
    assert_eq!(theme.color_tier(), ColorTier::TrueColor);
    assert_eq!(theme.fg(TextRole::Dim), Some(Color::Rgb(0x8b, 0x90, 0x9c)));
    assert_eq!(
        theme.fg(TextRole::Running),
        Some(Color::Rgb(0xe9, 0xa1, 0x3b))
    );
    assert_eq!(theme.fg(TextRole::Done), Some(Color::Rgb(0x6f, 0xd3, 0x9a)));
    assert_eq!(
        theme.fg(TextRole::Failed),
        Some(Color::Rgb(0xef, 0x6f, 0x6b))
    );
}

#[test]
fn body_text_uses_the_terminal_foreground_in_every_colour_tier() {
    for pairs in [
        &[("COLORTERM", "truecolor")][..],
        &[("TERM", "xterm-256color")][..],
        &[("PLASMA_COLOR", "16")][..],
    ] {
        let theme = detect(pairs);
        for role in [TextRole::Primary, TextRole::User] {
            assert_eq!(
                theme.fg(role),
                Some(Color::Reset),
                "{role:?} in {:?} must read on a light background",
                theme.color_tier()
            );
        }
    }
    assert_eq!(
        detect(&[("PLASMA_COLOR", "16")]).fg(TextRole::Code),
        Some(Color::Reset)
    );
}

#[test]
fn ansi256_and_ansi16_resolve_the_same_roles() {
    let ansi256 = detect(&[("TERM", "xterm-256color")]);
    assert_eq!(ansi256.color_tier(), ColorTier::Ansi256);
    assert!(matches!(
        ansi256.fg(TextRole::Running),
        Some(Color::Indexed(_))
    ));

    let ansi16 = detect(&[("PLASMA_COLOR", "16")]);
    assert_eq!(ansi16.color_tier(), ColorTier::Ansi16);
    assert!(matches!(
        ansi16.fg(TextRole::Done),
        Some(Color::Green | Color::LightGreen)
    ));
    assert!(matches!(
        ansi16.fg(TextRole::Failed),
        Some(Color::Red | Color::LightRed)
    ));
    assert_eq!(ansi16.fg(TextRole::Running), Some(Color::Yellow));
    assert_eq!(ansi16.fg(TextRole::Waiting), Some(Color::LightBlue));
}

#[test]
fn the_user_prompt_is_warm_in_every_colour_tier() {
    let truecolor = detect(&[("COLORTERM", "truecolor")]);
    assert_eq!(
        truecolor.fg(TextRole::Prompt),
        Some(Color::Rgb(0xff, 0x8f, 0x2e))
    );
    let light = truecolor.with_light_background(true);
    assert_eq!(
        light.fg(TextRole::Prompt),
        Some(Color::Rgb(0xa6, 0x44, 0x00))
    );
    assert!(matches!(
        detect(&[("TERM", "xterm-256color")]).fg(TextRole::Prompt),
        Some(Color::Indexed(_))
    ));
    assert_eq!(
        detect(&[("PLASMA_COLOR", "16")]).fg(TextRole::Prompt),
        Some(Color::LightRed)
    );
    let mono = detect(&[("PLASMA_COLOR", "mono")]);
    assert_eq!(mono.fg(TextRole::Prompt), None);
    assert!(mono.user_style().add_modifier.contains(Modifier::BOLD));
    assert!(truecolor.user_style().add_modifier.contains(Modifier::BOLD));
}

#[test]
fn mono_emits_no_foreground_and_keeps_emphasis() {
    let mono = detect(&[("PLASMA_COLOR", "mono")]);
    assert_eq!(mono.color_tier(), ColorTier::Mono);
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
        assert_eq!(
            mono.fg(role),
            None,
            "mono must not emit a colour for {role:?}"
        );
    }
    assert!(mono.user_style().add_modifier.contains(Modifier::BOLD));
    assert!(
        mono.reasoning_style()
            .add_modifier
            .contains(Modifier::ITALIC)
    );
}

#[test]
fn no_color_disables_colour_but_keeps_bold() {
    let theme = detect(&[("NO_COLOR", "1"), ("COLORTERM", "truecolor")]);
    assert_eq!(theme.color_tier(), ColorTier::Mono);
    assert!(theme.user_style().add_modifier.contains(Modifier::BOLD));
    assert_eq!(theme.user_style().fg, None);
}

#[test]
fn term_dumb_and_explicit_overrides() {
    assert_eq!(detect(&[("TERM", "dumb")]).color_tier(), ColorTier::Mono);
    assert_eq!(detect(&[("TERM", "dumb")]).glyph_tier(), GlyphTier::Ascii);
    assert_eq!(
        detect(&[("TERM", "dumb"), ("PLASMA_COLOR", "256")]).color_tier(),
        ColorTier::Ansi256,
        "an explicit override wins"
    );
    assert_eq!(
        detect(&[("PLASMA_GLYPHS", "ascii")]).glyph_tier(),
        GlyphTier::Ascii
    );
}

#[test]
fn the_emoji_inventory_is_fixed_and_two_cells() {
    let theme = detect(&[("COLORTERM", "truecolor")]);
    let expected = [
        (Role::Planner, "🧭"),
        (Role::Explore, "🔎"),
        (Role::Build, "🛠\u{fe0f}"),
        (Role::Review, "🔍"),
        (Role::Verify, "🧪"),
        (Role::Run, "⚙\u{fe0f}"),
    ];
    for (role, text) in expected {
        let mark = theme.mark(role);
        assert_eq!(mark, Mark { text, cells: 2 });
        assert_eq!(mark.cells, 2);
        assert_eq!(measure(&mark.padded()), 2, "reserved two cells");
    }
    assert_eq!(Role::from_agent("explore"), Role::Explore);
    assert_eq!(Role::from_agent("build"), Role::Build);
    assert_eq!(Role::from_agent("something-new"), Role::Run);
}

#[test]
fn the_ascii_fallback_keeps_two_cells() {
    let theme = detect(&[("PLASMA_GLYPHS", "ascii")]);
    assert!(!theme.emoji_enabled());
    for role in [
        Role::Planner,
        Role::Explore,
        Role::Build,
        Role::Review,
        Role::Verify,
        Role::Run,
    ] {
        let mark = theme.mark(role);
        assert_eq!(mark.cells, 2);
        assert_eq!(measure(&mark.padded()), 2);
        assert!(mark.text.is_ascii());
    }
    assert_eq!(theme.check(), "+");
    assert_eq!(theme.cross(), "x");
    assert_eq!(theme.rule(4), "----");
    assert_eq!(theme.hbar(2, 5), ("==".to_string(), "---".to_string()));
}

#[test]
fn emoji_off_uses_ascii_even_on_the_blocks_tier() {
    let theme = detect(&[("PLASMA_EMOJI", "off")]);
    assert_eq!(theme.glyph_tier(), GlyphTier::Blocks);
    assert!(!theme.emoji_enabled());
    assert!(theme.mark(Role::Explore).text.is_ascii());
}

#[test]
fn bars_measure_one_value() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let (filled, track) = theme.hbar(3, 10);
    assert_eq!(measure(&filled), 3);
    assert_eq!(measure(&track), 7);
    assert_eq!(measure(&theme.rule(20)), 20);
    let (filled, track) = theme.hbar(20, 10);
    assert_eq!(measure(&filled), 10);
    assert_eq!(track, "");
}

#[test]
fn the_phase_ramp_is_structural_and_distinct_from_state_hues() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    for index in 0..6 {
        assert!(theme.fg(TextRole::Phase(index)).is_some());
        assert_ne!(
            TextRole::Phase(index).rgb(),
            TextRole::Running.rgb(),
            "a phase never borrows the running hue"
        );
        assert_ne!(TextRole::Phase(index).rgb(), TextRole::Waiting.rgb());
        assert_ne!(TextRole::Phase(index).rgb(), TextRole::Done.rgb());
        assert_ne!(TextRole::Phase(index).rgb(), TextRole::Failed.rgb());
        assert_ne!(TextRole::Phase(index).rgb(), TextRole::Queued.rgb());
    }
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Blocks, false);
    assert_eq!(mono.phase_style(2).fg, None);
}

#[test]
fn nearest_colour_quantisation_is_stable() {
    assert_eq!(nearest_256(0, 0, 0), 16);
    assert_eq!(nearest_256(255, 255, 255), 231);
    assert_eq!(nearest_16(255, 0, 0), Color::LightRed);
    assert_eq!(nearest_16(0, 128, 0), Color::Green);
    assert_eq!(nearest_16(0, 0, 0), Color::Black);
    assert_eq!(nearest_16(255, 255, 255), Color::White);
}

const DIFF_AND_FORM_ROLES: [TextRole; 10] = [
    TextRole::DiffAdded,
    TextRole::DiffRemoved,
    TextRole::DiffAddedEmphasis,
    TextRole::DiffRemovedEmphasis,
    TextRole::DiffHunk,
    TextRole::Thinking,
    TextRole::FormText,
    TextRole::FormOption,
    TextRole::FormOrdinal,
    TextRole::FormSelected,
];

#[test]
fn diff_form_and_thinking_roles_resolve_in_every_colour_tier() {
    let truecolor = detect(&[("COLORTERM", "truecolor")]);
    let ansi256 = detect(&[("TERM", "xterm-256color")]);
    let ansi16 = detect(&[("TERM", "xterm")]);
    let mono = detect(&[("PLASMA_COLOR", "mono")]);
    assert_eq!(
        truecolor.fg(TextRole::DiffAdded),
        Some(Color::Rgb(0x6f, 0xd3, 0x9a))
    );
    assert_eq!(
        truecolor.fg(TextRole::DiffRemoved),
        Some(Color::Rgb(0xef, 0x6f, 0x6b))
    );
    assert_eq!(ansi16.fg(TextRole::DiffAdded), Some(Color::Green));
    assert_eq!(ansi16.fg(TextRole::DiffRemoved), Some(Color::Red));
    assert_ne!(
        ansi256.fg(TextRole::DiffAdded),
        ansi256.fg(TextRole::DiffRemoved),
        "added and removed stay apart in 256 colours"
    );
    for role in DIFF_AND_FORM_ROLES {
        assert!(
            truecolor.fg(role).is_some(),
            "{role:?} has a truecolor value"
        );
        assert!(
            ansi256.fg(role).is_some(),
            "{role:?} has a 256-colour value"
        );
        assert!(
            ansi16.fg(role).is_some(),
            "{role:?} has a 16-colour fallback"
        );
        assert_eq!(mono.fg(role), None, "mono emits no colour for {role:?}");
    }
}

#[test]
fn a_changed_diff_span_reads_reversed_even_in_mono() {
    for theme in [
        detect(&[("COLORTERM", "truecolor")]),
        detect(&[("TERM", "xterm")]),
        detect(&[("PLASMA_COLOR", "mono")]),
    ] {
        for role in [TextRole::DiffAddedEmphasis, TextRole::DiffRemovedEmphasis] {
            assert!(
                theme.style(role).add_modifier.contains(Modifier::REVERSED),
                "{role:?} in {:?}",
                theme.color_tier()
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
fn form_text_and_options_use_the_terminal_foreground_on_any_background() {
    for theme in [
        detect(&[("COLORTERM", "truecolor")]),
        detect(&[("TERM", "xterm-256color")]),
        detect(&[("TERM", "xterm")]),
    ] {
        assert_eq!(theme.fg(TextRole::FormText), Some(Color::Reset));
        assert_eq!(theme.fg(TextRole::FormOption), Some(Color::Reset));
        assert_ne!(theme.fg(TextRole::FormSelected), Some(Color::Reset));
    }
}

/// WCAG contrast ratio between two RGB triples.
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
    let (high, low) = {
        let (a, b) = (luminance(left), luminance(right));
        if a > b { (a, b) } else { (b, a) }
    };
    (high + 0.05) / (low + 0.05)
}

const DARK: (u8, u8, u8) = (0x1e, 0x1e, 0x1e);
const WHITE: (u8, u8, u8) = (0xff, 0xff, 0xff);

#[test]
fn hint_text_reads_on_dark_and_light_backgrounds() {
    let faint = TextRole::Faint.rgb();
    assert!(contrast(faint, DARK) >= 3.0, "{:.2}", contrast(faint, DARK));
    assert!(contrast(faint, (0, 0, 0)) >= 3.0);
    assert!(contrast(faint, WHITE) >= 3.0);
    // DarkGray is the background of some dark palettes, so hints never use it.
    assert_eq!(TextRole::Faint.ansi16(), Color::Gray);
    let track = TextRole::BarTrack;
    assert!(
        contrast(track.rgb(), DARK) >= 2.0,
        "the empty bar shows on dark"
    );
    assert!(
        contrast(track.light_rgb(), WHITE) < 3.0,
        "and is no heavy bar on white"
    );
    assert!(contrast(track.light_rgb(), WHITE) >= 1.5);
}

#[test]
fn a_light_background_darkens_every_state_and_feedback_role() -> Result<(), String> {
    for pairs in [
        &[("COLORFGBG", "0;15"), ("COLORTERM", "truecolor")][..],
        &[("COLORFGBG", "0;default;7"), ("COLORTERM", "truecolor")][..],
        &[("PLASMA_BACKGROUND", "light"), ("COLORTERM", "truecolor")][..],
    ] {
        assert!(detect(pairs).light(), "{pairs:?}");
    }
    assert!(!detect(&[("COLORFGBG", "15;0")]).light());
    assert!(
        !detect(&[("COLORFGBG", "0;15"), ("PLASMA_BACKGROUND", "dark")]).light(),
        "the explicit override wins"
    );
    let light = detect(&[("PLASMA_BACKGROUND", "light"), ("COLORTERM", "truecolor")]);
    for role in [
        TextRole::Done,
        TextRole::Warning,
        TextRole::Attention,
        TextRole::Running,
        TextRole::Info,
        TextRole::Thinking,
        TextRole::Waiting,
        TextRole::Failed,
        TextRole::FeedbackWarning,
        TextRole::FeedbackError,
        TextRole::Blocked,
        TextRole::Dim,
        TextRole::Faint,
        TextRole::DiffAdded,
        TextRole::DiffRemoved,
        TextRole::DiffHunk,
        TextRole::DiagramLine,
        TextRole::DiagramEdge,
    ] {
        let Some(Color::Rgb(red, green, blue)) = light.fg(role) else {
            return Err(format!("{role:?} has no truecolor value"));
        };
        assert!(
            contrast((red, green, blue), WHITE) >= 4.5,
            "{role:?} is {:.2}:1 on white",
            contrast((red, green, blue), WHITE)
        );
    }
    let ansi = detect(&[("PLASMA_BACKGROUND", "light"), ("PLASMA_COLOR", "16")]);
    assert_eq!(ansi.fg(TextRole::Done), Some(Color::Green));
    assert_eq!(ansi.fg(TextRole::Warning), Some(Color::Yellow));
    assert_eq!(ansi.fg(TextRole::Faint), Some(Color::DarkGray));
    assert_eq!(ansi.fg(TextRole::Primary), Some(Color::Reset));
    Ok(())
}

#[test]
fn mono_keeps_hierarchy_by_dimming_hints_and_frames() {
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Blocks, true);
    for role in [
        TextRole::Faint,
        TextRole::Dim,
        TextRole::Queued,
        TextRole::ComposerBorder,
        TextRole::OverlayBorder,
    ] {
        assert!(
            mono.style(role).add_modifier.contains(Modifier::DIM),
            "{role:?}"
        );
    }
    assert!(
        !mono
            .style(TextRole::Primary)
            .add_modifier
            .contains(Modifier::DIM)
    );
    let color = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    assert!(
        !color
            .style(TextRole::Faint)
            .add_modifier
            .contains(Modifier::DIM)
    );
}

#[test]
fn plain_code_identifiers_use_the_terminal_foreground() -> Result<(), String> {
    use plasma_tui::highlight::{Code, Highlighter};
    let block = plasma_tui_core::BlockId::new("msg_1", 0);
    for theme in [
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true),
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true).with_light_background(true),
        Theme::new(ColorTier::Ansi256, GlyphTier::Blocks, true),
    ] {
        let mut highlighter = Highlighter::new();
        let lines = highlighter.highlight(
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
                .any(|span| span.content.contains("let") && span.style.fg != Some(Color::Reset)),
            "keywords keep their accent: {spans:?}"
        );
    }
    Ok(())
}

#[test]
fn the_mode_roles_resolve_in_every_tier() {
    let truecolor = detect(&[("COLORTERM", "truecolor")]);
    let ansi16 = detect(&[("TERM", "xterm")]);
    let mono = detect(&[("PLASMA_COLOR", "mono")]);
    assert_eq!(
        truecolor.fg(TextRole::ModeOn),
        Some(Color::Rgb(0x6f, 0xd3, 0x9a))
    );
    assert_eq!(ansi16.fg(TextRole::ModeOn), Some(Color::LightGreen));
    assert_eq!(ansi16.fg(TextRole::ModeValue), Some(Color::Gray));
    assert_eq!(mono.fg(TextRole::ModeOn), None);
    assert_eq!(mono.fg(TextRole::ModeValue), None);
    assert!(
        mono.style(TextRole::ModeOn)
            .add_modifier
            .contains(Modifier::BOLD),
        "without colour an enabled mode is bold"
    );
}

#[test]
fn the_workflow_selection_and_title_roles_resolve_in_every_tier() {
    let truecolor = detect(&[("COLORTERM", "truecolor")]);
    let ansi16 = detect(&[("TERM", "xterm")]);
    let mono = detect(&[("PLASMA_COLOR", "mono")]);
    for role in [
        TextRole::Selected,
        TextRole::Title,
        TextRole::ComposerCommand,
    ] {
        assert_eq!(truecolor.fg(role), Some(Color::Rgb(0x7a, 0xa7, 0xff)));
        assert_eq!(ansi16.fg(role), Some(Color::LightBlue));
        assert_eq!(mono.fg(role), None);
    }
    let light =
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true).with_light_background(true);
    assert_eq!(
        light.fg(TextRole::Selected),
        Some(Color::Rgb(0x2f, 0x62, 0xc9))
    );
    assert!(
        mono.style(TextRole::Selected)
            .add_modifier
            .contains(Modifier::BOLD),
        "without colour the selection is bold"
    );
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
