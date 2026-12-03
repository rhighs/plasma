use plasma_tui::{
    composer, layout,
    runtime::{Screen, render_screen},
    theme::{ColorTier, GlyphTier, Theme},
};
use plasma_tui_core::prompt::{PendingPhase, PendingPrompt};
use ratatui::{Terminal, backend::TestBackend, layout::Rect, text::Line};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn steer(text: &str) -> PendingPrompt {
    PendingPrompt {
        text: text.into(),
        label: PendingPhase::Steer.label().into(),
        attachments: 0,
        phase: PendingPhase::Steer,
        intent: plasma_protocol::InputIntent::Steer,
    }
}

fn draw(width: u16, height: u16, agents: u16, status_first: bool) -> Res<Vec<String>> {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Ascii);
    let view = layout::viewport_with_pending(Rect::new(0, 0, width, height), 1, 0, true, agents, 1);
    let hint = [steer(
        "tighten the error handling in the parser and add tests for it",
    )];
    let notice = plasma_tui_core::Notice {
        text: "server is not answering".into(),
        error: true,
    };
    let screen = Screen {
        tail: vec![Line::from("TRANSCRIPT")],
        live: Some(Line::from("LIVE working")),
        pending: composer::pending_lines(&hint, width, view.pending.height, 0.0, theme),
        agents: (0..agents)
            .map(|i| Line::from(format!("AGENT{i} working")))
            .collect(),
        rule: Some(layout::titled_rule("Delivery: queue", width, theme)),
        notice: layout::border_notice(&notice, width.saturating_sub(4), theme),
        prompt: vec![Line::from("INPUT")],
        status: Line::from("STATUS reconnecting"),
        status_first,
        ..Screen::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|f| render_screen(f, &screen, theme))?;
    let buf = terminal.backend().buffer();
    Ok((0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
        .collect())
}

#[test]
fn short_viewports_give_each_bottom_region_its_own_rows() -> Res<()> {
    for width in [60, 70] {
        for height in 8..=30 {
            let lines = draw(width, height, 3, false)?;
            let msg = format!("{width}x{height}\n{}", lines.join("\n"));
            let at = |needle: &str| lines.iter().position(|l| l.contains(needle));
            let input = at("INPUT").ok_or(msg.clone())?;
            let status = at("STATUS reconnecting").ok_or(msg.clone())?;
            let pending = at("> tighten the error handling").ok_or(msg.clone())?;
            let live = at("LIVE").ok_or(msg.clone())?;
            assert!(live < pending && pending < input - 1, "{msg}");
            assert!(
                lines[pending].trim_end().ends_with('>') || lines[pending].contains("tests for it"),
                "{msg}"
            );
            assert!(lines[input - 1].starts_with('+'), "{msg}");
            assert!(lines[input + 1].starts_with('+'), "{msg}");
            assert!(lines[input + 1].contains("not answering"), "{msg}");
            assert!(input + 1 < status, "{msg}");
            if let Some(agent) = at("AGENT0") {
                assert!(agent > input + 1 && agent < status, "{msg}");
            }
        }
    }
    Ok(())
}

#[test]
fn queue_strip_stays_on_the_top_border_with_working_and_notice_rows() -> Res<()> {
    for width in [60, 70] {
        for height in 8..=30 {
            let lines = draw(width, height, 3, false)?;
            let msg = format!("{width}x{height}\n{}", lines.join("\n"));
            let at = |needle: &str| lines.iter().position(|l| l.contains(needle));
            let input = at("INPUT").ok_or(msg.clone())?;
            let strip = at("queue").ok_or(msg.clone())?;
            assert_eq!(strip, input - 1, "{msg}");
            assert!(lines[strip].starts_with('+'), "{msg}");
            assert!(!lines[input + 1].contains("queue"), "{msg}");
            assert!(lines[input + 1].contains("not answering"), "{msg}");
            assert!(!lines[input + 1].contains("STATUS"), "{msg}");
            assert!(at("LIVE").ok_or(msg.clone())? < strip, "{msg}");
            assert!(
                at("TRANSCRIPT").ok_or(msg.clone())? < at("LIVE").ok_or(msg.clone())?,
                "{msg}"
            );
        }
    }
    Ok(())
}

#[test]
fn monitor_footer_sits_between_input_border_and_tasks() -> Res<()> {
    let lines = draw(60, 16, 3, true)?;
    let input = lines
        .iter()
        .position(|line| line.contains("INPUT"))
        .ok_or("missing input")?;
    assert!(lines[input + 2].contains("STATUS reconnecting"));
    assert!(lines[input + 3].contains("AGENT0"));
    Ok(())
}
