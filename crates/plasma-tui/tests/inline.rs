//! The inline runtime surface: terminal setup, viewport layout, status fitting
//! and the screen renderer.

use plasma_tui::layout::{
    self, StatusInput, fitted_segments, inline_height, measure, viewport_layout,
};
use plasma_tui::runtime::{OverlayView, Screen, render_screen};
use plasma_tui::terminal;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::Notice;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::text::Line;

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
    assert_eq!(v.tail, Rect::new(0, 0, 80, 13));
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
        notice: None,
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
fn notices_and_connection_states_use_their_roles() {
    let theme = theme();
    let style = |notice: &Notice| {
        let input = StatusInput {
            notice: Some(notice),
            ..StatusInput::default()
        };
        assert!(
            fitted_segments(&input, 40, theme)
                .iter()
                .any(|segment| segment.kind == layout::SegmentKind::Notice)
        );
        layout::status_line(&input, 120, theme)
            .spans
            .iter()
            .find(|span| span.content.contains(notice.text.as_str()))
            .map(|span| span.style.fg)
    };
    assert_eq!(
        style(&Notice::info("next session")),
        Some(theme.fg(TextRole::Info))
    );
    assert_eq!(
        style(&Notice::error("unreachable")),
        Some(theme.fg(TextRole::Failed))
    );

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
    let mut input = status_input("deepseek-v3");
    input.notice = notice;
    Screen {
        tail: (0..30)
            .map(|index| Line::from(format!("transcript row {index}")))
            .collect(),
        rule: Some(layout::rule_line(width, theme())),
        prompt: layout::prompt_lines(draft, width - layout::COMPOSER_INSET, theme()),
        status: layout::status_line(&input, width, theme()),
        ..Screen::default()
    }
}

fn draw(
    screen: &Screen,
    width: u16,
    height: u16,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|frame| render_screen(frame, screen, theme()))?;
    let buf = terminal.backend().buffer();
    Ok((0..height)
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
fn the_composer_is_docked_at_the_bottom_with_the_notice_on_the_footer() -> Test {
    let notice = Notice::info("restarting background server");
    for width in [60u16, 120] {
        let rows = draw(
            &composer_screen(width, "draft text", Some(&notice)),
            width,
            24,
        )?;
        let last = rows.len() - 1;
        assert!(rows[last].contains("deepseek-v3"), "{width}: {rows:#?}");
        assert!(rows[last - 1].starts_with('╰'));
        assert!(rows[last - 2].starts_with("│ › draft text") && rows[last - 2].ends_with('│'));
        assert!(!rows[last - 2].contains("restarting"));
        assert!(rows[last - 3].starts_with('╭'));
        assert_eq!(rows[last - 4], "transcript row 29");
        assert!(rows.iter().all(|row| measure(row) <= usize::from(width)));
        assert_eq!(rows.iter().filter(|row| row.contains('›')).count(), 1);
        assert_eq!(
            rows.iter().filter(|row| row.contains("deepseek")).count(),
            1
        );
    }
    Ok(())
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
        let previous = if screen.request.is_empty() {
            "transcript row 29"
        } else {
            "permission requested"
        };
        assert_eq!(rows[live - 2], previous);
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
