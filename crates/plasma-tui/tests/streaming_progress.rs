mod common;

use plasma_tui::agents;
use plasma_tui::layout;
use plasma_tui::runtime::{Screen, render_screen};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{Msg, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::text::Line;
use serde_json::json;

#[test]
fn streamed_text_and_progress_reach_the_inline_screen_before_completion()
-> Result<(), Box<dyn std::error::Error>> {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let mut state = common::ready();
            common::load(
                &mut state,
                vec![common::user("msg_u", "check this", 1000.0)],
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "started",
                    "session.execution.started",
                    1001.0,
                    json!({ "sessionID": "ses_1" }),
                ))),
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "step",
                    "session.step.started",
                    1002.0,
                    json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "agent": "build",
                    "model": { "id": "m", "providerID": "p" }, "started": 1002.0 }),
                ))),
            );
            let mut renderer = Renderer::new(theme);
            let mut terminal = Terminal::new(TestBackend::new(80, layout::inline_height(24)))?;
            for (index, (delta, activity_words)) in [
                ("", ""),
                ("Hello", "drafting the greeting"),
                (" world", "drafting the greeting"),
            ]
            .iter()
            .enumerate()
            {
                if !activity_words.is_empty() {
                    state
                        .activity
                        .insert("ses_1".to_string(), (*activity_words).to_string());
                }
                if index == 1 {
                    update(
                        &mut state,
                        Msg::Event(Box::new(common::event(
                            "text",
                            "session.text.started",
                            1003.0,
                            json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0 }),
                        ))),
                    );
                }
                if !delta.is_empty() {
                    update(
                        &mut state,
                        Msg::Event(Box::new(common::event(
                            &format!("delta_{index}"),
                            "session.text.delta",
                            1004.0 + index as f64,
                            json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0, "delta": delta }),
                        ))),
                    );
                }
                let plan = renderer.plan(&state.blocks(), &[], true, 5000.0, 80);
                let ids = plan
                    .commit
                    .iter()
                    .map(|row| row.id.clone())
                    .collect::<Vec<_>>();
                renderer.mark_committed(&ids);
                let screen = Screen {
                    tail: transcript::tail_lines(&plan),
                    live: agents::working(&state, 5000.0, "esc", 80, theme),
                    prompt: vec![Line::from("prompt")],
                    ..Screen::default()
                };
                terminal.draw(|frame| render_screen(frame, &screen, theme))?;
                let buffer = terminal.backend().buffer();
                let rows = (0..buffer.area.height)
                    .map(|y| {
                        (0..buffer.area.width)
                            .map(|x| buffer[(x, y)].symbol())
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>();
                let expected = if activity_words.is_empty() {
                    "esc to interrupt"
                } else {
                    activity_words
                };
                let live_row = rows.iter().position(|row| row.contains(expected));
                let prompt_row = rows.iter().position(|row| row.contains("prompt"));
                assert!(live_row.is_some() && live_row < prompt_row, "{rows:?}");
                if index > 0 {
                    let text = if index == 1 { "Hello" } else { "Hello world" };
                    assert!(rows.iter().any(|row| row.contains(text)), "{rows:?}");
                }
            }
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "ended",
                    "session.text.ended",
                    5001.0,
                    json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0, "text": "Hello world" }),
                ))),
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "finished",
                    "session.step.ended",
                    5002.0,
                    json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "finish": "stop", "cost": 0.0,
                        "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } } }),
                ))),
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "idle",
                    "session.execution.succeeded",
                    5003.0,
                    json!({ "sessionID": "ses_1" }),
                ))),
            );
            assert!(state.blocks().iter().any(|block| matches!(
                &block.kind,
                plasma_tui_core::BlockKind::Text { text, streaming: false, .. } if text == "Hello world"
            )));
            assert!(agents::working(&state, 5003.0, "esc", 80, theme).is_none());
            let plan = renderer.plan(&state.blocks(), &[], false, 5003.0, 80);
            assert!(transcript::tail_lines(&plan).iter().any(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
                    .contains("Hello world")
            }));
        }
    }
    Ok(())
}
