//! Background shell distinct visuals, live output stream viewer, and
//! multi-line shell command readability tests across all theme tiers.

mod common;

use common as fixture;
use plasma_protocol::{TaskInfo, TaskStatus};
use plasma_tui::agents;
use plasma_tui::layout::measured;
use plasma_tui::shell_view::{self, ShellView};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{Msg, TranscriptScroll, update};
use serde_json::json;
use std::io::Write as _;

fn row_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn bg_shell_task(
    id: &str,
    title: &str,
    desc: &str,
    log: Option<&str>,
    status: TaskStatus,
) -> TaskInfo {
    let mut task = fixture::task(id, "ses_1", "", title, status, 1_000.0, 2_000.0);
    task.session_id = None;
    task.kind = Some("shell".into());
    task.description = Some(desc.into());
    task.log = log.map(str::to_owned);
    task
}

#[test]
fn background_shell_rows_have_distinct_graphics_from_subagent_rows_across_all_tiers()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = fixture::ready();
    let sub = fixture::task(
        "task_sub",
        "ses_1",
        "ses_child",
        "inspect tests",
        TaskStatus::Running,
        1_000.0,
        1_500.0,
    );
    let bg = bg_shell_task(
        "task_bg",
        "cargo test --workspace",
        "cargo test --workspace --nocapture",
        Some("/tmp/bg.log"),
        TaskStatus::Running,
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![sub, bg],
        },
    );
    let panel = agents::panel(&state);
    assert_eq!(panel.running_subs(), 1);
    assert_eq!(panel.running_shells(), 1);

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            let lines = agents::panel_lines(&panel, None, None, 5_000.0, 96, theme);
            let sub_line = lines
                .iter()
                .find(|l| row_text(l).contains("inspect tests"))
                .ok_or("subagent row")?;
            let shell_line = lines
                .iter()
                .find(|l| row_text(l).contains("cargo test --workspace"))
                .ok_or("shell row")?;

            let sub_text = row_text(sub_line);
            let shell_text = row_text(shell_line);
            assert!(sub_text.contains(theme.spinner(5_000.0)), "{sub_text:?}");
            assert!(
                shell_text.contains(theme.shell_activity(5_000.0)),
                "{shell_text:?}"
            );
            assert_ne!(
                theme.spinner(5_000.0),
                theme.shell_activity(5_000.0),
                "shell activity glyph must differ from subagent spinner"
            );
            assert!(
                shell_text.contains("$ cargo test --workspace"),
                "no awkward double space after $: {shell_text:?}"
            );
            assert!(shell_text.contains("bg"), "{shell_text:?}");
            if color != ColorTier::Mono {
                let shell_prompt_span = shell_line
                    .spans
                    .iter()
                    .find(|s| s.content.as_ref() == "$ ")
                    .ok_or("$ span")?;
                assert_eq!(
                    shell_prompt_span.style.fg,
                    theme.style(TextRole::CommandPrompt).fg
                );
            }
        }
    }
    Ok(())
}

