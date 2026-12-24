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

    for (stats, expected_role) in [
        (normal, TextRole::SystemStats),
        (warning, TextRole::FeedbackWarning),
        (critical, TextRole::FeedbackError),
    ] {
        let segs = layout::fitted_segments(
            &StatusInput {
                model: Some("openai/gpt-5.4"),
                system_stats: Some(stats),
                ..StatusInput::default()
            },
            u16::MAX,
            Theme::default(),
        );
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
            }
            if color == ColorTier::Mono {
                assert!(
                    wide.spans
                        .iter()
                        .all(|s| s.style.fg.is_none() && s.style.bg.is_none()),
                    "mono tier must emit no colors"
                );
            }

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
        })),
    );

    let first = SystemStats {
        cpu_percent: Some(140),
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

    for (cpu, sampled_at) in [(Some(42), 2_500.0), (None, 2_600.0)] {
        update(
            &mut state,
            Msg::SystemStatsLoaded {
                directory: "/work/repo".into(),
                stats: SystemStats {
                    cpu_percent: cpu,
                    memory_percent: Some(62),
                    disk_available: Some(90 * GIB),
                    disk_total: Some(200 * GIB),
                },
                sampled_at,
            },
        );
    }
    assert_eq!(
        state.footer().system_stats.and_then(|s| s.cpu_percent),
        Some(42)
    );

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

#[test]
fn status_bar_renders_governor_usage_and_queued_commands_across_all_tiers()
-> Result<(), Box<dyn std::error::Error>> {
    let disabled = plasma_protocol::ResourceStatus {
        enabled: false,
        ..Default::default()
    };
    assert!(
        !layout::fitted_segments(
            &StatusInput {
                model: Some("openai/gpt-5.4"),
                resources: Some(&disabled),
                ..StatusInput::default()
            },
            u16::MAX,
            Theme::default()
        )
        .iter()
        .any(|s| {
            matches!(
                s.kind,
                SegmentKind::GovernorIdle
                    | SegmentKind::GovernorActive
                    | SegmentKind::GovernorQueued
            )
        })
    );

    let queued = plasma_protocol::ResourceStatus {
        enabled: true,
        environment: "host".into(),
        active: 2,
        queued: 3,
        queued_foreground: 1,
        queued_background: 2,
        mem_used_bytes: 4 * GIB,
        mem_limit_bytes: 24 * GIB,
        cpu_used_milli: 2000,
        cpu_limit_milli: 8000,
        host_mem_pct: Some(55),
        host_cpu_pct: Some(40),
        total_mem_bytes: 32 * GIB,
        total_cpus: 10,
    };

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
                resources: Some(&queued),
                ..StatusInput::default()
            };
            let wide = layout::status_line(&input, 110, theme);
            let text = line_text(&wide);
            assert!(text.contains("gov 2 run 3 queued 4G/24G"), "{text:?}");
            if glyphs == GlyphTier::Ascii {
                assert!(text.is_ascii(), "ascii tier leaked non-ASCII: {text:?}");
            }
            if color == ColorTier::Mono {
                assert!(
                    wide.spans
                        .iter()
                        .all(|s| s.style.fg.is_none() && s.style.bg.is_none()),
                    "mono tier must emit no colors"
                );
            }
            let narrow = layout::status_line(&input, 42, theme);
            assert!(measured(&narrow) <= 42);
            assert!(
                line_text(&narrow).contains("3 queued"),
                "queued count must stay visible on narrow terminals: {:?}",
                line_text(&narrow)
            );
        }
    }
    Ok(())
}

#[test]
fn compact_bytes_handles_gib_and_tib_rounding_boundaries() {
    assert_eq!(layout::compact_bytes(0), "0M");
    assert_eq!(layout::compact_bytes(1023 * (1 << 20)), "1023M");
    assert_eq!(layout::compact_bytes(1023 * (1 << 20) + 1), "1G");
    assert_eq!(layout::compact_bytes(GIB - 1), "1G");
    assert_eq!(layout::compact_bytes(GIB), "1G");
    assert_eq!(layout::compact_bytes((1023.96 * GIB as f64) as u64), "1T");
    assert_eq!(layout::compact_bytes(TIB), "1T");
}

