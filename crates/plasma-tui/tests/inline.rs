//! The inline runtime surface: terminal setup, viewport layout, status fitting
//! and the screen renderer.

use plasma_tui::layout::{
    self, StatusInput, fitted_segments, inline_height, measure, viewport_layout,
};
use plasma_tui::runtime::{OverlayView, Screen, render_screen};
use plasma_tui::terminal;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::ContextUsage;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::text::Line;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn row(buffer: &ratatui::buffer::Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol())
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[test]
fn startup_enables_paste_and_focus_and_never_mouse() {
    let setup = terminal::Setup::new(true);
    let startup = setup.startup();
    assert!(startup.contains(terminal::BRACKETED_PASTE_ON));
    assert!(startup.contains(terminal::FOCUS_ON));
    assert!(startup.contains(terminal::KEYBOARD_ON));
    for mouse in ["?1000h", "?1002h", "?1003h", "?1006h", "?1015h"] {
        assert!(!startup.contains(mouse), "mouse reporting is never enabled");
    }
    let restore = setup.restore();
    assert!(restore.contains(terminal::BRACKETED_PASTE_OFF));
    assert!(restore.contains(terminal::FOCUS_OFF));
    assert!(restore.contains(terminal::KEYBOARD_OFF));
    assert!(restore.contains(terminal::CURSOR_ON));
}

#[test]
fn a_legacy_terminal_gets_no_keyboard_protocol_escape() {
    let setup = terminal::Setup::new(false);
    assert!(!setup.startup().contains(terminal::KEYBOARD_ON));
    assert!(!setup.restore().contains(terminal::KEYBOARD_OFF));
    assert!(setup.startup().contains(terminal::BRACKETED_PASTE_ON));
}

#[test]
fn scrollback_is_only_cleared_by_a_switch_or_reemit() {
    assert_eq!(terminal::CLEAR_SCROLLBACK, "\x1b[3J");
    let setup = terminal::Setup::new(true);
    assert!(
        !setup.startup().contains(terminal::CLEAR_SCROLLBACK),
        "launch never erases the operator's shell history"
    );
    assert!(!setup.restore().contains(terminal::CLEAR_SCROLLBACK));
}

#[test]
fn a_switch_clears_the_visible_screen_before_the_scrollback() {
    let clear = terminal::CLEAR_ALL;
    let screen = clear.find("\x1b[2J");
    let home = clear.find("\x1b[H");
    let scrollback = clear.find(terminal::CLEAR_SCROLLBACK);
    assert!(
        screen.is_some() && home.is_some() && scrollback.is_some(),
        "{clear:?}"
    );
    assert!(screen < scrollback && home < scrollback);
}

#[test]
fn the_window_title_is_saved_at_startup_and_restored_on_exit() {
    let plain = terminal::Setup::new(false);
    assert!(!plain.startup().contains(terminal::TITLE_PUSH));
    assert!(!plain.restore().contains(terminal::TITLE_POP));
    let titled = terminal::Setup::new(false).with_title(true);
    assert!(titled.startup().contains(terminal::TITLE_PUSH));
    assert!(titled.restore().contains(terminal::TITLE_POP));
}

#[test]
fn restore_is_the_reverse_of_startup() {
    let setup = terminal::Setup::new(true);
    let startup = setup.startup();
    let restore = setup.restore();
    // Restore turns off every capability startup turned on.
    for (on, off) in [
        (terminal::BRACKETED_PASTE_ON, terminal::BRACKETED_PASTE_OFF),
        (terminal::FOCUS_ON, terminal::FOCUS_OFF),
        (terminal::KEYBOARD_ON, terminal::KEYBOARD_OFF),
    ] {
        assert!(startup.contains(on));
        assert!(restore.contains(off));
    }
    assert!(restore.starts_with(terminal::CURSOR_ON));
}

#[test]
fn the_viewport_is_bounded_above_and_below() {
    assert_eq!(inline_height(8), 6);
    assert_eq!(inline_height(100), 22);
    assert!(inline_height(24) >= 6);
    assert!(inline_height(24) <= 22);
}

