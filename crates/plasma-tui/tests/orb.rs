use plasma_tui::orb::{ORB_HEIGHT, ORB_WIDTH, inline_mark, mini_orb_lines, orb_lines, wordmark};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use std::collections::HashSet;

type FrameSignature = Vec<(String, Option<Color>, Option<Color>)>;

fn frame_signature(lines: &[Line<'_>]) -> FrameSignature {
    lines
        .iter()
        .flat_map(|line| {
            line.spans
                .iter()
                .map(|span| (span.content.to_string(), span.style.fg, span.style.bg))
        })
        .collect()
}

fn wordmark_signature(spans: &[Span<'_>]) -> FrameSignature {
    spans
        .iter()
        .map(|span| (span.content.to_string(), span.style.fg, span.style.bg))
        .collect()
}

fn line_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn wordmark_and_inline_mark_animate_at_unix_epoch_without_quantization_freeze() {
    let base = 1_790_000_000_000.0;
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);

    let wordmark_frames: HashSet<FrameSignature> = (0..10)
        .map(|k| wordmark_signature(&wordmark(base + f64::from(k) * 66.0, theme)))
        .collect();
    assert!(
        wordmark_frames.len() >= 5,
        "wordmark should sweep hues at Unix epoch, got {} distinct frames",
        wordmark_frames.len()
    );

    let mark_glyphs: HashSet<String> = (0..4)
        .map(|k| {
            inline_mark(base + f64::from(k) * 260.0, theme)
                .content
                .to_string()
        })
        .collect();
    assert_eq!(
        mark_glyphs.len(),
        3,
        "inline_mark cycles through ◈/◉/◎ at Unix epoch: {mark_glyphs:?}"
    );
}

#[test]
fn orb_handles_boundary_and_non_finite_timestamps_cleanly() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    for ts in [
        -100.0,
        0.0,
        40_000.0,
        80_000.0,
        3_600_000.0,
        1_790_000_000_000.0,
        f64::NAN,
        f64::INFINITY,
    ] {
        let orb = orb_lines(ts, theme);
        assert_eq!(orb.len(), ORB_HEIGHT);
        for line in &orb {
            assert_eq!(line_text(line).chars().count(), ORB_WIDTH);
        }
        let mini = mini_orb_lines(ts, theme);
        assert_eq!(mini.len(), 4);
        assert_eq!(wordmark(ts, theme).len(), 6);
        let mark = inline_mark(ts, theme);
        assert!(!mark.content.is_empty());
    }
}

#[test]
fn orb_renders_all_color_and_glyph_tiers_with_transparent_outer_cells() {
    let ts = 1_790_000_000_123.0;
    for light in [false, true] {
        for tier in [
            ColorTier::TrueColor,
            ColorTier::Ansi256,
            ColorTier::Ansi16,
            ColorTier::Mono,
        ] {
            for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
                let bg = if light { "light" } else { "dark" };
                let gl = match glyphs {
                    GlyphTier::Blocks => "blocks",
                    GlyphTier::Ascii => "ascii",
                };
                let theme = Theme::detect(|k| match k {
                    "PLASMA_BACKGROUND" => Some(bg.to_owned()),
                    "PLASMA_GLYPHS" => Some(gl.to_owned()),
                    _ => None,
                })
                .with_color_tier(tier);
                let orb = orb_lines(ts, theme);
                assert_eq!(orb.len(), ORB_HEIGHT);
                let joined: String = orb.iter().map(line_text).collect();

                for line in &orb {
                    for span in &line.spans {
                        if tier == ColorTier::Mono {
                            assert_eq!(span.style.fg, None, "mono must emit no fg: {span:?}");
                            assert_eq!(span.style.bg, None, "mono must emit no bg: {span:?}");
                        }
                        if span.content.chars().all(|c| c == ' ') {
                            assert_eq!(
                                span.style.bg, None,
                                "outer whitespace must remain transparent: {span:?}"
                            );
                        }
                    }
                }

                match (tier, glyphs) {
                    (ColorTier::Mono | ColorTier::Ansi16, GlyphTier::Blocks) => {
                        assert!(
                            joined.chars().any(|c| "░▒▓█".contains(c)),
                            "{tier:?} blocks should use shaded density blocks: {joined:?}"
                        );
                        assert!(
                            !joined.chars().any(|c| "▀▄".contains(c)),
                            "{tier:?} blocks should not use halfblocks: {joined:?}"
                        );
                        for line in &orb {
                            for span in &line.spans {
                                assert_eq!(
                                    span.style.bg, None,
                                    "{tier:?} blocks orb must be foreground-only: {span:?}"
                                );
                            }
                        }
                    }
                    (_, GlyphTier::Blocks) => {
                        assert!(
                            joined.chars().all(|c| "▀▄█ ".contains(c)),
                            "color blocks orb must contain only halfblocks and spaces (no leaked outer dots): {joined:?}"
                        );
                        assert!(
                            joined.chars().any(|c| "▀▄█".contains(c)),
                            "color blocks should use halfblocks: {joined:?}"
                        );
                    }
                    (_, GlyphTier::Ascii) => {
                        assert!(
                            joined.is_ascii(),
                            "ascii tier must be pure ASCII: {joined:?}"
                        );
                        assert!(
                            joined.chars().any(|c| ".:+*#@".contains(c)),
                            "ascii orb should use density ramp: {joined:?}"
                        );
                    }
                }

                let mark = inline_mark(ts, theme);
                if glyphs == GlyphTier::Ascii {
                    assert!(mark.content.is_ascii());
                    assert!("*oO".contains(mark.content.as_ref()));
                } else {
                    assert!("◈◉◎".contains(mark.content.as_ref()));
                }
                if tier == ColorTier::Mono {
                    assert_eq!(mark.style.fg, None);
                    let wm = wordmark(ts, theme);
                    assert!(wm.iter().all(|s| s.style.fg.is_none()));
                }
            }
        }
    }
}

