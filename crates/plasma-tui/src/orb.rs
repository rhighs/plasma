//! Morphing 3D plasma orb art for the CLI/TUI header.
//!
//! Renders an organically breathing 3D plasma sphere using spherical dome
//! projection, domain-warped dual-vortex interference filaments, a luminous
//! hot core, a Fresnel energy rim, and orbiting ionized sparks. Cycles through
//! real plasma discharge hues: ionized violet/purple (N2+/Ar), auroral green
//! ([O I] 557.7 nm), and incandescent orange (Ne/Na). Uses transparent-bg
//! half-blocks (`▀`/`▄`/`█`) in colour block mode, shaded blocks (`░▒▓█`) in
//! mono/NO_COLOR, and ASCII density ramps in ASCII glyph mode.

use crate::theme::{ColorTier, GlyphTier, TextRole, Theme};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::f64::consts::TAU;

fn seconds(now_ms: f64) -> f64 {
    if now_ms.is_finite() {
        now_ms.max(0.0) / 1000.0
    } else {
        0.0
    }
}

fn phase_unit(sec: f64, cycles_per_sec: f64) -> f32 {
    (sec * cycles_per_sec).rem_euclid(1.0) as f32
}

fn phase_rad(sec: f64, rad_per_sec: f64) -> f32 {
    (sec * rad_per_sec).rem_euclid(TAU) as f32
}

/// Standard header orb dimensions in terminal cells (16 cols x 7 rows = 16x14 subpixels).
pub const ORB_WIDTH: usize = 16;
pub const ORB_HEIGHT: usize = 7;

/// Render the morphing plasma orb at timestamp `now_ms` (milliseconds).
pub fn orb_lines(now_ms: f64, theme: Theme) -> Vec<Line<'static>> {
    render_orb(ORB_WIDTH, ORB_HEIGHT, now_ms, theme)
}

/// Render a smaller morphing orb for compact/narrow terminals.
pub fn mini_orb_lines(now_ms: f64, theme: Theme) -> Vec<Line<'static>> {
    render_orb(8, 4, now_ms, theme)
}

/// Render the `"plasma"` wordmark with a smooth animated plasma hue sweep.
pub fn wordmark(now_ms: f64, theme: Theme) -> Vec<Span<'static>> {
    let letters = "plasma";
    if theme.color_tier() == ColorTier::Mono {
        return vec![Span::styled(
            letters,
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        )];
    }
    let sec = seconds(now_ms);
    let sweep = phase_unit(sec, 0.14);
    let pulse = phase_rad(sec, 1.8);
    let total = letters.len() as f32;
    letters
        .chars()
        .enumerate()
        .map(|(i, ch)| {
            let phase = (i as f32 / total * 0.68 + sweep).rem_euclid(1.0);
            let energy = 0.72 + 0.18 * (pulse + i as f32 * 0.55).sin();
            let mut style = Style::default().add_modifier(Modifier::BOLD);
            if let Some(fg) = theme.plasma_color(phase, energy) {
                style = style.fg(fg);
            }
            Span::styled(ch.to_string(), style)
        })
        .collect()
}

/// Precomputed oscillator phases reduced in `f64` per cycle period before
/// casting to `f32`, avoiding Unix-epoch `f32` quantization freezes.
#[derive(Clone, Copy)]
struct OrbPhase {
    cx: f32,
    cy: f32,
    hot_x: f32,
    hot_y: f32,
    breathe: f32,
    swirl: f32,
    wobble1: f32,
    wobble2: f32,
    wobble3: f32,
    wave1: f32,
    wave2: f32,
    wave3: f32,
    wave4: f32,
    phase_shift: f32,
    spark1: f32,
    spark2: f32,
    spark3: f32,
}