#[test]
fn governor_idle_drops_before_place_while_governor_active_survives_place() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let idle = plasma_protocol::ResourceStatus {
        enabled: true,
        environment: "host".into(),
        active: 0,
        queued: 0,
        ..Default::default()
    };
    let active = plasma_protocol::ResourceStatus {
        enabled: true,
        environment: "host".into(),
        active: 1,
        queued: 0,
        mem_used_bytes: 4 * GIB,
        mem_limit_bytes: 8 * GIB,
        ..Default::default()
    };
    let base = StatusInput {
        model: Some("anthropic/claude-sonnet-4"),
        directory: Some("/Users/dev/plasma-workspace"),
        branch: Some("main"),
        ..StatusInput::default()
    };

    let idle_segs = layout::fitted_segments(
        &StatusInput {
            resources: Some(&idle),
            ..base.clone()
        },
        60,
        theme,
    );
    assert!(
        idle_segs.iter().any(|s| s.kind == SegmentKind::Place),
        "place should survive when idle governor drops: {idle_segs:?}"
    );
    assert!(
        !idle_segs
            .iter()
            .any(|s| s.kind == SegmentKind::GovernorIdle),
        "idle governor should drop before place: {idle_segs:?}"
    );

    let active_segs = layout::fitted_segments(
        &StatusInput {
            resources: Some(&active),
            ..base
        },
        60,
        theme,
    );
    assert!(
        active_segs
            .iter()
            .any(|s| s.kind == SegmentKind::GovernorActive),
        "active governor should survive past place: {active_segs:?}"
    );
    assert!(
        !active_segs.iter().any(|s| s.kind == SegmentKind::Place),
        "place should drop before active governor: {active_segs:?}"
    );
}

#[test]
fn narrow_governor_queued_truncates_model_first_and_preserves_waiting_role()
-> Result<(), Box<dyn std::error::Error>> {
    let queued = plasma_protocol::ResourceStatus {
        enabled: true,
        environment: "host".into(),
        active: 2,
        queued: 3,
        mem_used_bytes: 4 * GIB,
        mem_limit_bytes: 24 * GIB,
        ..Default::default()
    };
    let input = StatusInput {
        model: Some("anthropic/claude-opus-4-6-extremely-long-model-name"),
        resources: Some(&queued),
        ..StatusInput::default()
    };
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            let segs = layout::fitted_segments(&input, 32, theme);
            let gov = segs
                .iter()
                .find(|s| s.kind == SegmentKind::GovernorQueued)
                .ok_or("GovernorQueued missing")?;
            assert_eq!(gov.text(), "3 queued");
            assert_eq!(gov.parts[0].role, TextRole::Waiting);
            let wide_segs = layout::fitted_segments(&input, 60, theme);
            let wide_gov = wide_segs
                .iter()
                .find(|s| s.kind == SegmentKind::GovernorQueued)
                .ok_or("wide GovernorQueued missing")?;
            assert!(
                wide_gov
                    .parts
                    .iter()
                    .any(|p| p.role == TextRole::Waiting && p.text.contains("3 queued")),
                "{wide_gov:?}"
            );
            assert!(
                wide_gov
                    .parts
                    .iter()
                    .any(|p| p.role == TextRole::Running && p.text.contains("2 run")),
                "{wide_gov:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn rendered_resources_deduplicates_unchanged_ticks_and_detects_visible_changes() {
    let mut state = common::ready();
    state.resource_status = Some(plasma_protocol::ResourceStatus {
        enabled: true,
        active: 1,
        queued: 0,
        mem_used_bytes: 4 * GIB + 10 * (1 << 20),
        mem_limit_bytes: 24 * GIB,
        cpu_used_milli: 500,
        ..Default::default()
    });
    let before = plasma_tui::runtime::rendered_resources(&state);
    if let Some(status) = state.resource_status.as_mut() {
        status.mem_used_bytes = 4 * GIB + 20 * (1 << 20);
        status.cpu_used_milli = 900;
    }
    assert_eq!(before, plasma_tui::runtime::rendered_resources(&state));

    if let Some(status) = state.resource_status.as_mut() {
        status.queued = 1;
    }
    assert_ne!(before, plasma_tui::runtime::rendered_resources(&state));
}
