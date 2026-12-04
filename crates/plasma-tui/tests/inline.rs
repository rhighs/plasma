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
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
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
        "inline startup leaves the mouse to the terminal"
    );
    assert!(!startup.contains("\x1b[3J"));
    assert!(!restore.contains("\x1b[3J"));
    assert!(!startup.contains(terminal::TITLE_PUSH));

    let legacy = terminal::Setup::new(false).with_title(true);
    assert!(!legacy.startup().contains(terminal::KEYBOARD_ON));
    assert!(legacy.startup().contains(terminal::TITLE_PUSH));
    assert!(legacy.restore().contains(terminal::TITLE_POP));

    let full = legacy.with_fullscreen(true);
    assert!(full.startup().starts_with(terminal::ALT_SCREEN_ON));
    assert!(
        !full.startup().contains("?1000h"),
        "fullscreen startup leaves the mouse to the terminal"
    );
    assert!(full.restore().ends_with(terminal::ALT_SCREEN_OFF));
    assert!(!full.restore().contains("?1000l"));

    let clear = terminal::CLEAR_ALL;
    assert!(clear.find("\x1b[2J") < clear.find("\x1b[3J"));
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
fn the_agents_panel_uses_its_requested_rows_when_the_terminal_has_room() {
    let view = viewport_layout(Rect::new(0, 0, 80, 40), 1, 0, false, 20);
    assert_eq!(view.agents.height, 20);
}

