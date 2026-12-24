mod common;

use plasma_tui::layout;
use plasma_tui::runtime::{Screen, composer_contents, dialog_rows, render_screen};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{Msg, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::text::Line;
use serde_json::json;

#[test]
fn questions_survive_the_real_composer_height_and_selection_changes()
-> Result<(), Box<dyn std::error::Error>> {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            for height in [6, 8, 10, 24] {
                for width in [40, 80] {
                    let mut state = common::ready();
                    state.composer.set_draft("hidden draft");
                    let generation = state.requests.generation();
                    update(
                        &mut state,
                        Msg::FormsLoaded {
                            generation,
                            session_id: "ses_1".to_owned(),
                            forms: vec![serde_json::from_value(json!({
                                "id": "frm_q", "sessionID": "ses_1", "title": "Questions",
                                "fields": [{
                                    "type": "string", "key": "q0", "title": "Release",
                                    "description": "Which release should we ship?", "custom": true,
                                    "options": [
                                        { "value": "stable", "label": "Stable" },
                                        { "value": "preview", "label": "Preview" },
                                        { "value": "nightly", "label": "Nightly" }
                                    ]
                                }]
                            }))?],
                        },
                    );
                    let rows = layout::viewport_with_pending(
                        Rect::new(0, 0, width, height),
                        u16::try_from(dialog_rows(height))?,
                        0,
                        false,
                        3,
                        0,
                    )
                    .prompt
                    .height;
                    for selected in ["Stable", "Preview", "Nightly"] {
                        let prompt = composer_contents(&state, width, usize::from(rows), theme);
                        assert!(prompt.len() <= usize::from(rows), "{prompt:?}");
                        let screen = Screen {
                            prompt,
                            agents: vec![
                                Line::from("main"),
                                Line::from("child one"),
                                Line::from("child two"),
                            ],
                            ..Screen::default()
                        };
                        let mut terminal = Terminal::new(TestBackend::new(width, height))?;
                        terminal.draw(|frame| render_screen(frame, &screen, theme))?;
                        let buffer = terminal.backend().buffer();
                        let text = (0..height)
                            .map(|y| {
                                (0..width)
                                    .map(|x| buffer[(x, y)].symbol())
                                    .collect::<String>()
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        assert!(
                            text.contains("Which release should we ship?"),
                            "{width}x{height}: {text}"
                        );
                        assert!(text.contains(selected), "{width}x{height}: {text}");
                        assert!(!text.contains("hidden draft"), "{text}");
                        state.requests.move_form_option("frm_q", 1);
                    }
                }
            }
        }
    }
    Ok(())
}