#[test]
fn the_viewport_stack_never_overlaps() {
    let area = Rect::new(0, 0, 80, 24);
    let view = viewport_layout(area, 1, 3, true, 2);
    assert_eq!(view.status, Rect::new(0, 23, 80, 1));
    assert_eq!(view.agents, Rect::new(0, 21, 80, 2));
    assert_eq!(view.bottom, Rect::new(0, 20, 80, 1));
    assert_eq!(view.prompt, Rect::new(0, 19, 80, 1));
    assert_eq!(view.rule, Rect::new(0, 18, 80, 1));
    assert_eq!(view.live, Rect::new(0, 17, 80, 1));
    assert_eq!(view.request, Rect::new(0, 14, 80, 3));
    assert_eq!(view.tail, Rect::new(0, 0, 80, 14));
    assert!(view.tail.bottom() <= view.request.top());
    assert!(view.request.bottom() <= view.live.top());
    assert!(view.live.bottom() <= view.rule.top());
    assert!(view.rule.bottom() <= view.prompt.top());
    assert!(view.prompt.bottom() <= view.bottom.top());
    assert!(view.bottom.bottom() <= view.agents.top());
    assert!(view.agents.bottom() <= view.status.top());

    let no_live = viewport_layout(area, 1, 0, false, 0);
    assert_eq!(no_live.live.height, 0);
    assert!(no_live.tail.height >= view.tail.height);
}

#[test]
fn a_tiny_viewport_stays_inside_the_terminal() {
    let area = Rect::new(0, 0, 40, 5);
    let view = viewport_layout(area, 3, 6, true, 0);
    assert!(view.status.bottom() <= area.bottom());
    assert!(view.prompt.top() >= area.top());
    assert!(view.rule.top() >= area.top());
    assert!(view.tail.top() >= area.top());
}

fn status_input<'a>(model: &'a str) -> StatusInput<'a> {
    StatusInput {
        model: Some(model),
        no_model: false,
        context: Some(ContextUsage {
            used: 41_200,
            window: Some(128_000),
            free: Some(33_000),
        }),
        cost: Some(1.84),
        directory: Some("/home/operator/code/app"),
        branch: Some("main"),
        goal: None,
        fast: false,
        waiting: 1,
        connection: None,
        notice: None,
        attention: false,
        focused: true,
        expanded: false,
    }
}

#[test]
fn secondary_segments_drop_below_sixty_not_at_sixty() {
    let input = status_input("sonnet");
    let narrow = fitted_segments(&input, 59, theme());
    let at_sixty = fitted_segments(&input, 60, theme());
    assert!(
        narrow.iter().all(|segment| segment.kind.is_primary()),
        "below 60 only primary segments remain"
    );
    assert!(
        at_sixty.iter().any(|segment| !segment.kind.is_primary()),
        "at 60 a secondary segment may remain: {:?}",
        at_sixty
            .iter()
            .map(|segment| segment.kind)
            .collect::<Vec<_>>()
    );
    let line = layout::status_line(&input, 59, theme());
    assert!(
        measure(
            &line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        ) <= 59
    );
    let line = layout::status_line(&input, 60, theme());
    assert!(
        measure(
            &line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        ) <= 60
    );
}

#[test]
fn the_status_line_fits_at_forty_through_two_hundred() {
    let input = status_input("anthropic/claude-sonnet-4-6");
    for width in [40u16, 59, 60, 80, 120, 200] {
        let line = layout::status_line(&input, width, theme());
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            measure(&text) <= usize::from(width),
            "status wraps at {width}: {text:?}"
        );
        assert!(!text.contains('\n'));
    }
}

#[test]
fn the_status_line_reports_the_facts() {
    let mut input = status_input("claude-sonnet-4-6");
    input.directory = Some("/tmp/app");
    input.waiting = 1;
    let text: String = layout::status_line(&input, 200, theme())
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(text.contains("claude-sonnet-4-6"));
    assert!(text.contains("32.2%/128k"), "{text}");
    assert!(text.contains("/tmp/app"));
    assert!(
        !text.contains("agents"),
        "running agents are listed under the prompt: {text}"
    );
    assert!(
        !text.contains('↑') && !text.contains('━'),
        "no token counts or meter: {text}"
    );
    assert!(text.contains("1 waiting"));
    assert!(
        !text.contains("reasoning"),
        "reasoning lives in /settings, not the status: {text}"
    );
    assert!(text.contains("$1.84"));
}

