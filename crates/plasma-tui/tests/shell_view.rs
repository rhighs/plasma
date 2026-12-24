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
            let lines = fixture::panel_lines(&panel, None, None, 10, 5_000.0, 96, theme);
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
                shell_text.contains(theme.spinner(5_000.0)),
                "{shell_text:?}"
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

    {
        let mut f = std::fs::OpenOptions::new().append(true).open(&log_path)?;
        for i in 3..=24 {
            writeln!(f, "streamed output line {i:02}")?;
        }
    }
    assert!(view.refresh(task.log.as_deref()));
    assert!(view.output().contains("streamed output line 24"));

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

                let footer =
                    shell_view::footer_line_for(true, true, short_scroll.following(), width, theme);
                assert!(measured(&footer) <= usize::from(width));
            }
        }
    }

    let big_path = dir.path().join("big.log");
    let big_str = big_path.to_str().ok_or("utf8 path")?.to_owned();
    let payload: String = (0..200)
        .map(|i| format!("entry-{i:04}-payload\n"))
        .collect();
    std::fs::write(&big_path, &payload)?;
    let (tail, omitted) = shell_view::read_log_tail(&big_str, 128)?;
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

            let mut compact = Renderer::new(theme);
            compact.set_compact(true);
            let n = compact.measure(&items, 5_000.0, 100);
            let compact_rows: Vec<String> =
                compact.rows(&items, 0..n).iter().map(row_text).collect();
            assert_eq!(compact_rows.len(), 1, "{compact_rows:?}");
            assert!(
                compact_rows[0].contains("ran 1 command"),
                "{compact_rows:?}"
            );

            let mut full = Renderer::new(theme);
            full.set_compact(false);
            let exp_n = full.measure(&items, 5_000.0, 100);
            let expanded_text: String = full
                .rows(&items, 0..exp_n)
                .iter()
                .map(row_text)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                expanded_text.contains("$ export RUST_LOG=debug"),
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

