mod common;

use common as fixture;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{AppState, Msg, update};
use serde_json::json;

fn rendered(renderer: &mut Renderer, state: &AppState) -> String {
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);
    let count = renderer.measure(&items, 102.0, 80);
    renderer
        .rows(&items, 0..count)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn reasoning_policy_and_live_text_hold_across_color_and_glyph_tiers() {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let mut state = fixture::ready();
            let mut assistant = fixture::assistant("a1", 99.0, 200.0, vec![]);
            if let plasma_protocol::SessionMessage::Assistant(message) = &mut assistant {
                message.time.completed = None;
                message.finish = None;
            }
            fixture::load(&mut state, vec![assistant]);
            state.overlays.set_reasoning_visible("ses_1", false);
            for (id, kind, data) in [
                (
                    "r1",
                    "session.reasoning.started",
                    json!({"sessionID": "ses_1", "assistantMessageID": "a1", "ordinal": 0}),
                ),
                (
                    "r2",
                    "session.reasoning.delta",
                    json!({"sessionID": "ses_1", "assistantMessageID": "a1", "ordinal": 0, "delta": "private live thought"}),
                ),
            ] {
                update(
                    &mut state,
                    Msg::Event(Box::new(fixture::event(id, kind, 100.0, data))),
                );
            }
            let mut renderer = Renderer::new(Theme::new(color, glyph, false));
            for shown in [false, true] {
                let visible = rendered(&mut renderer, &state);
                assert_eq!(
                    visible.contains("private live thought"),
                    shown,
                    "{color:?}/{glyph:?}: {visible}"
                );
                update(&mut state, Msg::ToggleReasoning);
            }
            update(
                &mut state,
                Msg::Event(Box::new(fixture::event(
                    "r3",
                    "session.reasoning.ended",
                    101.0,
                    json!({"sessionID": "ses_1", "assistantMessageID": "a1", "ordinal": 0, "text": "private live thought"}),
                ))),
            );
            assert!(!rendered(&mut renderer, &state).contains("private live thought"));
            update(&mut state, Msg::ToggleReasoning);
            assert!(rendered(&mut renderer, &state).contains("private live thought"));
        }
    }
}

#[test]
fn stored_reasoning_has_a_blank_line_before_answer_and_never_changes_user_text() {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let mut state = fixture::ready();
            fixture::load(
                &mut state,
                vec![
                    fixture::user("u1", "my reasoning is user content", 98.0),
                    fixture::assistant(
                        "a1",
                        99.0,
                        200.0,
                        vec![
                            fixture::reasoning("private stored thought", 99.0, 100.0),
                            fixture::text("the answer"),
                        ],
                    ),
                ],
            );
            state.overlays.set_reasoning_visible("ses_1", false);
            let mut renderer = Renderer::new(Theme::new(color, glyph, false));
            let hidden = rendered(&mut renderer, &state);
            assert!(hidden.contains("my reasoning is user content"));
            assert!(hidden.contains("the answer"));
            assert!(!hidden.contains("private stored thought"));
            update(&mut state, Msg::ToggleReasoning);
            let visible = rendered(&mut renderer, &state);
            let rows: Vec<_> = visible.lines().map(str::trim).collect();
            assert!(
                rows.windows(3)
                    .any(|rows| rows == ["private stored thought", "", "the answer"]),
                "{visible}"
            );
        }
    }
}