#[test]
fn a_narrow_status_keeps_the_model_and_the_context() {
    let input = status_input("m");
    let text: String = layout::status_line(&input, 40, theme())
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(text.contains("m"));
    assert!(text.contains("ctx"));
    assert!(!text.contains("$1.84"));
}

#[test]
fn the_prompt_always_shows_a_cursor_at_column_zero() {
    let empty = layout::prompt_lines("", 80, theme());
    assert_eq!(empty.len(), 1);
    let text: String = empty[0]
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(text.starts_with("› "));
    assert!(text.ends_with('▊'));

    let draft = layout::prompt_lines("first\nsecond line", 20, theme());
    assert_eq!(draft.len(), 2);
    let first: String = draft[0]
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(first.starts_with("› first"));
    assert!(!first.ends_with('▊'));
    let last: String = draft[1]
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(last.ends_with('▊'));
}

#[test]
fn the_screen_renders_the_tail_prompt_and_status_without_scrollback()
-> Result<(), Box<dyn std::error::Error>> {
    let backend = TestBackend::new(60, 16);
    let mut terminal = Terminal::new(backend)?;
    let screen = Screen {
        breadcrumb: None,
        tail: vec![
            Line::from("live tail first line"),
            Line::from("live tail second line"),
        ],
        request: vec![],
        popup: vec![],
        live: None,
        agents: vec![],
        rule: Some(layout::rule_line(60, theme())),
        prompt: layout::prompt_lines("", 60, theme()),
        status: layout::status_line(&status_input("sonnet"), 60, theme()),
    };
    terminal.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..16).map(|y| row(buffer, y)).collect();
    assert!(rows.iter().any(|text| text == "live tail first line"));
    assert!(rows.iter().any(|text| text == "live tail second line"));
    assert!(rows[15].contains("sonnet"));
    assert!(rows[14].starts_with('╰') && rows[14].ends_with('╯'));
    assert!(rows[13].starts_with("│ › ▊"));
    assert!(rows[12].starts_with('╭') && rows[12].ends_with('╮'));
    assert!(
        !rows.iter().any(|text| text.contains("committed")),
        "the viewport never contains committed rows"
    );
    Ok(())
}

#[test]
fn a_popup_renders_inside_the_viewport_above_the_prompt() -> Result<(), Box<dyn std::error::Error>>
{
    let backend = TestBackend::new(60, 16);
    let mut terminal = Terminal::new(backend)?;
    let screen = Screen {
        breadcrumb: None,
        tail: vec![Line::from("tail")],
        request: vec![],
        popup: vec![Line::from("/compact"), Line::from("/review")],
        live: None,
        agents: vec![],
        rule: Some(layout::rule_line(60, theme())),
        prompt: layout::prompt_lines("/co", 60, theme()),
        status: layout::status_line(&status_input("sonnet"), 60, theme()),
    };
    terminal.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..16).map(|y| row(buffer, y)).collect();
    let compact = rows
        .iter()
        .position(|text| text == "/compact")
        .ok_or("the popup is drawn")?;
    let prompt = rows
        .iter()
        .position(|text| text.contains('›'))
        .ok_or("the prompt is drawn")?;
    assert!(compact < prompt, "the popup sits above the prompt");
    assert!(rows[15].contains("sonnet"));
    Ok(())
}