#[test]
fn queued_foreground_and_background_shells_render_waiting_state_across_all_tiers()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(json!({
            "id": "e_start",
            "type": "session.execution.started",
            "created": 1_000.0,
            "data": { "sessionID": "ses_1" }
        }))?)),
    );
    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(json!({
            "id": "e_step",
            "type": "session.step.started",
            "created": 1_000.0,
            "data": {
                "sessionID": "ses_1",
                "assistantMessageID": "a1",
                "started": 1_000.0,
                "model": { "providerID": "openai", "id": "gpt-5.4" }
            }
        }))?)),
    );
    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(json!({
            "id": "e_t0",
            "type": "session.tool.input.started",
            "created": 1_001.0,
            "data": {
                "sessionID": "ses_1",
                "assistantMessageID": "a1",
                "id": "call_fg",
                "name": "shell"
            }
        }))?)),
    );
    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(json!({
            "id": "e_t1",
            "type": "session.tool.called",
            "created": 1_002.0,
            "data": {
                "sessionID": "ses_1",
                "assistantMessageID": "a1",
                "id": "call_fg",
                "input": { "command": "cargo test" },
                "executed": true
            }
        }))?)),
    );
    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(json!({
            "id": "e_t2",
            "type": "session.tool.progress",
            "created": 1_003.0,
            "data": {
                "sessionID": "ses_1",
                "assistantMessageID": "a1",
                "id": "call_fg",
                "metadata": {
                    "output": "",
                    "queued": true,
                    "queue_reason": "memory limit"
                }
            }
        }))?)),
    );

    let mut pending_bg = bg_shell_task(
        "task_bg_q",
        "cargo build",
        "cargo build --workspace",
        None,
        TaskStatus::Pending,
    );
    pending_bg.time.started = None;
    pending_bg.time.created = 2_000.0;

    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![pending_bg.clone()],
        },
    );

    assert!(!shell_view::live(Some(&pending_bg)));
    assert!(shell_view::queued(Some(&pending_bg)));
    assert!(shell_view::stoppable(Some(&pending_bg)));

    let task_rows = plasma_tui_core::overlay::agent_rows(&state);
    assert_eq!(
        task_rows
            .iter()
            .find(|r| r.id == "task:task_bg_q")
            .and_then(|r| r.detail.as_deref()),
        Some("shell · waiting for resources")
    );

    let panel = agents::panel(&state);
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            let mut renderer = Renderer::new(theme);
            let n = renderer.measure(&items, 5_000.0, 100);
            let transcript_text: String = renderer
                .rows(&items, 0..n)
                .iter()
                .map(row_text)
                .collect::<Vec<_>>()
                .join("\n");
            let expected_sep = format!("queued {} memory limit", theme.separator());
            assert!(
                transcript_text.contains(&expected_sep),
                "{color:?} {glyphs:?}: {transcript_text:?}"
            );
            assert!(
                transcript_text.contains(theme.dotted()),
                "{color:?} {glyphs:?}: {transcript_text:?}"
            );

            let working = agents::working(&state, 5_000.0, "esc", 100, theme).ok_or("working")?;
            let working_text = row_text(&working);
            assert!(working_text.contains(&expected_sep), "{working_text:?}");

            let lines = fixture::panel_lines(&panel, None, None, 10, 7_000.0, 96, theme);
            let bg_line = lines
                .iter()
                .find(|l| row_text(l).contains("cargo build"))
                .ok_or("queued bg row")?;
            let bg_text = row_text(bg_line);
            assert!(
                bg_text.contains(&format!("queued {} resources", theme.separator())),
                "{bg_text:?}"
            );
            assert!(bg_text.contains("5.0s"), "{bg_text:?}");

            let mut scroll = TranscriptScroll::default();
            let body = shell_view::body_lines(
                Some(&pending_bg),
                &pending_bg.id,
                "",
                0,
                7_000.0,
                84,
                20,
                &mut scroll,
                theme,
            );
            let body_text: String = body.iter().map(row_text).collect::<Vec<_>>().join("\n");
            assert!(
                body_text.contains("queued for resources")
                    && body_text.contains("waiting to start..."),
                "{body_text:?}"
            );
            let foot = shell_view::footer_line_for(false, true, true, 84, theme);
            let foot_text = row_text(&foot);
            assert!(!foot_text.contains("live following"), "{foot_text:?}");
            assert!(foot_text.contains("x stop"), "{foot_text:?}");
            if glyphs == GlyphTier::Ascii {
                assert!(transcript_text.is_ascii(), "{transcript_text:?}");
                assert!(working_text.is_ascii(), "{working_text:?}");
                assert!(bg_text.is_ascii(), "{bg_text:?}");
                assert!(body_text.is_ascii(), "{body_text:?}");
                assert!(foot_text.is_ascii(), "{foot_text:?}");
            }
        }
    }

    let mut bg_done_state = fixture::ready();
    let mut queued_call = fixture::tool_completed(
        "call_bg",
        "shell",
        json!({ "command": "cargo test", "background": true }),
        "Queued in the background as task task_1 (waiting for resources)...",
        1_000.0,
        1_010.0,
    );
    if let plasma_protocol::AssistantPart::Tool { state, .. } = &mut queued_call
        && let plasma_protocol::ToolState::Completed { metadata, .. } = state.as_mut()
    {
        *metadata = Some(json!({ "task_id": "task_1", "queued": true }));
    }
    fixture::load(
        &mut bg_done_state,
        vec![fixture::assistant(
            "a2",
            1_000.0,
            1_020.0,
            vec![queued_call],
        )],
    );
    let bg_blocks = bg_done_state.blocks();
    let bg_items = transcript::sequence(&bg_blocks, &[]);
    let mut full = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks));
    full.set_compact(false);
    let n = full.measure(&bg_items, 2_000.0, 100);
    let joined: String = full
        .rows(&bg_items, 0..n)
        .iter()
        .map(row_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined.contains("queued in background"), "{joined:?}");
    assert!(!joined.contains("started in background"), "{joined:?}");
    Ok(())
}