#[test]
fn the_viewport_is_bounded_and_its_stack_never_overlaps() {
    assert_eq!(inline_height(8), 6);
    assert_eq!(inline_height(100), 22);
    let area = Rect::new(0, 0, 80, 24);
    let v = viewport_layout(area, 1, 3, true, 2);
    assert_eq!(v.status, Rect::new(0, 23, 80, 1));
    assert_eq!(v.agents, Rect::new(0, 21, 80, 2));
    assert_eq!(v.tail, Rect::new(0, 0, 80, 12));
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
        waiting: 1,
        questions: 0,
        subagents: 0,
        bg_shells: 0,
        connection: None,
        attention: false,
        focused: true,
        expanded: false,
        system_stats: None,
        resources: None,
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
fn narrow_inline_footer_keeps_primary_and_context_segments_on_one_row() -> Test {
    let width = 48;
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let mut input = status_input("provider/sonnet");
            input.context = Some(plasma_tui_core::ContextUsage {
                used: 2500,
                window: Some(10_000),
                free: None,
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
            for label in ["sonnet", "ctx 25%", "1 waiting"] {
                assert!(footer.contains(label), "{footer:?}");
                assert!(
                    rows[..rows.len() - 1]
                        .iter()
                        .all(|row| !row.contains(label))
                );
            }
            for label in ["provider/", "/tmp/app", "$1.84"] {
                assert!(!footer.contains(label), "{footer:?}");
            }

            input.connection = Some(plasma_tui_core::ConnectionStatus::Disconnected);
            let rows = draw_status(&input, 39)?;
            let footer = &rows[rows.len() - 1];
            for label in ["sonnet", "ctx 25%", "1 waiting", "offline"] {
                assert!(footer.contains(label), "{footer:?}");
            }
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
            let theme = Theme::new(color, glyph);
            for (activity_words, parts) in [
                ("", vec![common::reasoning("hmm", 1001.0, 1002.0)]),
                ("writing the answer", vec![common::text("answer")]),
                (
                    "running shell checks",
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
                if !activity_words.is_empty() {
                    state
                        .activity
                        .insert("ses_1".to_string(), activity_words.to_string());
                }
                let expected = if activity_words.is_empty() {
                    "esc interrupt"
                } else {
                    activity_words
                };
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
                            .position(|row| row.contains(expected))
                            .ok_or("missing live strip")?;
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
            assert_eq!(rows[live - 2], "transcript row 29");
        } else {
            assert_eq!(rows[live - 2], "permission requested");
            assert!(rows[live - 3].is_empty());
            assert_eq!(rows[live - 4], "transcript row 29");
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
fn a_popup_sits_above_the_prompt_and_live_agents_sit_below_the_box() -> Test {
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
fn agents_panel_and_working_preserve_rails_and_hints_at_40_and_160_cols() -> Test {
    use plasma_protocol::TaskStatus;
    use plasma_tui::agents::{AgentPanel, AgentRow};

    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let t = Theme::new(ColorTier::TrueColor, glyphs);
        let mut state = common::ready();
        state.sessions.set_status("ses_1", SessionStatus::Running);
        state
            .activity
            .insert("ses_1".into(), "scanning transcript rails".into());

        let panel = AgentPanel {
            agents: vec![
                AgentRow {
                    kind: agents::RowKind::Agent,
                    name: "lead".into(),
                    resumed: false,
                    title: String::new(),
                    model: Some("anthropic/claude-opus-4-6#high".into()),
                    status: TaskStatus::Running,
                    started: Some(1_000.0),
                    completed: None,
                    input: Some(12_000),
                    output: Some(3_000),
                    activity: Some("reviewing".into()),
                    retry: None,
                    last_progress: None,
                    session_id: Some("ses_1".into()),
                    task_id: None,
                    log: None,
                    branch: String::new(),
                    current: true,
                },
                AgentRow {
                    kind: agents::RowKind::Agent,
                    name: "explore".into(),
                    resumed: false,
                    title: "audit rails".into(),
                    model: Some("anthropic/claude-sonnet-4-5".into()),
                    status: TaskStatus::Running,
                    started: Some(1_500.0),
                    completed: None,
                    input: Some(4_000),
                    output: Some(900),
                    activity: Some("grep".into()),
                    retry: None,
                    last_progress: None,
                    session_id: Some("ses_child".into()),
                    task_id: Some("tsk_1".into()),
                    log: None,
                    branch: "└─ ".into(),
                    current: false,
                },
            ],
        };

        for width in [40u16, 160u16] {
            let work = agents::working(&state, 2_000.0, "esc", width, t).ok_or("working line")?;
            let work_text = text(&work);
            assert!(
                measure(&work_text) <= usize::from(width),
                "w={width} working overflow: {work_text:?}"
            );
            assert!(
                work_text.starts_with(&format!(" {} ", agents::spinner(2_000.0, t))),
                "w={width} working spinner at col 1 and text at col 3: {work_text:?}"
            );

            let unfocused = agents::panel_lines(&panel, None, None, 10, 2_000.0, width, t);
            let unfocused_rows: Vec<String> = unfocused.iter().map(text).collect();
            for row in &unfocused_rows {
                assert!(
                    measure(row) <= usize::from(width),
                    "w={width} unfocused row overflow: {row:?}"
                );
            }
            assert!(
                unfocused_rows[0].starts_with(&format!("{} ", t.arrow())),
                "w={width} current marker at col 0: {:?}",
                unfocused_rows[0]
            );
            assert!(
                unfocused_rows[2].contains("select"),
                "w={width} unfocused panel keeps select hint: {:?}",
                unfocused_rows[2]
            );

            let focused = agents::panel_lines(&panel, Some(1), None, 10, 2_000.0, width, t);
            let focused_rows: Vec<String> = focused.iter().map(text).collect();
            for row in &focused_rows {
                assert!(
                    measure(row) <= usize::from(width),
                    "w={width} focused row overflow: {row:?}"
                );
            }
            assert!(
                focused_rows[0].starts_with("  "),
                "w={width} unfocused current row drops duplicate arrow: {:?}",
                focused_rows[0]
            );
            assert!(
                focused_rows[1].starts_with(&format!("{} ", t.arrow())),
                "w={width} focused marker at col 0 uses single arrow: {:?}",
                focused_rows[1]
            );
            assert!(
                focused_rows[2].contains("esc back") && focused_rows[2].contains("enter open"),
                "w={width} focused panel keeps navigation hints: {:?}",
                focused_rows[2]
            );
        }

        let many = AgentPanel {
            agents: (0..12)
                .map(|i| AgentRow {
                    kind: agents::RowKind::Agent,
                    name: format!("agent\t{i}"),
                    resumed: false,
                    title: format!("task\t{i}"),
                    model: Some(format!("anthropic/claude\t{i}")),
                    status: TaskStatus::Running,
                    started: Some(1_000.0 + f64::from(i)),
                    completed: None,
                    input: Some(1_000),
                    output: Some(500),
                    activity: Some("grep\tsrc".into()),
                    retry: None,
                    last_progress: None,
                    session_id: Some(format!("ses_{i}")),
                    task_id: Some(format!("tsk_{i}")),
                    log: None,
                    branch: if i == 0 {
                        String::new()
                    } else {
                        "└─\t".into()
                    },
                    current: i == 0,
                })
                .collect(),
        };
        let mut tabbed_state = common::ready();
        tabbed_state
            .sessions
            .set_status("ses_1", SessionStatus::Running);
        tabbed_state
            .activity
            .insert("ses_1".into(), "scanning\trail\tinputs".into());
        for width in [39u16, 40u16] {
            let work =
                agents::working(&tabbed_state, 2_000.0, "esc", width, t).ok_or("tabbed working")?;
            let work_text = text(&work);
            assert!(
                measure(&work_text) <= usize::from(width),
                "w={width} tabbed working overflow: {work_text:?}"
            );
            assert!(
                !work_text.contains('\t'),
                "w={width} working leaked raw tab: {work_text:?}"
            );

            let focused = agents::panel_lines(&many, Some(1), None, 10, 2_000.0, width, t);
            let rows: Vec<String> = focused.iter().map(text).collect();
            for row in &rows {
                assert!(
                    measure(row) <= usize::from(width),
                    "w={width} 12-agent row overflow: {row:?}"
                );
                assert!(
                    !row.contains('\t'),
                    "w={width} 12-agent row leaked raw tab: {row:?}"
                );
            }
            let summary = rows
                .iter()
                .find(|r| r.contains("esc back"))
                .ok_or("summary hint line missing esc back")?;
            let move_hint = format!("{}{} move", t.up(), t.down());
            for expected in ["+3 more", move_hint.as_str(), "enter open", "esc back"] {
                assert!(
                    summary.contains(expected),
                    "w={width} {glyphs:?} missing {expected:?} in {summary:?}"
                );
            }
        }
    }

    let t = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut nl_state = common::ready();
    nl_state
        .sessions
        .set_status("ses_1", SessionStatus::Running);
    nl_state
        .activity
        .insert("ses_1".into(), "checking\nauth\r\nlogic\tnow".into());
    let work = agents::working(&nl_state, 2_000.0, "esc", 100, t).ok_or("nl working")?;
    let work_text = text(&work);
    assert!(
        work_text.contains("checking auth logic now"),
        "working strip joined words across newline/tab: {work_text:?}"
    );
    assert!(!work_text.contains('\t') && !work_text.contains('\n'));

    let nl_panel = AgentPanel {
        agents: vec![AgentRow {
            kind: agents::RowKind::Agent,
            name: "worker\none\ttwo".into(),
            resumed: false,
            title: "audit\ncode\tbase".into(),
            model: Some("anthropic/claude\nsonnet\t4.5".into()),
            status: TaskStatus::Running,
            started: Some(1_000.0),
            completed: None,
            input: Some(1_000),
            output: Some(500),
            activity: Some("grep\npattern\tsrc".into()),
            retry: None,
            last_progress: None,
            session_id: Some("ses_nl".into()),
            task_id: Some("tsk_nl".into()),
            log: None,
            branch: String::new(),
            current: false,
        }],
    };
    let nl_rows: Vec<String> = agents::panel_lines(&nl_panel, None, None, 10, 2_000.0, 120, t)
        .iter()
        .map(text)
        .collect();
    assert!(
        nl_rows[0].contains("worker one two"),
        "agent name joined words: {:?}",
        nl_rows[0]
    );
    assert!(
        nl_rows[0].contains("claude sonnet 4.5"),
        "agent model joined words: {:?}",
        nl_rows[0]
    );
    assert!(
        nl_rows[0].contains("audit code base"),
        "agent title joined words: {:?}",
        nl_rows[0]
    );
    assert!(
        nl_rows[0].contains("grep pattern src"),
        "agent activity joined words: {:?}",
        nl_rows[0]
    );
    assert!(!nl_rows[0].contains('\t') && !nl_rows[0].contains('\n'));
    Ok(())
}

#[test]
fn inline_compact_stacks_quiet_calls_tightly_and_preserves_diffs_errors_and_user_shells() -> Test {
    use plasma_protocol::{AssistantPart, MessageTime, ToolContent, ToolState};
    use plasma_tui::transcript::{self, Renderer};
    use serde_json::json;

    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let t = Theme::new(ColorTier::TrueColor, glyphs);
        let mut state = common::ready();
        let edit_part = AssistantPart::Tool {
            id: "edit_1".into(),
            name: "edit".into(),
            executed: Some(true),
            state: Box::new(ToolState::Completed {
                input: json!({"path": "src/lib.rs"}),
                content: vec![ToolContent::Text { text: "ok".into() }],
                metadata: Some(json!({
                    "files": [{
                        "file": "src/lib.rs",
                        "status": "modified",
                        "additions": 1,
                        "deletions": 1,
                        "patch": "@@ -1,1 +1,1 @@\n-before();\n+after();\n"
                    }]
                })),
            }),
            time: MessageTime {
                created: 1_500.0,
                completed: Some(1_550.0),
            },
        };
        let failed_shell = common::tool_with_facts(
            "fail_1",
            "shell",
            json!({"command": "false"}),
            false,
            "failed output\nExit code: 2",
            json!({"exit": 2}),
        );
        common::load(
            &mut state,
            vec![common::assistant(
                "a1",
                1_000.0,
                2_000.0,
                vec![
                    common::tool_completed(
                        "q1",
                        "read",
                        json!({"path": "a.rs"}),
                        "body",
                        1_000.0,
                        1_010.0,
                    ),
                    common::tool_completed(
                        "q2",
                        "grep",
                        json!({"pattern": "foo"}),
                        "a.rs:1",
                        1_010.0,
                        1_020.0,
                    ),
                    common::tool_completed(
                        "q3",
                        "glob",
                        json!({"pattern": "*.rs"}),
                        "a.rs",
                        1_020.0,
                        1_030.0,
                    ),
                    common::tool_completed(
                        "q4",
                        "list",
                        json!({"path": "src"}),
                        "src/lib.rs",
                        1_030.0,
                        1_040.0,
                    ),
                    common::tool_completed(
                        "q5",
                        "web_search",
                        json!({"query": "rust"}),
                        "hit",
                        1_040.0,
                        1_050.0,
                    ),
                    common::tool_completed(
                        "q6",
                        "web_fetch",
                        json!({"url": "https://x.test"}),
                        "page",
                        1_050.0,
                        1_060.0,
                    ),
                    common::tool_completed(
                        "q7",
                        "shell",
                        json!({"command": "pwd"}),
                        "/tmp",
                        1_060.0,
                        1_070.0,
                    ),
                    common::tool_completed(
                        "q8",
                        "mcp__docs__get",
                        json!({"id": "1"}),
                        "doc",
                        1_070.0,
                        1_080.0,
                    ),
                    common::tool_completed(
                        "shell_user",
                        "shell",
                        json!({"command": "echo hi"}),
                        "user stdout",
                        1_200.0,
                        1_250.0,
                    ),
                    edit_part,
                    failed_shell,
                ],
            )],
        );

        let blocks = state.blocks();
        let mut renderer = Renderer::new(t);
        renderer.set_compact(true);
        let plan = renderer.plan(&blocks, &[], false, 2_500.0, 80);
        let tail = transcript::tail_lines(&plan);
        let tail_text: Vec<String> = tail.iter().map(text).collect();

        assert!(
            !tail_text.iter().any(|l| l.contains(t.chevron(false))),
            "{tail_text:#?}"
        );
        for i in 0..5 {
            assert!(
                !tail_text[i].is_empty(),
                "row {i} must stack tightly: {tail_text:#?}"
            );
        }
        assert!(
            tail_text.iter().any(|l| l.contains("user stdout")),
            "{tail_text:#?}"
        );
        assert!(
            tail_text.iter().any(|l| l.contains("- before();")),
            "{tail_text:#?}"
        );
        assert!(
            tail_text.iter().any(|l| l.contains("+ after();")),
            "{tail_text:#?}"
        );
        assert!(
            tail_text.iter().any(|l| l.contains("exit 2")),
            "{tail_text:#?}"
        );

        let screen = Screen {
            tail,
            prompt: vec![Line::from(" > ")],
            ..Screen::default()
        };
        let drawn = draw_viewport(
            &screen,
            80,
            inline_height(24),
            Viewport::Inline(inline_height(24)),
            t,
        )?;
        for row in &drawn {
            assert!(measure(row) <= 80, "{glyphs:?} inline overflow: {row:?}");
        }

        let mut open_renderer = Renderer::new(t);
        open_renderer.set_compact(true);
        open_renderer.set_expand_all(true);
        let open_plan = open_renderer.plan(&blocks, &[], false, 2_500.0, 80);
        let open_text: Vec<String> = transcript::tail_lines(&open_plan)
            .iter()
            .map(text)
            .collect();
        assert!(
            open_text.iter().any(|l| l.contains("a.rs:1")),
            "{open_text:#?}"
        );
    }
    Ok(())
}

#[test]
fn working_strip_spinner_and_shimmer_sweep_plasma_hues_and_stay_bold_mono_without_color() -> Test {
    use plasma_tui_core::{Msg, update};
    use ratatui::style::Modifier;
    use serde_json::json;
    use std::collections::BTreeMap;

    let epoch_now = 1_795_800_000_000.0_f64;

    for (color, light) in [
        (ColorTier::TrueColor, false),
        (ColorTier::TrueColor, true),
        (ColorTier::Ansi256, false),
        (ColorTier::Ansi16, false),
        (ColorTier::Ansi16, true),
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let bg = if light { "light" } else { "dark" };
            let gl = match glyphs {
                GlyphTier::Blocks => "blocks",
                GlyphTier::Ascii => "ascii",
            };
            let t = Theme::detect(|k| match k {
                "PLASMA_BACKGROUND" => Some(bg.to_owned()),
                "PLASMA_GLYPHS" => Some(gl.to_owned()),
                _ => None,
            })
            .with_color_tier(color);
            let mut state = common::ready();
            state.sessions.set_status("ses_1", SessionStatus::Running);
            state
                .activity
                .insert("ses_1".into(), "scanning transcript rails".into());

            let mut spinner_colors = Vec::new();
            for delta in [0.0, 935.0, 1_870.0] {
                let now = epoch_now + delta;
                let line =
                    agents::working(&state, now, "esc", 100, t).ok_or("expected working line")?;
                let spinner_span = &line.spans[0];
                assert_eq!(
                    spinner_span.content.as_ref(),
                    format!(" {} ", t.spinner(now))
                );
                let spin_fg = spinner_span.style.fg.ok_or("spinner must carry fg color")?;
                assert_eq!(spinner_span.style.bg, None);
                spinner_colors.push(spin_fg);
            }
            assert_ne!(
                spinner_colors[0], spinner_colors[1],
                "{color:?} light={light} {glyphs:?} spinner froze at epoch: {spinner_colors:?}"
            );
            assert_ne!(
                spinner_colors[1], spinner_colors[2],
                "{color:?} light={light} {glyphs:?} spinner froze at epoch: {spinner_colors:?}"
            );
            assert_ne!(
                spinner_colors[0], spinner_colors[2],
                "{color:?} light={light} {glyphs:?} spinner froze at epoch: {spinner_colors:?}"
            );

            let mut lead_colors = Vec::new();
            for delta in [0.0, 1_815.0] {
                let now = epoch_now + delta;
                let line =
                    agents::working(&state, now, "esc", 100, t).ok_or("expected working line")?;
                let bold_spans: Vec<_> = line
                    .spans
                    .iter()
                    .skip(1)
                    .filter(|s| s.style.add_modifier.contains(Modifier::BOLD))
                    .collect();
                assert!(
                    !bold_spans.is_empty(),
                    "{color:?} {glyphs:?}: {:?}",
                    line.spans
                );
                for s in &bold_spans {
                    assert!(s.style.fg.is_some(), "bold shimmer span missing fg: {s:?}");
                    assert_eq!(s.style.bg, None);
                }
                lead_colors.push(bold_spans[0].style.fg);
            }
            assert_ne!(
                lead_colors[0], lead_colors[1],
                "{color:?} light={light} {glyphs:?} shimmer froze at epoch: {lead_colors:?}"
            );
        }
    }

    let no_color_env: BTreeMap<String, String> = [
        ("NO_COLOR".to_string(), "1".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ]
    .into_iter()
    .collect();
    let detected_no_color = Theme::detect(|k| no_color_env.get(k).cloned());
    assert_eq!(detected_no_color.color_tier(), ColorTier::Mono);

    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        for t in [
            Theme::new(ColorTier::Mono, glyphs),
            Theme::new(detected_no_color.color_tier(), glyphs),
        ] {
            let mut state = common::ready();
            state.sessions.set_status("ses_1", SessionStatus::Running);
            state
                .activity
                .insert("ses_1".into(), "scanning transcript rails".into());

            let bold_positions = |now: f64| -> Result<Vec<usize>, Box<dyn std::error::Error>> {
                let line = agents::working(&state, now, "esc", 100, t)
                    .ok_or("expected mono working line")?;
                for span in &line.spans {
                    assert_eq!(span.style.fg, None, "mono leaks fg: {span:?}");
                    assert_eq!(span.style.bg, None, "mono leaks bg: {span:?}");
                }
                assert!(
                    line.spans[0].style.add_modifier.contains(Modifier::BOLD),
                    "mono spinner must be bold: {:?}",
                    line.spans[0]
                );
                let mut offset = 0usize;
                let mut bold = Vec::new();
                for span in line.spans.iter().skip(1) {
                    if span.style.add_modifier.contains(Modifier::BOLD) {
                        bold.push(offset);
                    }
                    offset += span.content.chars().count();
                }
                assert!(!bold.is_empty(), "mono shimmer must bold lead spans");
                Ok(bold)
            };
            let pos_a = bold_positions(epoch_now)?;
            let pos_b = bold_positions(epoch_now + 110.0)?;
            assert_ne!(pos_a, pos_b, "mono shimmer band did not advance");
        }
    }

    let mut waiting_state = common::ready();
    update(
        &mut waiting_state,
        Msg::Event(Box::new(common::event(
            "retry",
            "session.status",
            epoch_now,
            json!({
                "sessionID": "ses_1",
                "status": {
                    "type": "retry",
                    "attempt": 1,
                    "of": 3,
                    "message": "rate limited",
                    "wait": 2000
                }
            }),
        ))),
    );
    let tc = theme();
    let waiting_line = agents::working(&waiting_state, epoch_now + 100.0, "esc", 100, tc)
        .ok_or("expected waiting line")?;
    assert_eq!(waiting_line.spans[0].style, tc.style(TextRole::Waiting));
    assert_eq!(waiting_line.spans[1].style, tc.style(TextRole::Waiting));
    Ok(())
}

#[test]
fn tail_from_top_preserves_orb_top_and_wordmark_on_short_viewport() -> Test {
    let mut state = common::ready();
    state.home_on = false;
    let welcome = plasma_tui::home::welcome_lines(
        &state,
        "0.1.0",
        1_790_000_000_000.0,
        80,
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks),
    );
    assert_eq!(welcome.len(), 7);
    let expected_row0 = text(&welcome[0]);
    let expected_row1 = text(&welcome[1]);
    assert!(
        expected_row1.contains("plasma 0.1.0"),
        "expected wordmark on row 1: {expected_row1:?}"
    );

    let mut term = Terminal::with_options(
        TestBackend::new(80, 9),
        TerminalOptions {
            viewport: Viewport::Fullscreen,
        },
    )?;
    let screen = Screen {
        tail: welcome,
        tail_from_top: true,
        prompt: vec![Line::from("")],
        status: Line::from(""),
        ..Screen::default()
    };
    term.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buf = term.backend().buffer();
    let row = |y: u16| -> String {
        (0..80u16)
            .map(|x| buf[(x, y)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    assert_eq!(row(0), expected_row0.trim_end());
    assert_eq!(row(1), expected_row1.trim_end());
    Ok(())
}

#[test]
fn configured_panels_keep_the_focused_agent_and_composer_on_screen() -> Test {
    let mut state = common::ready();
    for i in 1..=16 {
        let name = format!("worker-{i:02}");
        state.tasks.apply_task(&common::task(
            &name,
            "ses_1",
            &name,
            &name,
            plasma_protocol::TaskStatus::Running,
            f64::from(i),
            f64::from(i),
        ));
    }
    let panel = agents::panel(&state);
    for (setting, total, expected_agents) in [
        (None, 48, 9),
        (Some("fit"), 48, 17),
        (Some("17"), 48, 17),
        (Some("1"), 48, 1),
        (Some("fit"), 10, 2),
        (Some("fit"), 2, 0),
    ] {
        state.settings.subagent_rows = setting.map(str::parse).transpose()?;
        let wanted = panel.preferred_rows(state.subagent_rows(), 80);
        let inline = layout::inline_panel_height(total, 1, true, wanted, 0);
        for (height, viewport) in [
            (inline, Viewport::Inline(inline)),
            (total, Viewport::Fullscreen),
        ] {
            let budget = viewport_layout(Rect::new(0, 0, 80, height), 1, 0, true, wanted)
                .agents
                .height;
            let lines =
                agents::panel_lines(&panel, Some(10), Some(0), budget, 5_000.0, 80, theme());
            assert_eq!(lines.len(), usize::from(budget));
            assert_eq!(
                agents::window(&panel, Some(10), Some(0), budget, 80).len(),
                expected_agents
            );
            let rows = draw_viewport(
                &Screen {
                    agents: lines,
                    live: Some("running".into()),
                    prompt: vec!["draft".into()],
                    status: "footer".into(),
                    ..Screen::default()
                },
                80,
                total,
                viewport,
                theme(),
            )?;
            assert!(rows.iter().any(|r| r.contains("draft")));
            assert_eq!(rows.last().map(String::as_str), Some("footer"));
            if expected_agents > 0 {
                let selected = &panel.agents[10].title;
                assert!(
                    rows.iter()
                        .any(|r| r.contains(theme().arrow()) && r.contains(selected)),
                    "{rows:?}"
                );
            }
            if expected_agents == panel.agents.len() {
                for agent in &panel.agents {
                    assert!(rows.iter().any(|r| r.contains(&agent.title)), "{rows:?}");
                }
            }
        }
    }
    assert_eq!(
        layout::inline_panel_height(48, 1, true, 1, 0),
        inline_height(48)
    );
    Ok(())
}
