//! The inline runtime surface: terminal setup, viewport layout, status fitting
//! and the screen renderer.

mod common;

use plasma_tui::agents;
use plasma_tui::layout::{
    self, StatusInput, fitted_segments, inline_height, measure, viewport_layout,
};
use plasma_tui::runtime::{OverlayView, Screen, render_screen};
use plasma_tui::terminal;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::{Notice, SessionStatus};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::{Terminal, TerminalOptions, Viewport};

type Test = Result<(), Box<dyn std::error::Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn setup_turns_capabilities_on_and_restore_turns_them_off() {
    let setup = terminal::Setup::new(true);
    let startup = setup.startup();
    let restore = setup.restore();
    for (on, off) in [
        (terminal::BRACKETED_PASTE_ON, terminal::BRACKETED_PASTE_OFF),
        (terminal::FOCUS_ON, terminal::FOCUS_OFF),
        (terminal::KEYBOARD_ON, terminal::KEYBOARD_OFF),
    ] {
        assert!(startup.contains(on));
        assert!(restore.contains(off));
    }
    assert!(restore.starts_with(terminal::CURSOR_ON));
    assert!(
        !startup.contains("?1000h"),
        "inline never enables the mouse"
    );
    assert!(!startup.contains(terminal::CLEAR_SCROLLBACK));
    assert!(!restore.contains(terminal::CLEAR_SCROLLBACK));
    assert!(!startup.contains(terminal::TITLE_PUSH));

    let legacy = terminal::Setup::new(false).with_title(true);
    assert!(!legacy.startup().contains(terminal::KEYBOARD_ON));
    assert!(legacy.startup().contains(terminal::TITLE_PUSH));
    assert!(legacy.restore().contains(terminal::TITLE_POP));

    let full = legacy.with_fullscreen(true);
    assert!(full.startup().starts_with(terminal::ALT_SCREEN_ON));
    assert!(full.startup().contains(terminal::MOUSE_ON));
    assert!(full.restore().ends_with(terminal::ALT_SCREEN_OFF));
    assert!(full.restore().contains(terminal::MOUSE_OFF));

    let clear = terminal::CLEAR_ALL;
    assert!(clear.find("\x1b[2J") < clear.find(terminal::CLEAR_SCROLLBACK));
}

#[test]
fn every_restore_erases_the_inline_viewport_first() {
    let inline = terminal::Setup::new(false);
    let seq = terminal::restore_sequence(inline, Some(17), 0);
    assert!(seq.starts_with("\x1b[18;1H\x1b[J"), "{seq:?}");
    assert!(seq.ends_with(&inline.restore()));
    assert_eq!(
        terminal::restore_sequence(inline, None, 4),
        inline.restore()
    );
    let seq = terminal::restore_sequence(inline, Some(17), 4);
    assert!(seq.starts_with("\x1b[14;1H\x1b[J"), "{seq:?}");
    let seq = terminal::restore_sequence(inline, Some(3), 40);
    assert!(seq.starts_with("\x1b[1;1H\x1b[J"), "{seq:?}");
    let full = inline.with_fullscreen(true);
    assert_eq!(
        terminal::restore_sequence(full, Some(17), 4),
        full.restore()
    );
}

#[test]
fn the_agents_panel_caps_at_ten_rows() {
    let view = viewport_layout(Rect::new(0, 0, 80, 40), 1, 0, false, 20);
    assert_eq!(view.agents.height, 10);
}

#[test]
fn the_viewport_is_bounded_and_its_stack_never_overlaps() {
    assert_eq!(inline_height(8), 6);
    assert_eq!(inline_height(100), 22);
    let area = Rect::new(0, 0, 80, 24);
    let v = viewport_layout(area, 1, 3, true, 2);
    assert_eq!(v.status, Rect::new(0, 23, 80, 1));
    assert_eq!(v.agents, Rect::new(0, 21, 80, 2));
    assert_eq!(v.tail, Rect::new(0, 0, 80, 11));
    assert_eq!(v.request.bottom() + 1, v.live.top());
    let stack = [
        v.tail, v.request, v.live, v.rule, v.prompt, v.bottom, v.agents, v.status,
    ];
    assert!(stack.windows(2).all(|w| w[0].bottom() <= w[1].top()));
    assert_eq!(viewport_layout(area, 1, 0, false, 0).live.height, 0);

    let tiny = Rect::new(0, 0, 40, 5);
    let v = viewport_layout(tiny, 3, 6, true, 0);
    assert!(v.status.bottom() <= tiny.bottom());
    assert!(v.tail.top() >= tiny.top());
}