#[test]
fn a_dialog_opens_in_the_composer_box_with_its_title_filter_and_hint()
-> Result<(), Box<dyn std::error::Error>> {
    let view = OverlayView {
        title: "agents".to_string(),
        lines: (0..40)
            .map(|index| Line::from(format!("row {index}")))
            .collect(),
        footer: Some(Line::from("enter open · esc back")),
    };
    let backend = TestBackend::new(60, 16);
    let mut terminal = Terminal::new(backend)?;
    let screen = Screen {
        breadcrumb: None,
        tail: vec![Line::from("tail")],
        request: vec![],
        popup: vec![],
        live: None,
        agents: vec![],
        rule: Some(layout::titled_rule("agents", 60, theme())),
        prompt: plasma_tui::runtime::dialog_contents(&view, Some("ex"), 10, theme()),
        status: layout::status_line(&status_input("sonnet"), 60, theme()),
    };
    terminal.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..16).map(|y| row(buffer, y)).collect();
    let top = rows
        .iter()
        .position(|text| text.starts_with("╭─ agents ─"))
        .ok_or(format!("the title sits on the box's top edge: {rows:#?}"))?;
    assert!(rows[top + 1].starts_with("│ › ex"), "{rows:#?}");
    assert!(rows.iter().any(|text| text.contains("row 0")));
    assert!(
        !rows.iter().any(|text| text.contains("row 39")),
        "the dialog clips"
    );
    assert!(
        rows.iter()
            .any(|text| text.contains("enter open · esc back")),
        "a clipped body keeps its key hint"
    );
    assert!(
        rows.last().is_some_and(|text| text.contains("sonnet")),
        "the status stays last"
    );
    Ok(())
}

#[test]
fn the_theme_renders_every_role_without_colour_in_mono() {
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Blocks, true);
    for role in [
        TextRole::Primary,
        TextRole::Dim,
        TextRole::Faint,
        TextRole::User,
        TextRole::Running,
        TextRole::Waiting,
        TextRole::Done,
        TextRole::Failed,
        TextRole::Queued,
        TextRole::Blocked,
        TextRole::FeedbackWarning,
        TextRole::FeedbackError,
        TextRole::BarFill,
        TextRole::BarTrack,
        TextRole::Code,
    ] {
        assert_eq!(mono.fg(role), None);
    }
}

#[test]
fn a_notice_shows_on_the_status_line_and_survives_a_narrow_width() {
    let theme = theme();
    let notice = plasma_tui_core::Notice::error("could not create a session: server unreachable");
    let input = StatusInput {
        notice: Some(&notice),
        ..StatusInput::default()
    };
    let text = layout::status_line(&input, 120, theme)
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert!(text.contains("could not create a session"), "{text}");
    let segments = fitted_segments(&input, 40, theme);
    assert!(
        segments
            .iter()
            .any(|segment| segment.kind == layout::SegmentKind::Notice)
    );
}

fn composer_screen(width: u16, draft: &str, notice: Option<&plasma_tui_core::Notice>) -> Screen {
    let mut input = status_input("deepseek-v3");
    input.notice = notice;
    Screen {
        breadcrumb: None,
        tail: (0..30)
            .map(|index| Line::from(format!("transcript row {index}")))
            .collect(),
        request: vec![],
        popup: vec![],
        live: None,
        agents: vec![],
        rule: Some(layout::rule_line(width, theme())),
        prompt: layout::prompt_lines(draft, width - layout::COMPOSER_INSET, theme()),
        status: layout::status_line(&input, width, theme()),
    }
}

fn draw(
    screen: &Screen,
    width: u16,
    height: u16,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|frame| render_screen(frame, screen, theme()))?;
    let buffer = terminal.backend().buffer();
    Ok((0..height).map(|y| row(buffer, y)).collect())
}

