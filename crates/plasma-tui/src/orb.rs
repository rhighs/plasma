//! Morphing 3D plasma orb art for the CLI/TUI header.
//!
//! Renders a clean, self-contained 3D plasma sphere with spherical dome
//! projection, domain-warped swirling magnetic filaments, a luminous inner
//! core, and a crisp Fresnel energy rim — with pure transparent space outside
//! the sphere silhouette (no stray outer dots). Cycles through real plasma
//! discharge hues: ionized violet/purple (N2+/Ar), auroral green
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

/// Standard header orb dimensions in terminal cells (14 cols x 7 rows = 14x14 subpixels).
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
            let energy = 0.74 + 0.18 * (pulse + i as f32 * 0.55).sin();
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
    hot_x: f32,
    hot_y: f32,
    breathe: f32,
    swirl: f32,
    wobble1: f32,
    wobble2: f32,
    wave1: f32,
    wave2: f32,
    wave3: f32,
    wave4: f32,
    phase_shift: f32,
}

impl OrbPhase {
    fn at(now_ms: f64) -> Self {
        let sec = seconds(now_ms);
        Self {
            hot_x: (-0.18 + 0.16 * (sec * 0.85).rem_euclid(TAU).cos()) as f32,
            hot_y: (-0.20 + 0.14 * (sec * 1.12).rem_euclid(TAU).sin()) as f32,
            breathe: (0.016 * (sec * 1.40).rem_euclid(TAU).sin()) as f32,
            swirl: phase_rad(sec, 0.80),
            wobble1: phase_rad(sec, 1.55),
            wobble2: phase_rad(sec, 2.05),
            wave1: phase_rad(sec, 1.55),
            wave2: phase_rad(sec, 1.25),
            wave3: phase_rad(sec, 1.00),
            wave4: phase_rad(sec, 2.20),
            phase_shift: phase_unit(sec, 0.09),
        }
    }
}

/// One sampled sub-pixel of the 3D plasma sphere.
#[derive(Clone, Copy)]
struct Sample {
    inside: bool,
    phase: f32,
    energy: f32,
}

fn sample_pixel(nx: f32, ny: f32, p: OrbPhase) -> Sample {
    let dist = (nx * nx + ny * ny).sqrt();
    let angle = ny.atan2(nx);

    // Clean, balanced circular silhouette with gentle organic plasma breathing.
    let wobble = 0.020 * (3.0 * angle + p.wobble1).sin() + 0.014 * (2.0 * angle - p.wobble2).cos();
    let radius = 0.945 + p.breathe + wobble;

    if dist > radius {
        return Sample {
            inside: false,
            phase: 0.0,
            energy: 0.0,
        };
    }

    // 3D hemisphere dome projection so swirling plasma currents wrap around the orb.
    let r_norm = (dist / radius).clamp(0.0, 1.0);
    let z = (1.0 - r_norm * r_norm).max(0.0).sqrt();
    let twist = angle + (0.68 * (1.0 - r_norm) + 0.22) * p.swirl.sin() + 0.45 * z;
    let dome = 0.54 + 0.66 * z;
    let sx = (r_norm * twist.cos()) / dome;
    let sy = (r_norm * twist.sin()) / dome;

    // Domain-warped magnetic plasma filaments cycling through purple, green, and orange.
    let wx = sx + 0.30 * (sy * 2.7 + p.wave1).sin();
    let wy = sy + 0.30 * (sx * 2.7 - p.wave2).cos();
    let field = (wx * 3.1 + p.wave1).sin()
        + (wy * 2.9 - p.wave2).sin()
        + ((wx - wy) * 2.35 + p.wave3).sin()
        + (r_norm * 4.5 - p.wave4).sin();

    // Smooth ridge filaments + curved hue wrap across the 3D dome.
    let filament = (field * 0.25).abs();
    let phase = ((field * 0.155 + 0.5) + p.phase_shift + 0.14 * z).rem_euclid(1.0);

    // Luminous off-center inner core + soft specular bloom + crisp Fresnel energy rim.
    let core_dist = ((nx - p.hot_x).powi(2) + (ny - p.hot_y).powi(2)).sqrt();
    let core = (1.0 - (core_dist * 1.48).min(1.0)).powf(1.65);
    let fresnel = r_norm.powf(2.7) * 0.34;
    let energy = (0.08 + z * 0.24 + filament * 0.48 + core * 0.48 + fresnel).clamp(0.0, 1.0);

    Sample {
        inside: true,
        phase,
        energy,
    }
}

fn render_orb(cols: usize, rows: usize, now_ms: f64, theme: Theme) -> Vec<Line<'static>> {
    let p = OrbPhase::at(now_ms);
    let use_halfblocks = theme.glyph_tier() == GlyphTier::Blocks
        && matches!(
            theme.color_tier(),
            ColorTier::TrueColor | ColorTier::Ansi256
        );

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
        },
        (true, false) => Sample {
            inside: true,
            phase: top.phase,
            energy: top.energy * 0.65,
        },
        (false, true) => Sample {
            inside: true,
            phase: bot.phase,
            energy: bot.energy * 0.65,
        },
        (false, false) => Sample {
            inside: false,
            phase: 0.0,
            energy: 0.0,
        },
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
        (false, false) => (" ", Style::default()),
    }
}

fn density_cell(sample: Sample, theme: Theme) -> (&'static str, Style) {
    const BLOCKS: [&str; 4] = ["░", "▒", "▓", "█"];
    const ASCII: [&str; 6] = [".", ":", "+", "*", "#", "@"];

    if !sample.inside {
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
