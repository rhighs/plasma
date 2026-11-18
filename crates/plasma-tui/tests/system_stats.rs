use plasma_tui::layout::{self, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::goal::{GoalFooter, GoalState};
use plasma_tui_core::{ConnectionStatus, Notice, SystemStats};
use ratatui::text::Line;

fn stats() -> SystemStats {
    SystemStats {
        cpu_percent: Some(18),
        memory_percent: Some(59),
        disk_available: Some(31 * 1024 * 1024 * 1024),
    }
}

fn input() -> StatusInput<'static> {
    StatusInput {
        model: Some("sonnet"),
        directory: Some("/work/plasma"),
        focused: true,
        system_stats: Some(stats()),
        ..StatusInput::default()
    }
}

fn themes() -> impl Iterator<Item = Theme> {
    [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ]
    .into_iter()
    .flat_map(|color| {
        [GlyphTier::Blocks, GlyphTier::Ascii]
            .into_iter()
            .map(move |glyph| Theme::new(color, glyph, true))
    })
}

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn metrics_are_right_aligned_and_use_the_dedicated_role_at_every_tier() {
    for theme in themes() {
        let line = layout::status_line(&input(), 120, theme);
        let shown = text(&line);
        let expected = format!(
            "CPU 18% {} RAM 59% {} disk 31G free",
            theme.separator(),
            theme.separator()
        );
        assert!(shown.starts_with("sonnet"), "{shown}");
        assert!(shown.contains("/work/plasma"), "{shown}");
        assert!(shown.ends_with(&expected), "{shown}");
        assert_eq!(layout::measured(&line), 120);
        if theme.color_tier() == ColorTier::Mono {
            let style = theme.style(TextRole::SystemStats);
            assert!(style.fg.is_none() && style.bg.is_none());
            assert!(style.add_modifier.contains(ratatui::style::Modifier::DIM));
        }
        for label in ["CPU 18%", "RAM 59%", "disk 31G free"] {
            let span = line.spans.iter().find(|span| span.content == label);
            assert_eq!(
                span.map(|span| span.style),
                Some(theme.style(TextRole::SystemStats))
            );
        }
    }
}

#[test]
fn missing_sample_shows_no_metrics_and_unknown_is_not_zero() {
    for theme in themes() {
        let mut input = input();
        input.system_stats = None;
        let absent = text(&layout::status_line(&input, 120, theme));
        for label in ["CPU", "RAM", "disk"] {
            assert!(!absent.contains(label), "{absent}");
        }
        input.system_stats = Some(SystemStats::default());
        let unknown = text(&layout::status_line(&input, 120, theme));
        for label in ["CPU ?", "RAM ?", "disk ?"] {
            assert!(unknown.contains(label), "{unknown}");
        }
        assert!(!unknown.contains("0%"), "{unknown}");
        input.system_stats = Some(SystemStats {
            cpu_percent: Some(0),
            memory_percent: Some(0),
            disk_available: Some(0),
        });
        let zero = text(&layout::status_line(&input, 120, theme));
        assert!(zero.contains("CPU 0%"), "{zero}");
        assert!(zero.contains("RAM 0%"), "{zero}");
        assert!(zero.contains("disk 0"), "{zero}");
        assert!(!zero.contains('?'), "{zero}");
    }
}

#[test]
fn full_percentage_range_is_not_reported_as_unknown() {
    for theme in themes() {
        let mut input = input();
        input.system_stats = Some(SystemStats {
            cpu_percent: Some(100),
            memory_percent: Some(100),
            disk_available: None,
        });
        let shown = text(&layout::status_line(&input, 120, theme));
        assert!(shown.contains("CPU 100%"), "{shown}");
        assert!(shown.contains("RAM 100%"), "{shown}");
        assert!(shown.contains("disk ?"), "{shown}");
    }
}

#[test]
fn shrinking_width_drops_disk_then_ram_then_cpu_without_clipping_the_model() {
    for theme in themes() {
        let input = StatusInput {
            model: Some("sonnet-with-a-long-provider-and-model-name-for-fitting-tests-01"),
            ..input()
        };
        let mut saw = [false; 4];
        for width in 80..=160 {
            let line = layout::status_line(&input, width, theme);
            let shown = text(&line);
            assert!(
                layout::measured(&line) <= usize::from(width),
                "{width}: {shown}"
            );
            assert!(shown.starts_with("sonnet"), "{width}: {shown}");
            let cpu = shown.contains("CPU 18%");
            let ram = shown.contains("RAM 59%");
            let disk = shown.contains("disk 31G free");
            assert!(!disk || ram, "disk outlived RAM at {width}: {shown}");
            assert!(!ram || cpu, "RAM outlived CPU at {width}: {shown}");
            match (cpu, ram, disk) {
                (true, true, true) => saw[0] = true,
                (true, true, false) => saw[1] = true,
                (true, false, false) => saw[2] = true,
                (false, false, false) => saw[3] = true,
                _ => unreachable!(),
            }
        }
        assert!(
            saw.into_iter().all(|seen| seen),
            "each fitting stage must be reachable"
        );
    }
}

#[test]
fn narrow_and_unicode_directories_never_make_the_line_wrap() {
    for theme in themes() {
        for directory in ["/work/plasma", "/work/项目/🦀/plasma"] {
            let mut input = input();
            input.directory = Some(directory);
            for width in 0..=160 {
                let line = layout::status_line(&input, width, theme);
                assert!(
                    layout::measured(&line) <= usize::from(width),
                    "{width}: {}",
                    text(&line)
                );
            }
        }
    }
}

#[test]
fn long_directory_is_shortened_instead_of_displacing_all_stats() {
    for theme in themes() {
        let mut input = input();
        input.directory =
            Some("/an/extremely/long/checkout/location/whose/parent/components/do/not/fit/plasma");
        let line = layout::status_line(&input, 100, theme);
        let shown = text(&line);
        assert!(shown.contains("sonnet"), "{shown}");
        assert!(shown.contains("plasma"), "{shown}");
        assert!(shown.contains("CPU 18%"), "{shown}");
        assert!(shown.contains("RAM 59%"), "{shown}");
        assert!(shown.contains("disk 31G free"), "{shown}");
        assert!(!shown.contains("/an/extremely/long/checkout"), "{shown}");
        assert!(layout::measured(&line) <= 100);
    }
}

#[test]
fn stats_do_not_displace_model_errors_or_workflow_status() {
    let notice = Notice {
        text: "provider failed".into(),
        error: true,
    };
    let goal = GoalFooter {
        text: "finish the release".into(),
        state: GoalState::Active,
        used: 0,
        reason: None,
    };
    for theme in themes() {
        let input = StatusInput {
            notice: Some(&notice),
            connection: Some(ConnectionStatus::Disconnected),
            subagents: 2,
            waiting: 1,
            goal: Some(&goal),
            ..input()
        };
        for width in [80, 120, 200] {
            let line = layout::status_line(&input, width, theme);
            let shown = text(&line);
            for label in [
                "sonnet",
                "provider failed",
                "offline",
                "2 subagents",
                "1 waiting",
            ] {
                assert!(shown.contains(label), "{width}: {shown}");
            }
            assert!(shown.ends_with("goal active"), "{width}: {shown}");
            assert!(layout::measured(&line) <= usize::from(width));
            let error = line.spans.iter().find(|span| span.content == notice.text);
            assert_eq!(
                error.map(|span| span.style),
                Some(theme.style(TextRole::FeedbackError))
            );
        }
    }
}
