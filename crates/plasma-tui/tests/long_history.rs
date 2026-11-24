//! Frame cost with a long transcript: a streamed delta re-wraps only the
//! live block, however much history is loaded above it.

mod common;

use common as fixture;
use plasma_protocol::SessionMessage;
use plasma_tui::runtime::{Screen, fullscreen_tail, render_screen};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{AppState, Msg, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::json;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const WIDTH: u16 = 100;
const ROWS: usize = 30;
const TURNS: usize = 2_500;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
}

fn conversation(turns: usize) -> Vec<SessionMessage> {
    (0..turns)
        .flat_map(|turn| {
            let at = 1_000.0 + turn as f64 * 10.0;
            [
                fixture::user(&format!("msg_u{turn}"), &format!("question {turn}"), at),
                fixture::assistant(
                    &format!("msg_a{turn}"),
                    at + 1.0,
                    at + 2.0,
                    vec![fixture::text(&format!(
                        "answer {turn}: {}",
                        "some words to wrap across the transcript width ".repeat(4)
                    ))],
                ),
            ]
        })
        .collect()
}

fn event(state: &mut AppState, id: &str, kind: &str, at: f64, data: serde_json::Value) {
    update(
        state,
        Msg::Event(Box::new(fixture::event(id, kind, at, data))),
    );
}

fn frame(
    renderer: &mut Renderer,
    state: &mut AppState,
    terminal: &mut Terminal<TestBackend>,
) -> Result<(), Box<dyn Error>> {
    let tail = fullscreen_tail(renderer, state, 9_000_000.0, WIDTH, ROWS, theme());
    let screen = Screen {
        tail: tail.lines,
        ..Screen::default()
    };
    terminal.draw(|f| render_screen(f, &screen, theme()))?;
    Ok(())
}

fn stream(state: &mut AppState, n: usize) {
    for i in 0..n {
        event(
            state,
            &format!("d{i}"),
            "session.text.delta",
            9_000_000.0 + i as f64,
            json!({ "sessionID": "ses_1", "assistantMessageID": "msg_live", "ordinal": 0, "delta": "word " }),
        );
    }
}

#[test]
fn a_streamed_delta_rewraps_only_the_live_block() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(200));
    let mut renderer = Renderer::new(theme());
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 40))?;
    frame(&mut renderer, &mut state, &mut terminal)?;
    update(&mut state, Msg::ScrollTranscript { delta: -30 });
    frame(&mut renderer, &mut state, &mut terminal)?;
    fixture::load(&mut state, conversation(TURNS));
    assert_eq!(state.transcript.len("ses_1"), TURNS * 2);
    event(
        &mut state,
        "started",
        "session.execution.started",
        9_000_000.0,
        json!({ "sessionID": "ses_1" }),
    );
    event(
        &mut state,
        "step",
        "session.step.started",
        9_000_001.0,
        json!({ "sessionID": "ses_1", "assistantMessageID": "msg_live", "agent": "build",
            "model": { "id": "m", "providerID": "p" }, "started": 9_000_001.0 }),
    );
    event(
        &mut state,
        "text",
        "session.text.started",
        9_000_002.0,
        json!({ "sessionID": "ses_1", "assistantMessageID": "msg_live", "ordinal": 0 }),
    );
    frame(&mut renderer, &mut state, &mut terminal)?;
    let wraps = renderer.wraps();
    assert!(wraps >= TURNS as u64 * 2, "{wraps}");
    for i in 1..=50 {
        stream(&mut state, 1);
        frame(&mut renderer, &mut state, &mut terminal)?;
        assert!(
            renderer.wraps() <= wraps + i,
            "frame {i} wrapped {} blocks",
            renderer.wraps() - wraps
        );
    }
    Ok(())
}
