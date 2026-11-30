//! Status-bar host resource monitor tests: CPU, RAM, and workspace disk
//! formatting, pressure thresholds, drop priority, Goal alignment, reducer
//! staleness, and all theme color/glyph tiers.

mod common;

use plasma_tui::layout::{self, SegmentKind, StatusInput, free_text, measured};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::goal::{GoalFooter, GoalState};
use plasma_tui_core::{Msg, SystemStats, update};

const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;

fn line_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn free_text_formats_terabytes_gigabytes_megabytes_and_bytes_cleanly() {
    assert_eq!(free_text(142 * GIB), "142G free");
    assert_eq!(free_text(10 * GIB), "10G free");
    assert_eq!(free_text(4 * GIB + 256 * (1 << 20)), "4.2G free");
    assert_eq!(free_text(2 * GIB), "2G free");
    assert_eq!(free_text(512 * (1 << 20)), "512M free");
    assert_eq!(free_text(900), "900B free");
    assert_eq!(free_text(15 * TIB), "15T free");
    assert_eq!(free_text(TIB + 512 * GIB), "1.5T free");
}

#[test]
fn status_bar_renders_pressure_colored_system_stats_across_all_tiers_and_widths()
-> Result<(), Box<dyn std::error::Error>> {
    let normal = SystemStats {
        cpu_percent: Some(24),
        memory_percent: Some(52),
        disk_available: Some(142 * GIB),
        disk_total: Some(500 * GIB),
    };
    let warning = SystemStats {
        cpu_percent: Some(74),
        memory_percent: Some(81),
        disk_available: Some(12 * GIB),
        disk_total: Some(500 * GIB),
    };
    let critical = SystemStats {
        cpu_percent: Some(95),
        memory_percent: Some(94),
        disk_available: Some(3 * GIB),
        disk_total: Some(500 * GIB),
    };

    // Semantic pressure roles escalate cleanly: SystemStats -> FeedbackWarning -> FeedbackError.
    for (stats, expected_role) in [
        (normal, TextRole::SystemStats),
        (warning, TextRole::FeedbackWarning),
        (critical, TextRole::FeedbackError),
    ] {
        let segs = layout::status_segments(&StatusInput {
            model: Some("openai/gpt-5.4"),
            system_stats: Some(stats),
            ..StatusInput::default()
        });
        for kind in [
            SegmentKind::SystemCpu,
            SegmentKind::SystemRam,
            SegmentKind::SystemDisk,
        ] {
            let seg = segs
                .iter()
                .find(|s| s.kind == kind)
                .ok_or_else(|| format!("missing {kind:?}"))?;
            let value_part = seg.parts.last().ok_or("missing value part")?;
            assert_eq!(
                value_part.role, expected_role,
                "{kind:?} expected {expected_role:?}, got {seg:?}"
            );
        }
    }

    // All 4 color tiers (including NO_COLOR/Mono) and both glyph tiers fit without overflow.
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            let input = StatusInput {
                model: Some("openai/gpt-5.4"),
                directory: Some("/Users/dev/plasma"),
                branch: Some("main"),
                system_stats: Some(normal),
                ..StatusInput::default()
            };
            let wide = layout::status_line(&input, 110, theme);
            assert!(measured(&wide) <= 110);
            let wide_text = line_text(&wide);
            assert!(wide_text.contains("cpu "), "{wide_text:?}");
            assert!(wide_text.contains("24%"), "{wide_text:?}");
            assert!(wide_text.contains("ram "), "{wide_text:?}");
            assert!(wide_text.contains("52%"), "{wide_text:?}");
            assert!(wide_text.contains("disk 142G free"), "{wide_text:?}");
            if glyphs == GlyphTier::Ascii {
                assert!(
                    wide_text.is_ascii(),
                    "ascii tier leaked non-ASCII: {wide_text:?}"
                );
            } else {
                assert!(
                    wide_text.contains(theme.meter_bar(24)),
                    "blocks tier should show micro-meter bar: {wide_text:?}"
                );
            }
            if color == ColorTier::Mono {
                assert!(
                    wide.spans
                        .iter()
                        .all(|s| s.style.fg.is_none() && s.style.bg.is_none()),
                    "mono tier must emit no colors"
                );
            }

            // Narrow width never overflows and drops disk -> ram -> cpu before primary model.
            for w in [24u16, 36, 48, 59] {
                let narrow = layout::status_line(&input, w, theme);
                assert!(measured(&narrow) <= usize::from(w));
                assert!(line_text(&narrow).contains("gpt-5.4"));
            }
        }
    }
    Ok(())
}

#[test]
fn system_stats_stay_left_of_goal_so_goal_remains_on_the_right_edge() {
    let goal = GoalFooter {
        text: "ship release".into(),
        state: GoalState::Active,
        used: 1,
        reason: None,
    };
    let input = StatusInput {
        model: Some("openai/gpt-5.4"),
        goal: Some(&goal),
        system_stats: Some(SystemStats {
            cpu_percent: Some(18),
            memory_percent: Some(44),
            disk_available: Some(80 * GIB),
            disk_total: Some(256 * GIB),
        }),
        ..StatusInput::default()
    };
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let line = layout::status_line(&input, 100, theme);
    let text = line_text(&line);
    assert!(text.contains("cpu "), "{text:?}");
    assert!(text.contains("disk 80G free"), "{text:?}");
    assert!(
        text.trim_end().ends_with("goal active"),
        "goal badge must stay pinned to the far right edge for clicks: {text:?}"
    );
}

#[test]
fn reducer_keeps_fresh_directory_stats_and_ignores_stale_or_invalid_samples() {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::LocationLoaded(Box::new(plasma_protocol::LocationInfo {
            directory: "/work/repo".into(),
            project: plasma_protocol::ProjectInfo {
                id: "proj_1".into(),
                directory: "/work/repo".into(),
                canonical: "/work/repo".into(),
            },
        })),
    );

    let first = SystemStats {
        cpu_percent: Some(140), // invalid >100 clamped to None at boundary
        memory_percent: Some(61),
        disk_available: Some(90 * GIB),
        disk_total: Some(200 * GIB),
    };
    update(
        &mut state,
        Msg::SystemStatsLoaded {
            directory: "/work/repo".into(),
            stats: first,
            sampled_at: 2_000.0,
        },
    );
    assert_eq!(
        state.footer().system_stats,
        Some(SystemStats {
            cpu_percent: None,
            memory_percent: Some(61),
            disk_available: Some(90 * GIB),
            disk_total: Some(200 * GIB),
        })
    );

    // Out-of-order older sample for the same directory is ignored.
    update(
        &mut state,
        Msg::SystemStatsLoaded {
            directory: "/work/repo".into(),
            stats: SystemStats {
                cpu_percent: Some(99),
                memory_percent: Some(99),
                disk_available: Some(GIB),
                disk_total: Some(200 * GIB),
            },
            sampled_at: 1_500.0,
        },
    );
    assert_eq!(
        state.footer().system_stats.and_then(|s| s.memory_percent),
        Some(61)
    );

    // Sample for a different directory is not shown under `/work/repo`.
    update(
        &mut state,
        Msg::SystemStatsLoaded {
            directory: "/other/dir".into(),
            stats: SystemStats {
                cpu_percent: Some(5),
                memory_percent: Some(10),
                disk_available: Some(50 * GIB),
                disk_total: Some(100 * GIB),
            },
            sampled_at: 3_000.0,
        },
    );
    assert_eq!(state.footer().system_stats, None);
}
