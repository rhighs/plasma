//! Colour tiers, glyph tiers, the emoji inventory and the measured marks.

use plasma_tui::layout::measure;
use plasma_tui::theme::{ColorTier, GlyphTier, Mark, Role, TextRole, Theme, nearest_256};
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
    assert_eq!(
        truecolor.fg(TextRole::Running),
        Some(Color::Rgb(0xe9, 0xa1, 0x3b))
    );
    assert!(matches!(
        ansi256.fg(TextRole::Running),
        Some(Color::Indexed(_))
    ));
    assert_eq!(ansi16.fg(TextRole::Running), Some(Color::Yellow));
    assert_eq!(ansi16.fg(TextRole::DiffAdded), Some(Color::Green));
    assert_eq!(ansi16.fg(TextRole::Selected), Some(Color::LightBlue));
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
            theme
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
        assert_eq!(theme.phase_style(2).fg, None);
    }
    let color = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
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
fn both_glyph_tiers_keep_marks_at_two_cells() {
    let theme = detect(&[("COLORTERM", "truecolor")]);
    for (role, text) in [
        (Role::Planner, "🧭"),
        (Role::Explore, "🔎"),
        (Role::Build, "🛠\u{fe0f}"),
        (Role::Review, "🔍"),
        (Role::Verify, "🧪"),
        (Role::Run, "⚙\u{fe0f}"),
    ] {
        assert_eq!(theme.mark(role), Mark { text, cells: 2 });
        assert_eq!(measure(&theme.mark(role).padded()), 2);
    }
    assert_eq!(Role::from_agent("explore"), Role::Explore);
    assert_eq!(Role::from_agent("something-new"), Role::Run);
    let (filled, track) = theme.hbar(3, 10);
    assert_eq!((measure(&filled), measure(&track)), (3, 7));
    assert_eq!(theme.hbar(20, 10).1, "");

    let ascii = detect(&[("PLASMA_GLYPHS", "ascii")]);
    assert_eq!(ascii.glyph_tier(), GlyphTier::Ascii);
    assert!(!ascii.emoji_enabled());
    for role in [Role::Planner, Role::Build, Role::Run] {
        let mark = ascii.mark(role);
        assert!(mark.text.is_ascii());
        assert_eq!(measure(&mark.padded()), 2);
    }
    assert_eq!((ascii.check(), ascii.cross()), ("+", "x"));
    assert_eq!(ascii.hbar(2, 5), ("==".to_string(), "---".to_string()));

    let emoji_off = detect(&[("PLASMA_EMOJI", "off")]);
    assert_eq!(emoji_off.glyph_tier(), GlyphTier::Blocks);
    assert!(emoji_off.mark(Role::Explore).text.is_ascii());
}

#[test]
fn the_phase_ramp_never_borrows_a_state_hue() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    for index in 0..6 {
        assert!(theme.fg(TextRole::Phase(index)).is_some());
        for state in [
            TextRole::Running,
            TextRole::Waiting,
            TextRole::Done,
            TextRole::Failed,
            TextRole::Queued,
        ] {
            assert_ne!(TextRole::Phase(index).rgb(), state.rgb(), "{state:?}");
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
    for role in ROLES
        .into_iter()
        .chain([TextRole::DiagramLine, TextRole::DiagramEdge])
    {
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
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true),
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true).with_light_background(true),
        Theme::new(ColorTier::Ansi256, GlyphTier::Blocks, true),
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