#[test]
fn the_composer_is_docked_at_the_bottom_with_the_footer_last()
-> Result<(), Box<dyn std::error::Error>> {
    for width in [60u16, 120] {
        let height = 24u16;
        let screen = composer_screen(width, "", None);
        let rows = draw(&screen, width, height)?;
        let last = usize::from(height) - 1;
        assert!(
            rows[last].contains("deepseek-v3"),
            "{width}: {:?}",
            rows[last]
        );
        assert!(
            rows[last].contains("ctx ▰▰▰▱▱▱▱│▱▱ 32.2%/128k"),
            "{width}: {:?}",
            rows[last]
        );
        assert!(
            rows[last - 1].starts_with('╰'),
            "{width}: {:?}",
            rows[last - 1]
        );
        assert!(
            rows[last - 2].starts_with("│ › ▊"),
            "{width}: {:?}",
            rows[last - 2]
        );
        assert!(
            rows[last - 2].ends_with('│'),
            "{width}: {:?}",
            rows[last - 2]
        );
        assert!(
            rows[last - 3].starts_with('╭'),
            "{width}: {:?}",
            rows[last - 3]
        );
        // The tail ends right above the box: no gap between them.
        assert_eq!(rows[last - 4], "transcript row 29");
        for (index, text) in rows.iter().enumerate() {
            assert_eq!(measure(text), measure(text.trim_end()));
            assert!(measure(text) <= usize::from(width), "row {index} overflows");
        }
        let boxes = rows.iter().filter(|text| text.starts_with('╭')).count();
        let prompts = rows.iter().filter(|text| text.contains('›')).count();
        assert_eq!(boxes, 1, "{width}: exactly one composer");
        assert_eq!(prompts, 1, "{width}: exactly one prompt marker");
    }
    Ok(())
}

#[test]
fn an_informational_notice_is_not_drawn_as_a_failure() {
    let theme = theme();
    let style = |notice: &plasma_tui_core::Notice| {
        let input = StatusInput {
            notice: Some(notice),
            ..StatusInput::default()
        };
        layout::status_line(&input, 120, theme)
            .spans
            .iter()
            .find(|span| span.content.contains(notice.text.as_str()))
            .map(|span| span.style.fg)
    };
    let info = plasma_tui_core::Notice::info("the next session starts on openai/gpt");
    let error = plasma_tui_core::Notice::error("could not create a session");
    assert_eq!(style(&info), Some(theme.fg(TextRole::Info)));
    assert_eq!(style(&error), Some(theme.fg(TextRole::Failed)));
}

#[test]
fn a_status_notice_stays_on_the_footer_and_never_on_the_prompt_row()
-> Result<(), Box<dyn std::error::Error>> {
    for width in [60u16, 120] {
        let notice = plasma_tui_core::Notice::info("restarting background server");
        let screen = composer_screen(width, "draft text", Some(&notice));
        let rows = draw(&screen, width, 20)?;
        let prompt = rows
            .iter()
            .position(|text| text.contains('›'))
            .ok_or("the prompt is drawn")?;
        assert!(rows[prompt].contains("draft text"));
        assert!(
            !rows[prompt].contains("restarting"),
            "{width}: {:?}",
            rows[prompt]
        );
        assert!(
            !rows[prompt].contains("deepseek"),
            "{width}: {:?}",
            rows[prompt]
        );
        if width >= layout::NARROW_WIDTH {
            assert!(
                rows[19].contains("restarting") || rows[19].contains("deepseek"),
                "{width}: {:?}",
                rows[19]
            );
        }
        let footers = rows.iter().filter(|text| text.contains("deepseek")).count();
        assert_eq!(footers, 1, "{width}: exactly one footer");
    }
    Ok(())
}

#[test]
fn a_long_draft_wraps_inside_the_box() -> Result<(), Box<dyn std::error::Error>> {
    let draft = "word ".repeat(30);
    let screen = composer_screen(60, draft.trim_end(), None);
    assert!(screen.prompt.len() > 1);
    let rows = draw(&screen, 60, 24)?;
    let inside: Vec<&String> = rows.iter().filter(|text| text.starts_with('│')).collect();
    assert_eq!(inside.len(), screen.prompt.len());
    for text in inside {
        assert!(text.ends_with('│'), "{text:?}");
        assert_eq!(measure(text), 60);
    }
    Ok(())
}

#[test]
fn running_agents_sit_directly_under_the_composer() -> Result<(), Box<dyn std::error::Error>> {
    let mut screen = composer_screen(80, "", None);
    screen.agents = vec![
        Line::from("⠋ web-researcher · Research Python runtimes · 12s"),
        Line::from("⠋ explore · Map the runtime crate · 3s"),
    ];
    let rows = draw(&screen, 80, 24)?;
    let bottom = rows
        .iter()
        .position(|text| text.starts_with('╰'))
        .ok_or("the box is drawn")?;
    assert!(rows[bottom + 1].contains("web-researcher"));
    assert!(rows[bottom + 2].contains("explore"));
    assert_eq!(bottom + 4, rows.len(), "the status row stays last");
    Ok(())
}