#[test]
fn mini_orb_maintains_three_to_four_active_rows_and_morphs_across_full_cycle() {
    let base = 1_790_000_000_000.0;
    let frames = 240;
    let step_ms = 200.0;

    for (tier, glyphs) in [
        (ColorTier::TrueColor, GlyphTier::Blocks),
        (ColorTier::Ansi16, GlyphTier::Blocks),
        (ColorTier::TrueColor, GlyphTier::Ascii),
        (ColorTier::Ansi16, GlyphTier::Ascii),
    ] {
        let theme = Theme::new(tier, glyphs);
        let mut distinct: HashSet<u64> = HashSet::with_capacity(frames);
        let mut prev_hash: Option<u64> = None;
        let mut identical_run = 0usize;

        for k in 0..frames {
            let ts = base + f64::from(u32::try_from(k).unwrap_or(0)) * step_ms;
            let mini = mini_orb_lines(ts, theme);
            assert_eq!(mini.len(), 4, "{tier:?}/{glyphs:?} frame {k}");

            let active_rows = mini
                .iter()
                .filter(|line| {
                    let text = line_text(line);
                    assert_eq!(
                        text.chars().count(),
                        8,
                        "{tier:?}/{glyphs:?} frame {k} width: {text:?}"
                    );
                    text.chars().any(|c| c != ' ')
                })
                .count();
            assert!(
                (3..=4).contains(&active_rows),
                "{tier:?}/{glyphs:?} frame {k} collapsed to {active_rows} active rows: {mini:?}"
            );

            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&frame_signature(&mini), &mut hasher);
            let hash = std::hash::Hasher::finish(&hasher);
            if prev_hash == Some(hash) {
                identical_run += 1;
                assert!(
                    identical_run < 5,
                    "{tier:?}/{glyphs:?} frame {k} froze for {identical_run} consecutive steps"
                );
            } else {
                identical_run = 0;
            }
            prev_hash = Some(hash);
            distinct.insert(hash);
        }

        assert!(
            distinct.len() >= 100,
            "{tier:?}/{glyphs:?} expected rich morphing across {frames} frames, got {} distinct",
            distinct.len()
        );
    }
}

#[test]
fn orb_animates_across_color_tiers_and_both_glyph_tiers() {
    let base = 1_790_000_000_000.0;
    for tier in [ColorTier::TrueColor, ColorTier::Ansi256, ColorTier::Ansi16] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(tier, glyphs);
            let full_frames: HashSet<FrameSignature> = (0..12)
                .map(|k| frame_signature(&orb_lines(base + f64::from(k) * 66.0, theme)))
                .collect();
            assert!(
                full_frames.len() >= 4,
                "{tier:?}/{glyphs:?} 16x7 orb produced only {} distinct frames",
                full_frames.len()
            );
            let mini_frames: HashSet<FrameSignature> = (0..12)
                .map(|k| frame_signature(&mini_orb_lines(base + f64::from(k) * 66.0, theme)))
                .collect();
            assert!(
                mini_frames.len() >= 4,
                "{tier:?}/{glyphs:?} 8x4 orb produced only {} distinct frames",
                mini_frames.len()
            );
        }
    }
}

#[test]
fn the_banner_art_holds_still_in_mono_and_with_motion_off() {
    let art = |now: f64, theme: Theme| {
        (
            orb_lines(now, theme),
            mini_orb_lines(now, theme),
            inline_mark(now, theme),
            wordmark(now, theme),
        )
    };
    for tier in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            for motion in [true, false] {
                let theme = Theme::new(tier, glyphs).with_motion(motion);
                let (a, b) = (art(660.0, theme), art(3_300.0, theme));
                if motion && tier != ColorTier::Mono {
                    assert_ne!(a.0, b.0, "{tier:?}/{glyphs:?}");
                    assert_ne!(a.1, b.1, "{tier:?}/{glyphs:?}");
                    assert_ne!(a.2, b.2, "{tier:?}/{glyphs:?}");
                    assert_ne!(a.3, b.3, "{tier:?}/{glyphs:?}");
                } else {
                    assert_eq!(a, b, "{tier:?}/{glyphs:?} motion={motion}");
                }
            }
        }
    }
}