impl OrbPhase {
    fn at(now_ms: f64) -> Self {
        let sec = seconds(now_ms);
        Self {
            cx: (0.018 * (sec * 0.75).rem_euclid(TAU).sin()) as f32,
            cy: (0.018 * (sec * 1.05).rem_euclid(TAU).cos()) as f32,
            hot_x: (-0.15 + 0.15 * (sec * 0.85).rem_euclid(TAU).cos()) as f32,
            hot_y: (-0.17 + 0.13 * (sec * 1.10).rem_euclid(TAU).sin()) as f32,
            breathe: (0.020 * (sec * 1.35).rem_euclid(TAU).sin()) as f32,
            swirl: phase_rad(sec, 0.72),
            wobble1: phase_rad(sec, 1.65),
            wobble2: phase_rad(sec, 2.15),
            wobble3: phase_rad(sec, 1.10),
            wave1: phase_rad(sec, 1.45),
            wave2: phase_rad(sec, 1.20),
            wave3: phase_rad(sec, 0.95),
            wave4: phase_rad(sec, 2.10),
            phase_shift: phase_unit(sec, 0.085),
            spark1: phase_rad(sec, 0.92),
            spark2: phase_rad(sec, -1.28),
            spark3: phase_rad(sec, 0.64),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SparkKind {
    None,
    Soft,
    Bright,
}

/// One sampled sub-pixel of the 3D plasma field.
#[derive(Clone, Copy)]
struct Sample {
    inside: bool,
    phase: f32,
    energy: f32,
    spark: SparkKind,
}

fn angle_diff(a: f32, b: f32) -> f32 {
    let d = (a - b + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    d.abs()
}

fn sample_pixel(nx: f32, ny: f32, p: OrbPhase) -> Sample {
    let x = nx - p.cx;
    let y = ny - p.cy;
    let dist = (x * x + y * y).sqrt();
    let angle = y.atan2(x);

    // Graceful, spherical breathing silhouette with subtle multi-harmonic ripples.
    let wobble = 0.032 * (3.0 * angle + p.wobble1).sin()
        + 0.022 * (2.0 * angle - p.wobble2).cos()
        + 0.012 * (5.0 * angle + p.wobble3).sin();
    let radius = 0.935 + p.breathe + wobble;

    if dist <= radius {
        // Project onto a curved 3D hemisphere so filaments wrap around the sphere.
        let r_norm = (dist / radius).clamp(0.0, 1.0);
        let z = (1.0 - r_norm * r_norm).max(0.0).sqrt();
        let swirl_angle = angle + 0.52 * (1.0 - r_norm) * p.swirl.sin();
        let dome = 0.56 + 0.64 * z;
        let sx = (r_norm * swirl_angle.cos()) / dome;
        let sy = (r_norm * swirl_angle.sin()) / dome;

        // Domain-warped magnetic plasma interference filaments.
        let wx = sx + 0.26 * (sy * 2.5 + p.wave1).sin();
        let wy = sy + 0.26 * (sx * 2.5 - p.wave2).cos();
        let field = (wx * 3.0 + p.wave1).sin()
            + (wy * 2.8 - p.wave2).sin()
            + ((wx - wy) * 2.25 + p.wave3).sin()
            + (r_norm * 4.2 - p.wave4).sin();

        let filament = (field * 0.25).abs();
        let phase = ((field * 0.145 + 0.5) + p.phase_shift + 0.11 * z).rem_euclid(1.0);

        // Luminous drifting inner core + Fresnel ionized energy rim with rich filament contrast.
        let core_dist = ((x - p.hot_x).powi(2) + (y - p.hot_y).powi(2)).sqrt();
        let core = (1.0 - (core_dist * 1.55).min(1.0)).powf(1.75);
        let fresnel = r_norm.powf(2.6) * 0.30;
        let energy = (0.10 + z * 0.26 + filament * 0.46 + core * 0.46 + fresnel).clamp(0.0, 1.0);

        return Sample {
            inside: true,
            phase,
            energy,
            spark: SparkKind::None,
        };
    }

    // Orbiting ionized sparks in the diagonal corona outside the glowing shell.
    let corona_phase = ((angle / std::f32::consts::TAU) + p.phase_shift).rem_euclid(1.0);
    let in_orbit_a = (dist - (radius + 0.095)).abs() < 0.068;
    let in_orbit_b = (dist - (radius + 0.135)).abs() < 0.062;
    let bright = in_orbit_a && angle_diff(angle, p.spark1) < 0.20;
    let soft = (in_orbit_b && angle_diff(angle, p.spark2) < 0.22)
        || (in_orbit_a && angle_diff(angle, p.spark3 + 2.2) < 0.19);

    let (spark, energy) = if bright {
        (SparkKind::Bright, 0.90)
    } else if soft {
        (SparkKind::Soft, 0.70)
    } else {
        (SparkKind::None, 0.0)
    };

    Sample {
        inside: false,
        phase: corona_phase,
        energy,
        spark,
    }
}

fn render_orb(cols: usize, rows: usize, now_ms: f64, theme: Theme) -> Vec<Line<'static>> {
    let p = OrbPhase::at(now_ms);
    let use_halfblocks =
        theme.glyph_tier() == GlyphTier::Blocks && theme.color_tier() != ColorTier::Mono;

    let mut out = Vec::with_capacity(rows);
    for row in 0..rows {
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(cols);
        for col in 0..cols {
            let nx = ((col as f32 + 0.5) / cols as f32) * 2.0 - 1.0;
            let ny_top = ((row as f32 * 2.0 + 0.5) / (rows as f32 * 2.0)) * 2.0 - 1.0;
            let ny_bot = ((row as f32 * 2.0 + 1.5) / (rows as f32 * 2.0)) * 2.0 - 1.0;
            let top = sample_pixel(nx, ny_top, p);
            let bot = sample_pixel(nx, ny_bot, p);
            let (ch, style) = if use_halfblocks {
                halfblock_cell(top, bot, theme)
            } else {
                density_cell(combine_subpixels(top, bot), theme)
            };
            push_merged(&mut spans, ch, style);
        }
        out.push(Line::from(spans));
    }
    out
}

/// Combine the upper and lower sub-rows of a terminal cell for density modes so
/// `Ascii` and `Mono` match half-block vertical coverage.
fn combine_subpixels(top: Sample, bot: Sample) -> Sample {
    match (top.inside, bot.inside) {
        (true, true) => Sample {
            inside: true,
            phase: if top.energy >= bot.energy {
                top.phase
            } else {
                bot.phase
            },
            energy: (top.energy + bot.energy) * 0.5,
            spark: SparkKind::None,
        },
        (true, false) => Sample {
            inside: true,
            phase: top.phase,
            energy: top.energy * 0.65,
            spark: SparkKind::None,
        },
        (false, true) => Sample {
            inside: true,
            phase: bot.phase,
            energy: bot.energy * 0.65,
            spark: SparkKind::None,
        },
        (false, false) => {
            if top.spark == SparkKind::Bright {
                top
            } else if bot.spark == SparkKind::Bright {
                bot
            } else if top.spark == SparkKind::Soft {
                top
            } else if bot.spark == SparkKind::Soft {
                bot
            } else {
                Sample {
                    inside: false,
                    phase: top.phase,
                    energy: 0.0,
                    spark: SparkKind::None,
                }
            }
        }
    }
}

fn halfblock_cell(top: Sample, bot: Sample, theme: Theme) -> (&'static str, Style) {
    match (top.inside, bot.inside) {
        (true, true) => {
            let fg = theme.plasma_color(top.phase, top.energy);
            let bg = theme.plasma_color(bot.phase, bot.energy);
            if fg == bg {
                (
                    "█",
                    fg.map_or_else(Style::default, |c| Style::default().fg(c)),
                )
            } else {
                let mut style = Style::default();
                if let Some(c) = fg {
                    style = style.fg(c);
                }
                if let Some(c) = bg {
                    style = style.bg(c);
                }
                ("▀", style)
            }
        }
        (true, false) => (
            "▀",
            theme
                .plasma_color(top.phase, top.energy)
                .map_or_else(Style::default, |c| Style::default().fg(c)),
        ),
        (false, true) => (
            "▄",
            theme
                .plasma_color(bot.phase, bot.energy)
                .map_or_else(Style::default, |c| Style::default().fg(c)),
        ),
        (false, false) => {
            let spark = if top.spark == SparkKind::Bright {
                Some(top)
            } else if bot.spark == SparkKind::Bright {
                Some(bot)
            } else if top.spark == SparkKind::Soft {
                Some(top)
            } else if bot.spark == SparkKind::Soft {
                Some(bot)
            } else {
                None
            };
            if let Some(s) = spark {
                let ch = match s.spark {
                    SparkKind::Bright => "✦",
                    SparkKind::Soft => "∘",
                    SparkKind::None => " ",
                };
                let mut style = theme
                    .plasma_color(s.phase, s.energy)
                    .map_or_else(Style::default, |c| Style::default().fg(c));
                if s.spark == SparkKind::Bright {
                    style = style.add_modifier(Modifier::BOLD);
                }
                (ch, style)
            } else {
                (" ", Style::default())
            }
        }
    }
}

fn density_cell(sample: Sample, theme: Theme) -> (&'static str, Style) {
    const BLOCKS: [&str; 4] = ["░", "▒", "▓", "█"];
    const ASCII: [&str; 6] = [".", ":", "+", "*", "#", "@"];

    if !sample.inside {
        if sample.spark != SparkKind::None {
            let ch = match (theme.glyph_tier(), sample.spark) {
                (GlyphTier::Blocks, SparkKind::Bright) => "✦",
                (GlyphTier::Blocks, SparkKind::Soft) => "∘",
                (GlyphTier::Ascii, SparkKind::Bright) => "*",
                (GlyphTier::Ascii, SparkKind::Soft) => ".",
                (_, SparkKind::None) => " ",
            };
            let style = match theme.plasma_color(sample.phase, sample.energy) {
                Some(c) => Style::default().fg(c),
                None => Style::default().add_modifier(Modifier::DIM),
            };
            return (ch, style);
        }
        return (" ", Style::default());
    }

    let ch = match theme.glyph_tier() {
        GlyphTier::Blocks => {
            let idx = ((sample.energy * 3.99) as usize).min(BLOCKS.len() - 1);
            BLOCKS[idx]
        }
        GlyphTier::Ascii => {
            let idx = ((sample.energy * 5.99) as usize).min(ASCII.len() - 1);
            ASCII[idx]
        }
    };
    let mut style = match theme.plasma_color(sample.phase, sample.energy) {
        Some(c) => Style::default().fg(c),
        None => Style::default(),
    };
    if sample.energy > 0.72 {
        style = style.add_modifier(Modifier::BOLD);
    } else if sample.energy < 0.34 && theme.color_tier() == ColorTier::Mono {
        style = style.add_modifier(Modifier::DIM);
    }
    (ch, style)
}

fn push_merged(spans: &mut Vec<Span<'static>>, ch: &'static str, style: Style) {
    if let Some(last) = spans.last_mut()
        && last.style == style
    {
        last.content.to_mut().push_str(ch);
        return;
    }
    spans.push(Span::styled(ch.to_string(), style));
}

/// Small 1-line animated plasma glyph for ultra-narrow terminals.
pub fn inline_mark(now_ms: f64, theme: Theme) -> Span<'static> {
    const FRAMES_BLOCKS: [&str; 4] = ["◈", "◉", "◎", "◉"];
    const FRAMES_ASCII: [&str; 4] = ["*", "o", "O", "o"];
    let ms = if now_ms.is_finite() {
        now_ms.max(0.0)
    } else {
        0.0
    };
    let sec = ms / 1000.0;
    let idx = ((ms.rem_euclid(4.0 * 260.0)) / 260.0) as usize % 4;
    let glyph = match theme.glyph_tier() {
        GlyphTier::Blocks => FRAMES_BLOCKS[idx],
        GlyphTier::Ascii => FRAMES_ASCII[idx],
    };
    let phase = phase_unit(sec, 0.22);
    let style = match theme.plasma_color(phase, 0.78) {
        Some(color) => Style::default().fg(color).add_modifier(Modifier::BOLD),
        None => Style::default().add_modifier(Modifier::BOLD),
    };
    Span::styled(glyph, style)
}