#[test]
fn shell_view_streams_growing_log_shows_full_multiline_command_and_pins_scroll()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let log_path = dir.path().join("bg-shell.log");
    let log_str = log_path.to_str().ok_or("utf8 path")?.to_owned();
    std::fs::write(&log_path, "boot line 1\nboot line 2\n")?;

    let full_cmd = "set -e\ncargo check --all-targets\necho COMPLETE_MARKER";
    let task = bg_shell_task(
        "task_bg_stream",
        "set -e; cargo check...",
        full_cmd,
        Some(&log_str),
        TaskStatus::Running,
    );

    let mut view = ShellView::new(task.id.clone());
    assert!(view.refresh(task.log.as_deref()));
    assert!(
        !view.refresh(task.log.as_deref()),
        "unchanged log skips reread"
    );
    assert!(view.output().contains("boot line 1"));

    // Append more output while running and confirm refresh picks it up.
    {
        let mut f = std::fs::OpenOptions::new().append(true).open(&log_path)?;
        for i in 3..=24 {
            writeln!(f, "streamed output line {i:02}")?;
        }
    }
    assert!(view.refresh(task.log.as_deref()));
    assert!(view.output().contains("streamed output line 24"));

    // Render across all 4 color tiers & both glyph tiers at narrow + desktop widths.
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            for width in [36u16, 84u16] {
                let header = shell_view::header_line(Some(&task), &task.id, 5_000.0, width, theme);
                assert!(measured(&header) <= usize::from(width));
                assert!(row_text(&header).contains("back"));

                let mut scroll = TranscriptScroll::default();
                // Tall view shows full untruncated multi-line command AND streamed tail.
                let body = shell_view::body_lines(
                    Some(&task),
                    &task.id,
                    view.output(),
                    view.truncated_bytes(),
                    5_000.0,
                    width,
                    40,
                    &mut scroll,
                    theme,
                );
                for line in &body {
                    assert!(measured(line) <= usize::from(width));
                }
                let joined: String = body.iter().map(row_text).collect::<Vec<_>>().join("\n");
                assert!(joined.contains("set -e"), "{joined}");
                assert!(joined.contains("cargo check --all-targets"), "{joined}");
                assert!(joined.contains("echo COMPLETE_MARKER"), "{joined}");
                assert!(joined.contains("streamed output line 24"), "{joined}");

                // Short view starts following the newest output, then scrolls up to top command.
                let mut short_scroll = TranscriptScroll::default();
                let tail_view = shell_view::body_lines(
                    Some(&task),
                    &task.id,
                    view.output(),
                    view.truncated_bytes(),
                    5_000.0,
                    width,
                    8,
                    &mut short_scroll,
                    theme,
                );
                let tail_text: String = tail_view
                    .iter()
                    .map(row_text)
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(tail_text.contains("streamed output line 24"), "{tail_text}");
                short_scroll.jump_to(0);
                assert!(!short_scroll.following());
                let top_view = shell_view::body_lines(
                    Some(&task),
                    &task.id,
                    view.output(),
                    view.truncated_bytes(),
                    5_000.0,
                    width,
                    8,
                    &mut short_scroll,
                    theme,
                );
                let top_text: String = top_view.iter().map(row_text).collect::<Vec<_>>().join("\n");
                assert!(top_text.contains("set -e"), "{top_text}");

                let footer = shell_view::footer_line(true, short_scroll.following(), width, theme);
                assert!(measured(&footer) <= usize::from(width));
            }
        }
    }

    // Large log tail truncation skips partial leading line cleanly.
    let big_path = dir.path().join("big.log");
    let big_str = big_path.to_str().ok_or("utf8 path")?.to_owned();
    let payload: String = (0..200)
        .map(|i| format!("entry-{i:04}-payload\n"))
        .collect();
    std::fs::write(&big_path, &payload)?;
    let (tail, omitted) = shell_view::read_log_tail(&big_str, 128);
    assert!(omitted > 0);
    assert!(
        tail.starts_with("entry-"),
        "partial first line skipped: {tail:?}"
    );
    assert!(tail.contains("entry-0199-payload"));
    Ok(())
}

#[test]
fn multiline_shell_commands_stay_readable_in_compact_default_and_expanded_modes()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = fixture::ready();
    let cmd = "export RUST_LOG=debug\ncargo test -p plasma-tui\necho ALL_GREEN";
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "a1",
            1_000.0,
            1_050.0,
            vec![fixture::tool_completed(
                "call_multi",
                "shell",
                json!({ "command": cmd }),
                "test result: ok\nALL_GREEN\n",
                1_000.0,
                1_040.0,
            )],
        )],
    );
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);

    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);

            // Compact mode puts `$ command` right after `shell` and previews multi-line continuation.
            let mut compact = Renderer::new(theme);
            compact.set_compact(true);
            compact.set_clickable(true);
            let n = compact.measure(&items, 5_000.0, 100);
            let compact_rows: Vec<String> =
                compact.rows(&items, 0..n).iter().map(row_text).collect();
            assert_eq!(compact_rows.len(), 1, "{compact_rows:?}");
            let r0 = &compact_rows[0];
            assert!(r0.contains("$ export RUST_LOG=debug"), "{r0:?}");
            assert!(r0.contains("cargo test -p plasma-tui"), "{r0:?}");
            assert!(r0.contains("(+1 line)"), "{r0:?}");
            let cmd_pos = r0.find("$ export").ok_or("missing $ command")?;
            let shell_pos = r0.find("shell").ok_or("missing shell")?;
            assert!(cmd_pos > shell_pos, "{r0:?}");

            // Expanded mode shows EVERY line of the multi-line command AND the output!
            let fold = compact.targets(&items, 0..n)[0]
                .clone()
                .ok_or("expected clickable fold")?;
            compact.toggle(fold);
            let exp_n = compact.measure(&items, 5_000.0, 100);
            let expanded_text: String = compact
                .rows(&items, 0..exp_n)
                .iter()
                .map(row_text)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                expanded_text.contains("export RUST_LOG=debug"),
                "{expanded_text}"
            );
            assert!(
                expanded_text.contains("cargo test -p plasma-tui"),
                "{expanded_text}"
            );
            assert!(expanded_text.contains("echo ALL_GREEN"), "{expanded_text}");
            assert!(expanded_text.contains("ALL_GREEN"), "{expanded_text}");
        }
    }
    Ok(())
}
