//! Morphing plasma orb art for the CLI/TUI intro.
//!
//! Renders an organically pulsing sphere driven by a 2D multi-wave plasma
//! interference field cycling through real plasma discharge hues: ionized
//! violet/purple (N2+/Ar), auroral green ([O I] 557.7 nm), and incandescent
//! orange (Ne/Na). Uses transparent-background half-blocks (`▀`/`▄`/`█`) in
//! color block mode, shaded blocks (`░▒▓█`) in mono/NO_COLOR, and ASCII
//! density ramps in ASCII glyph mode.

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

/// Standard intro orb dimensions in terminal cells (14 cols x 7 rows = 14x14 pixels).
pub const ORB_WIDTH: usize = 14;
pub const ORB_HEIGHT: usize = 7;

/// Render the morphing plasma orb at timestamp `now_ms` (milliseconds).
pub fn orb_lines(now_ms: f64, theme: Theme) -> Vec<Line<'static>> {
    render_orb(ORB_WIDTH, ORB_HEIGHT, now_ms, theme)
}

/// Render a smaller morphing orb for compact/narrow terminals.
pub fn mini_orb_lines(now_ms: f64, theme: Theme) -> Vec<Line<'static>> {
    render_orb(8, 4, now_ms, theme)
}

/// Render the `"plasma"` wordmark with a subtle animated plasma hue sweep.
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
            let energy = 0.68 + 0.18 * (pulse + i as f32 * 0.55).sin();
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
    wobble1: f32,
    wobble2: f32,
    wobble3: f32,
    wave1: f32,
    wave2: f32,
    wave3: f32,
    wave4: f32,
    phase_shift: f32,
    spark1a: f32,
    spark1b: f32,
    spark2a: f32,
    spark2b: f32,
}

impl OrbPhase {
    fn at(now_ms: f64) -> Self {
        let sec = seconds(now_ms);
        Self {
            cx: (0.04 * (sec * 0.85).rem_euclid(TAU).sin()) as f32,
            cy: (0.04 * (sec * 1.15).rem_euclid(TAU).cos()) as f32,
            hot_x: (0.18 * (sec * 0.90).rem_euclid(TAU).cos()) as f32,
            hot_y: (-0.15 * (sec * 1.15).rem_euclid(TAU).sin()) as f32,
            wobble1: phase_rad(sec, 1.9),
            wobble2: phase_rad(sec, 2.4),
            wobble3: phase_rad(sec, 1.2),
            wave1: phase_rad(sec, 1.45),
            wave2: phase_rad(sec, 1.20),
            wave3: phase_rad(sec, 0.95),
            wave4: phase_rad(sec, 2.10),
            phase_shift: phase_unit(sec, 0.075),
            spark1a: phase_rad(sec, 0.9),
            spark1b: phase_rad(sec, 0.4),
            spark2a: phase_rad(sec, 1.25),
            spark2b: phase_rad(sec, 0.6),
        }
    }
}

/// One sampled pixel of the plasma field.
#[derive(Clone, Copy)]
struct Sample {
    inside: bool,
    phase: f32,
    energy: f32,
    spark: bool,
}

fn sample_pixel(nx: f32, ny: f32, p: OrbPhase) -> Sample {
    // Gentle floating drift of the orb center.
    let x = nx - p.cx;
    let y = ny - p.cy;
    let dist = (x * x + y * y).sqrt();
    let angle = y.atan2(x);

    // Organic multi-harmonic morphing silhouette.
    let wobble = 0.13 * (3.0 * angle + p.wobble1).sin()
        + 0.09 * (2.0 * angle - p.wobble2).cos()
        + 0.05 * (5.0 * angle + p.wobble3).sin();
    let radius = 0.72 + wobble;

    // 2D multi-wave interference field inside the orb.
    let wave = (x * 2.9 + p.wave1).sin()
        + (y * 2.7 - p.wave2).sin()
        + ((x + y) * 2.15 + p.wave3).sin()
        + (dist * 3.8 - p.wave4).sin();
    let phase = ((wave * 0.125 + 0.5) + p.phase_shift).rem_euclid(1.0);

    // Drifting incandescent hot core inside the sphere.
    let core_dist = ((x - p.hot_x).powi(2) + (y - p.hot_y).powi(2)).sqrt();

    if dist <= radius {
        let rim = (1.0 - (dist / radius).powf(1.55)).clamp(0.0, 1.0);
        let core = (1.0 - (core_dist * 1.45).min(1.0)).powf(1.4);
        let ripple = 0.12 * (wave * 0.25);
        let energy = (0.24 + rim * 0.52 + core * 0.42 + ripple).clamp(0.0, 1.0);
        return Sample {
            inside: true,
            phase,
            energy,
            spark: false,
        };
    }

    // Subtle orbiting ionized sparks just outside the corona.
    let spark_orbit = (dist - (radius + 0.13)).abs() < 0.065;
    let spark_hit = spark_orbit
        && (((angle - p.spark1a).sin().abs() > 0.985 && (angle + p.spark1b).cos() > 0.2)
            || ((angle + p.spark2a + 2.1).sin().abs() > 0.988
                && (angle - p.spark2b).cos() < -0.25));

    Sample {
        inside: false,
        phase,
        energy: if spark_hit { 0.72 } else { 0.0 },
        spark: spark_hit,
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
            spark: false,
        },
        (true, false) => Sample {
            inside: true,
            phase: top.phase,
            energy: top.energy * 0.6,
            spark: false,
        },
        (false, true) => Sample {
            inside: true,
            phase: bot.phase,
            energy: bot.energy * 0.6,
            spark: false,
        },
        (false, false) => {
            if top.spark {
                top
            } else if bot.spark {
                bot
            } else {
                Sample {
                    inside: false,
                    phase: top.phase,
                    energy: 0.0,
                    spark: false,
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
            let spark = if top.spark {
                Some(top)
            } else if bot.spark {
                Some(bot)
            } else {
                None
            };
            if let Some(s) = spark {
                let style = theme
                    .plasma_color(s.phase, s.energy)
                    .map_or_else(Style::default, |c| Style::default().fg(c));
                ("∘", style)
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
        if sample.spark {
            let ch = match theme.glyph_tier() {
                GlyphTier::Blocks => "∘",
                GlyphTier::Ascii => ".",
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
    let style = match theme.plasma_color(phase, 0.75) {
        Some(color) => Style::default().fg(color).add_modifier(Modifier::BOLD),
        None => Style::default().add_modifier(Modifier::BOLD),
    };
    Span::styled(glyph, style)
}