#[test]
fn live_layout_reserves_transcript_space_and_clips_chrome() {
    for height in 0..=30 {
        for width in [0, 1, 80] {
            for prompt in [0, 1, 3, u16::MAX] {
                for agents in [0, 2, u16::MAX] {
                    for request in [0, 3, u16::MAX] {
                        for live in [false, true] {
                            let area = Rect::new(7, 11, width, height);
                            let v = viewport_layout(area, prompt, request, live, agents);
                            let stack = [
                                v.tail, v.request, v.live, v.rule, v.prompt, v.bottom, v.agents,
                                v.status,
                            ];
                            assert!(
                                stack.iter().all(|rect| {
                                    rect.x == area.x
                                        && rect.width == width
                                        && rect.y >= area.y
                                        && rect.bottom() <= area.bottom()
                                }),
                                "{area:?}: {stack:?}"
                            );
                            assert!(stack.windows(2).all(|w| w[0].bottom() <= w[1].top()));
                            assert_eq!(v.status.bottom(), area.bottom());
                            assert_eq!(v.live.height, u16::from(live && height >= 6));
                            if height >= 5 {
                                assert!(v.tail.height >= 1, "{area:?}: {stack:?}");
                            }
                            if live && height >= 7 {
                                assert_eq!(v.request.bottom() + 1, v.live.y);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn status_input(model: &str) -> StatusInput<'_> {
    StatusInput {
        model: Some(model),
        no_model: false,
        context: None,
        cost: Some(1.84),
        directory: Some("/tmp/app"),
        branch: Some("main"),
        goal: None,
        fast: false,
        waiting: 1,
        subagents: 0,
        connection: None,
        attention: false,
        focused: true,
        expanded: false,
        system_stats: None,
    }
}

#[test]
fn the_status_line_fits_every_width_and_drops_secondaries_below_sixty() {
    let input = status_input("anthropic/claude-sonnet-4-6");
    for width in [40u16, 59, 60, 80, 120, 200] {
        let line = text(&layout::status_line(&input, width, theme()));
        assert!(measure(&line) <= usize::from(width), "{width}: {line:?}");
    }
    let short = status_input("sonnet");
    let narrow = fitted_segments(&short, 59, theme());
    assert!(narrow.iter().all(|segment| segment.kind.is_primary()));
    let wide = fitted_segments(&short, 60, theme());
    assert!(wide.iter().any(|segment| !segment.kind.is_primary()));
    let line = text(&layout::status_line(&input, 40, theme()));
    assert!(line.contains("claude-sonnet") && !line.contains("$1.84"));
    let line = text(&layout::status_line(&input, 200, theme()));
    for fact in ["claude-sonnet-4-6", "/tmp/app", "1 waiting", "$1.84"] {
        assert!(line.contains(fact), "{fact}: {line}");
    }
}

#[test]
fn the_new_output_marker_shows_while_the_view_is_not_caught_up() {
    let theme = theme();
    let marker = |attention: bool, focused: bool| {
        let mut input = status_input("sonnet");
        input.attention = attention;
        input.focused = focused;
        text(&layout::status_line(&input, 160, theme))
    };
    assert!(marker(true, true).contains("new output"));
    assert!(marker(true, false).contains("new output"));
    assert!(!marker(false, true).contains("new output"));
    assert!(!marker(false, false).contains("new output"));
}

#[test]
fn notices_and_connection_states_use_their_roles() {
    let theme = theme();
    for (notice, role) in [
        (Notice::info("next session"), TextRole::Info),
        (Notice::error("unreachable"), TextRole::FeedbackError),
    ] {
        let spans = layout::border_notice(&notice, 40, theme).map(|line| line.spans);
        assert!(
            spans
                .unwrap_or_default()
                .iter()
                .any(|span| span.content == notice.text && span.style == theme.style(role))
        );
    }

    use plasma_tui_core::ConnectionStatus;
    let roles = |connection| {
        let mut input = status_input("sonnet");
        input.connection = Some(connection);
        fitted_segments(&input, 160, theme)
            .into_iter()
            .flat_map(|segment| segment.parts)
            .map(|part| (part.text, part.role))
            .collect::<Vec<_>>()
    };
    for (status, label, role) in [
        (
            ConnectionStatus::Disconnected,
            "offline",
            TextRole::FeedbackError,
        ),
        (
            ConnectionStatus::Reconnecting,
            "reconnecting",
            TextRole::FeedbackWarning,
        ),
        (
            ConnectionStatus::Connecting,
            "connecting",
            TextRole::Waiting,
        ),
    ] {
        assert!(
            roles(status).contains(&(label.to_string(), role)),
            "{label}"
        );
    }
    assert!(
        !roles(ConnectionStatus::Connected)
            .iter()
            .any(|(text, _)| text == "offline")
    );
}

fn composer_screen(width: u16, draft: &str, notice: Option<&Notice>) -> Screen {
    let input = status_input("deepseek-v3");
    Screen {
        tail: (0..30)
            .map(|index| Line::from(format!("transcript row {index}")))
            .collect(),
        rule: Some(layout::rule_line(width, theme())),
        prompt: layout::prompt_lines(draft, width - layout::COMPOSER_INSET, theme()),
        status: layout::status_line(&input, width, theme()),
        notice: notice.and_then(|notice| layout::border_notice(notice, width - 4, theme())),
        ..Screen::default()
    }
}

fn draw(
    screen: &Screen,
    width: u16,
    height: u16,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    draw_viewport(screen, width, height, Viewport::Fullscreen, theme())
}

fn draw_viewport(
    screen: &Screen,
    width: u16,
    height: u16,
    viewport: Viewport,
    theme: Theme,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut terminal = Terminal::with_options(
        TestBackend::new(width, height),
        TerminalOptions { viewport },
    )?;
    let mut area = Rect::default();
    terminal.draw(|frame| {
        area = frame.area();
        render_screen(frame, screen, theme);
    })?;
    let buf = terminal.backend().buffer();
    Ok((area.y..area.bottom())
        .map(|y| {
            (0..width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect())
}

#[test]
fn narrow_inline_footer_shares_one_row_between_session_and_device() -> Test {
    let width = 48;
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph, true);
            let mut input = status_input("provider/sonnet");
            input.context = Some(plasma_tui_core::ContextUsage {
                used: 2500,
                window: Some(10_000),
                free: None,
            });
            input.system_stats = Some(plasma_tui_core::SystemStats {
                cpu_percent: Some(18),
                memory_percent: Some(59),
                disk_available: Some(31 * 1024 * 1024 * 1024),
            });
            let draw_status = |input: &StatusInput<'_>, width| {
                let screen = Screen {
                    prompt: vec![Line::from("draft")],
                    status: layout::status_line(input, width, theme),
                    ..Screen::default()
                };
                draw_viewport(
                    &screen,
                    width,
                    24,
                    Viewport::Inline(inline_height(24)),
                    theme,
                )
            };
            let rows = draw_status(&input, width)?;
            let footer = &rows[rows.len() - 1];
            for label in ["sonnet", "ctx 25%", "1 waiting", "CPU 18%", "RAM 59%"] {
                assert!(footer.contains(label), "{footer:?}");
                assert!(
                    rows[..rows.len() - 1]
                        .iter()
                        .all(|row| !row.contains(label))
                );
            }
            for label in ["provider/", "/tmp/app", "$1.84", "31G free"] {
                assert!(!footer.contains(label), "{footer:?}");
            }
            let rows = draw_status(&input, 59)?;
            assert!(rows.last().is_some_and(|row| row.ends_with("31G free")));

            input.connection = Some(plasma_tui_core::ConnectionStatus::Disconnected);
            let rows = draw_status(&input, 39)?;
            let footer = &rows[rows.len() - 1];
            for label in ["sonnet", "ctx 25%", "1 waiting", "offline"] {
                assert!(footer.contains(label), "{footer:?}");
            }
            assert!(!footer.contains("CPU"), "{footer:?}");

            input.system_stats = Some(plasma_tui_core::SystemStats {
                cpu_percent: None,
                memory_percent: Some(0),
                disk_available: None,
            });
            let rows = draw_status(&input, width)?;
            let footer = &rows[rows.len() - 1];
            assert!(footer.contains("RAM 0%"), "{footer:?}");
            assert!(
                !footer.contains("CPU") && !footer.contains('?'),
                "{footer:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn live_phases_stay_above_the_inline_composer_in_every_theme() -> Test {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph, true);
            for (phase, parts) in [
                ("thinking", vec![common::reasoning("hmm", 1001.0, 1002.0)]),
                ("writing", vec![common::text("answer")]),
                (
                    "working",
                    vec![common::tool_running(
                        "tool",
                        "shell",
                        serde_json::json!({}),
                        1001.0,
                    )],
                ),
            ] {
                let mut state = common::ready();
                common::load(
                    &mut state,
                    vec![
                        common::user("msg_u", "question", 1000.0),
                        common::assistant("msg_a", 1001.0, 1002.0, parts),
                    ],
                );
                state.sessions.set_status("ses_1", SessionStatus::Running);
                for height in [8, 9, 10, 21, 24, 27, 30] {
                    let inline = inline_height(height);
                    for (prompt, agents, request) in [(1, 0, 0), (1, 20, 20), (30, 20, 20)] {
                        let screen = Screen {
                            tail: vec![Line::from("latest transcript")],
                            live: agents::working(&state, 5000.0, "esc", 80, theme),
                            prompt: vec![Line::from("draft"); prompt],
                            agents: vec![Line::from("agent"); agents],
                            request: vec![Line::from("request"); request],
                            status: Line::from("footer"),
                            ..Screen::default()
                        };
                        assert!(screen.live.is_some());
                        let rows =
                            draw_viewport(&screen, 80, height, Viewport::Inline(inline), theme)?;
                        assert_eq!(rows.len(), usize::from(inline));
                        let live = rows
                            .iter()
                            .position(|row| row.contains(phase))
                            .ok_or("missing live phase")?;
                        let prompt = rows
                            .iter()
                            .position(|row| row.contains("draft"))
                            .ok_or("missing draft")?;
                        assert!(live < prompt, "{rows:?}");
                        assert!(
                            rows[..live].iter().any(|row| row == "latest transcript"),
                            "{rows:?}"
                        );
                        if inline >= 7 {
                            assert_eq!(rows[live - 1], "", "{rows:?}");
                        }
                        assert_eq!(rows.last().map(String::as_str), Some("footer"));
                    }
                }
            }
            let state = common::ready();
            let screen = Screen {
                tail: vec![Line::from("latest transcript"); 30],
                live: agents::working(&state, 5000.0, "esc", 80, theme),
                prompt: vec![Line::from("draft")],
                ..Screen::default()
            };
            assert!(screen.live.is_none());
            let rows = draw_viewport(&screen, 80, 24, Viewport::Inline(inline_height(24)), theme)?;
            let transcript = rows
                .iter()
                .rposition(|row| row == "latest transcript")
                .ok_or("missing transcript")?;
            let prompt = rows
                .iter()
                .position(|row| row.contains("draft"))
                .ok_or("missing draft")?;
            assert_eq!(
                transcript + 2 + usize::from(layout::TAIL_GAP),
                prompt,
                "idle has the gap and the top border between them: {rows:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn tiny_screens_render_with_clipped_prompt_agents_and_requests() -> Test {
    let screen = Screen {
        tail: vec![Line::from("transcript")],
        live: Some(Line::from("thinking")),
        prompt: vec![Line::from("draft"); 30],
        agents: vec![Line::from("agent"); 20],
        request: vec![Line::from("request"); 20],
        status: Line::from("footer"),
        ..Screen::default()
    };
    for width in [0, 1, 4, 12, 80] {
        for height in 0..=12 {
            let rows = draw(&screen, width, height)?;
            assert_eq!(rows.len(), usize::from(height));
            assert!(rows.iter().all(|row| measure(row) <= usize::from(width)));
            if width == 80 && height > 0 {
                assert_eq!(rows.last().map(String::as_str), Some("footer"));
            }
        }
    }
    Ok(())
}

#[test]
fn notices_sit_in_the_composer_borders_without_taking_rows() -> Test {
    let copied = Notice::info("copied");
    let retrying = Notice::error("retrying in 4s · attempt 2 of 8: unavailable\n多行");
    for viewport in [Viewport::Inline(8), Viewport::Fullscreen] {
        for (width, retry_suffix) in [
            (80, " retrying in 4s · attempt 2 of 8: unav→ ╮"),
            (24, " retrying → ╮"),
        ] {
            let plain = draw_viewport(
                &composer_screen(width, "draft", None),
                width,
                24,
                viewport.clone(),
                theme(),
            )?;
            let mut screen = composer_screen(width, "draft", Some(&copied));
            screen.retry = layout::border_notice(&retrying, (width - 4) / 2, theme());
            let rows = draw_viewport(&screen, width, 24, viewport.clone(), theme())?;
            let last = rows.len() - 1;
            assert_eq!(rows.len(), plain.len());
            assert_eq!(rows[..last - 3], plain[..last - 3], "{rows:#?}");
            assert_eq!(rows[last], plain[last]);
            assert_eq!(rows[last - 2], plain[last - 2]);
            assert!(rows[last - 2].contains("› draft"), "{rows:#?}");
            let top = &rows[last - 3];
            assert!(top.starts_with('╭') && top.ends_with(retry_suffix), "{top}");
            let bottom = &rows[last - 1];
            assert!(
                bottom.starts_with('╰') && bottom.ends_with("─ copied ╯"),
                "{bottom}"
            );
            for row in [top, bottom] {
                assert_eq!(measure(row), usize::from(width));
            }
            assert_eq!(plain[last - 3], rule_text(width, '╭', '╮'));
            assert_eq!(plain[last - 1], rule_text(width, '╰', '╯'));
        }
    }
    Ok(())
}

fn rule_text(width: u16, left: char, right: char) -> String {
    format!("{left}{}{right}", "─".repeat(usize::from(width) - 2))
}

#[test]
fn the_thinking_strip_has_a_blank_row_after_transcript_and_requests() -> Test {
    for request in [Vec::new(), vec![Line::from("permission requested")]] {
        let mut screen = composer_screen(80, "", None);
        screen.request = request;
        screen.live = Some(Line::from("thinking"));
        let rows = draw(&screen, 80, 24)?;
        let live = rows
            .iter()
            .position(|row| row == "thinking")
            .ok_or("live")?;
        assert!(rows[live - 1].is_empty(), "{rows:#?}");
        if screen.request.is_empty() {
            assert!(rows[live - 2].is_empty(), "{rows:#?}");
            assert_eq!(rows[live - 3], "transcript row 29");
        } else {
            assert_eq!(rows[live - 2], "permission requested");
            assert!(rows[live - 3].is_empty() && rows[live - 4].is_empty());
            assert_eq!(rows[live - 5], "transcript row 29");
        }
    }
    Ok(())
}

#[test]
fn a_long_draft_wraps_inside_the_box() -> Test {
    let draft = "word ".repeat(30);
    let screen = composer_screen(60, draft.trim_end(), None);
    assert!(screen.prompt.len() > 1);
    let rows = draw(&screen, 60, 24)?;
    let inside: Vec<&String> = rows.iter().filter(|row| row.starts_with('│')).collect();
    assert_eq!(inside.len(), screen.prompt.len());
    assert!(
        inside
            .iter()
            .all(|row| row.ends_with('│') && measure(row) == 60)
    );
    Ok(())
}

#[test]
fn a_popup_sits_above_the_prompt_and_live_agents_stay_below_it() -> Test {
    let mut screen = composer_screen(80, "/co", None);
    screen.popup = vec![Line::from("/compact"), Line::from("/review")];
    screen.agents = vec![
        Line::from("⠋ web-researcher · 12s"),
        Line::from("⠋ explore · 3s"),
    ];
    let rows = draw(&screen, 80, 24)?;
    let popup = rows
        .iter()
        .position(|row| row == "/compact")
        .ok_or("popup")?;
    let prompt = rows
        .iter()
        .position(|row| row.contains('›'))
        .ok_or("prompt")?;
    assert!(popup < prompt);
    let bottom = rows
        .iter()
        .position(|row| row.starts_with('╰'))
        .ok_or("box")?;
    assert!(rows[bottom + 1].contains("web-researcher"));
    assert!(rows[bottom + 2].contains("explore"));
    assert_eq!(bottom + 4, rows.len(), "the status row stays last");
    Ok(())
}

#[test]
fn a_dialog_opens_in_the_composer_box_and_keeps_its_hint_when_clipped() -> Test {
    let view = OverlayView {
        title: "agents".to_string(),
        lines: (0..40)
            .map(|index| Line::from(format!("row {index}")))
            .collect(),
        footer: Some(Line::from("enter open · esc back")),
    };
    let screen = Screen {
        tail: vec![Line::from("tail")],
        rule: Some(layout::titled_rule("agents", 60, theme())),
        prompt: plasma_tui::runtime::dialog_contents(&view, Some("ex"), 10, theme()),
        status: layout::status_line(&status_input("sonnet"), 60, theme()),
        ..Screen::default()
    };
    let rows = draw(&screen, 60, 16)?;
    let top = rows
        .iter()
        .position(|row| row.starts_with("╭─ agents ─"))
        .ok_or(format!("{rows:#?}"))?;
    assert!(rows[top + 1].starts_with("│ › ex"));
    assert!(rows.iter().any(|row| row.contains("row 0")));
    assert!(!rows.iter().any(|row| row.contains("row 39")));
    assert!(rows.iter().any(|row| row.contains("enter open · esc back")));
    assert!(rows.last().is_some_and(|row| row.contains("sonnet")));
    Ok(())
}

#[test]
fn a_titled_rule_spans_the_full_width_like_the_plain_rule() {
    for width in [20u16, 60, 80] {
        assert_eq!(
            measure(&text(&layout::titled_rule("agents", width, theme()))),
            usize::from(width)
        );
    }
}

#[test]
fn durations_and_counts_carry_instead_of_showing_sixty_or_a_thousand() {
    assert_eq!(layout::duration(119_600.0), "2m00s");
    assert_eq!(layout::duration(3_599_700.0), "1h00m");
    assert_eq!(layout::duration(59_600.0), "1m00s");
    assert_eq!(layout::compact(999_950), "1M");
    assert_eq!(layout::compact(999_949), "999.9k");
}

#[test]
fn retry_feedback_hugs_the_right_corner_without_moving_the_latest_link() {
    let notice = Notice::error("retrying: provider rate limited");
    let width = 100;
    let painted = text(&layout::retry_rule(&notice, Some(4), width, theme()));
    let plain = text(&layout::latest_rule(4, width, theme()));
    assert!(painted.contains("latest"));
    assert_eq!(painted.find("latest"), plain.find("latest"));
    assert!(painted.ends_with(&format!("{} {}", notice.text, theme().corners()[1])));
    assert_eq!(measure(&painted), usize::from(width));
    for width in 0..40 {
        let narrow = text(&layout::retry_rule(&notice, None, width, theme()));
        assert!(measure(&narrow) <= usize::from(width.max(1)));
    }
}