#[test]
fn the_scrolled_rule_names_the_rows_below_inside_the_box_border() {
    let line = layout::latest_rule(42, 80, theme());
    let text: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(text.starts_with('╭'));
    assert!(text.ends_with('╮'));
    assert!(text.contains("42 more"));
    assert!(text.contains("end jumps to latest"));
    assert_eq!(measure(&text), 80);
}

#[test]
fn the_composer_draws_in_the_terminal_foreground() {
    let lines = layout::prompt_lines("hello", 40, theme());
    let marker = &lines[0].spans[0];
    assert_eq!(marker.style.fg, Some(ratatui::style::Color::Reset));
    assert!(
        marker
            .style
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD)
    );
    assert!(
        lines[0]
            .spans
            .iter()
            .filter(|span| span.content.contains("hello"))
            .all(|span| span.style.fg == Some(ratatui::style::Color::Reset))
    );
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Ascii, false);
    let ascii = layout::rule_line(10, mono);
    let text: String = ascii
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(text, "+--------+");
}

#[test]
fn fullscreen_owns_the_alternate_screen_and_the_wheel() {
    let setup = terminal::Setup::new(false).with_fullscreen(true);
    let startup = setup.startup();
    assert!(startup.starts_with(terminal::ALT_SCREEN_ON));
    assert!(startup.contains(terminal::MOUSE_ON));
    let restore = setup.restore();
    assert!(restore.ends_with(terminal::ALT_SCREEN_OFF));
    assert!(restore.contains(terminal::MOUSE_OFF));
}

#[test]
fn every_restore_erases_the_inline_viewport_first() {
    let inline = terminal::Setup::new(false);
    let sequence = terminal::restore_sequence(inline, Some(17), 0);
    assert!(sequence.starts_with("\x1b[18;1H\x1b[J"), "{sequence:?}");
    assert!(sequence.ends_with(&inline.restore()));
    assert_eq!(
        terminal::restore_sequence(inline, None, 4),
        inline.restore()
    );
    let with_history = terminal::restore_sequence(inline, Some(17), 4);
    assert!(
        with_history.starts_with("\x1b[14;1H\x1b[J"),
        "{with_history:?}"
    );
    let scrolled = terminal::restore_sequence(inline, Some(3), 40);
    assert!(scrolled.starts_with("\x1b[1;1H\x1b[J"), "{scrolled:?}");
    // The alternate screen is left whole; there is no viewport to erase.
    let fullscreen = inline.with_fullscreen(true);
    assert_eq!(
        terminal::restore_sequence(fullscreen, Some(17), 4),
        fullscreen.restore()
    );
}

#[test]
fn a_lost_stream_and_a_failed_notice_use_the_feedback_roles() {
    let roles = |connection| {
        let mut input = status_input("sonnet");
        input.connection = Some(connection);
        fitted_segments(&input, 160, theme())
            .into_iter()
            .flat_map(|segment| segment.parts)
            .map(|part| (part.text, part.role))
            .collect::<Vec<_>>()
    };
    use plasma_tui_core::ConnectionStatus;
    assert!(
        roles(ConnectionStatus::Disconnected)
            .contains(&("offline".to_string(), TextRole::FeedbackError))
    );
    assert!(
        roles(ConnectionStatus::Reconnecting)
            .contains(&("reconnecting".to_string(), TextRole::FeedbackWarning))
    );
    assert!(
        roles(ConnectionStatus::Connecting)
            .contains(&("connecting".to_string(), TextRole::Waiting))
    );
    assert!(
        !roles(ConnectionStatus::Connected)
            .iter()
            .any(|(text, _)| text == "offline" || text == "connecting")
    );
    assert_eq!(
        plasma_tui::overlays::state_label(plasma_tui_core::RowState::Blocked).1,
        TextRole::Blocked,
        "a blocked row no longer looks like a ready one"
    );
}
