mod common;

use common as fixture;
use common::request_zone;
use plasma_protocol::FormInfo;
use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::overlays::{OVERLAY_ROWS, view};
use plasma_tui::runtime::{key_context, request_head};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{Msg, Overlay, update};
use ratatui::text::Line;
use serde_json::json;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const COLORS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];
const GLYPHS: [GlyphTier; 2] = [GlyphTier::Blocks, GlyphTier::Ascii];

fn text(lines: &[Line<'static>]) -> String {
    lines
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

fn question(
    id: &str,
    session: &str,
    asked: f64,
    blocking: bool,
    status: &str,
) -> Result<FormInfo, serde_json::Error> {
    serde_json::from_value(json!({
        "id": id,
        "sessionID": session,
        "title": "Question",
        "metadata": {
            "kind": "question", "blocking": blocking, "asked": asked, "status": status,
            "sessionTitle": "Refactor auth", "agent": "explore"
        },
        "fields": [{
            "type": "string", "key": "q0", "title": format!("Which db for {id}?"),
            "required": true, "custom": true,
            "options": [{ "value": "pg", "label": "pg" }, { "value": "sqlite", "label": "sqlite" }]
        }]
    }))
}

#[test]
fn the_inbox_names_who_asked_when_and_whether_the_asker_waits() -> Test {
    let mut state = fixture::ready();
    state.requests.replace_questions(vec![
        question("q_wait", "ses_1", 1_000.0, true, "open")?,
        question("q_post", "ses_2", 2_000.0, false, "open")?,
        question("q_stale", "ses_3", 3_000.0, false, "expired")?,
    ]);
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Questions,
        },
    );
    for colors in COLORS {
        for glyphs in GLYPHS {
            let theme = Theme::new(colors, glyphs);
            for width in [50u16, 80, 120] {
                let shown = view(&state, 600_000.0, width, theme).ok_or("inbox is open")?;
                assert_eq!(shown.lines.len(), usize::from(OVERLAY_ROWS));
                let rendered = text(&shown.lines);
                for fact in [
                    "Which db for q_wait?",
                    "Which db for q_post?",
                    "Which db for q_stale?",
                ] {
                    assert!(
                        rendered.contains(fact),
                        "{colors:?} {glyphs:?} {width}: {rendered}"
                    );
                }
                if width >= 80 {
                    for fact in ["explore in Refactor auth", "waiting", "stale", "10m ago"] {
                        assert!(
                            rendered.contains(fact),
                            "{fact} at {colors:?} {glyphs:?} {width}: {rendered}"
                        );
                    }
                }
                assert!(!rendered.contains("q_wait\n"), "ids stay out of the rows");
                let footer = text(&[shown.footer.ok_or("a hint row")?]);
                assert!(footer.contains("d dismiss"), "{footer}");
            }
        }
    }
    Ok(())
}

#[test]
fn an_empty_inbox_keeps_its_height_and_says_so() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Questions,
        },
    );
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let shown = view(&state, 5_000.0, 80, theme).ok_or("inbox is open")?;
    assert_eq!(shown.lines.len(), usize::from(OVERLAY_ROWS));
    assert!(text(&shown.lines).contains("no questions waiting"));
    Ok(())
}

#[test]
fn posted_questions_show_a_count_and_never_a_request() -> Test {
    let mut state = fixture::ready();
    state.requests.replace_questions(vec![
        question("q_a", "ses_1", 1_000.0, false, "open")?,
        question("q_b", "ses_2", 2_000.0, false, "open")?,
    ]);
    let scope = state.request_scope();
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    assert!(request_zone(&state.requests, &scope, 80, theme).is_empty());
    assert!(request_head(&state).is_none());
    let ctx = key_context(&state, false);
    assert!(!ctx.form, "a posted question never takes the keys");

    let kinds = |questions| {
        let input = StatusInput {
            questions,
            focused: true,
            ..StatusInput::default()
        };
        layout::fitted_segments(&input, u16::MAX, Theme::default())
            .iter()
            .map(|segment| (segment.kind, segment.text()))
            .collect::<Vec<_>>()
    };
    assert!(kinds(2).contains(&(SegmentKind::Questions, "2 questions".to_string())));
    assert!(kinds(1).contains(&(SegmentKind::Questions, "1 question".to_string())));
    assert!(
        kinds(0)
            .iter()
            .all(|(kind, _)| *kind != SegmentKind::Questions)
    );
    for colors in COLORS {
        for glyphs in GLYPHS {
            let theme = Theme::new(colors, glyphs);
            for width in [30u16, 60, 100] {
                let input = StatusInput {
                    questions: 2,
                    waiting: 1,
                    focused: true,
                    ..StatusInput::default()
                };
                let line = layout::status_line(&input, width, theme).to_string();
                assert!(line.contains("2 questions"), "{colors:?} {width}: {line}");
                assert!(line.contains("1 waiting"), "{colors:?} {width}: {line}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_question_opened_from_the_inbox_shows_who_asked_and_owns_the_keys() -> Test {
    let mut state = fixture::ready();
    state
        .requests
        .replace_questions(vec![question("q_b", "ses_2", 2_000.0, false, "open")?]);
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Questions,
        },
    );
    update(&mut state, Msg::OverlayAccept);
    let scope = state.request_scope();
    assert_eq!(request_head(&state).as_deref(), Some("q_b"));
    assert!(key_context(&state, false).form);
    for colors in COLORS {
        for glyphs in GLYPHS {
            let theme = Theme::new(colors, glyphs);
            let rendered = text(&request_zone(&state.requests, &scope, 80, theme));
            assert!(
                rendered.contains(&format!("{} explore", theme.check()))
                    && rendered.contains("Refactor auth"),
                "{colors:?} {glyphs:?}: {rendered}"
            );
            assert!(rendered.contains("Which db for q_b?"), "{rendered}");
            assert!(!rendered.contains("more waiting"), "{rendered}");
        }
    }

    update(
        &mut state,
        Msg::CancelForm {
            form_id: "q_b".to_string(),
        },
    );
    assert!(request_head(&state).is_none());
    assert!(!key_context(&state, false).form);
    Ok(())
}

#[test]
fn a_pulled_question_replaces_the_home_prompt_and_esc_goes_back() -> Test {
    use plasma_tui::keys::{Action, KeyMap, KeyState};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut state = fixture::ready();
    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert!(state.home_visible());
    state
        .requests
        .replace_questions(vec![question("q_home", "ses_2", 100.0, true, "open")?]);
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Questions,
        },
    );
    update(&mut state, Msg::OverlayAccept);
    let shown = text(&plasma_tui::screen::composer_contents(
        &state,
        90,
        12,
        Theme::new(ColorTier::Mono, GlyphTier::Ascii),
    ));
    assert!(
        shown.contains("Which db for q_home?") && shown.contains("esc back"),
        "{shown}"
    );
    let ctx = key_context(&state, true);
    assert!(!ctx.home && !ctx.home_shown && !ctx.home_selected && !ctx.popup);
    assert_eq!(
        KeyState::default().dispatch(
            KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
            &KeyMap::default(),
            &ctx
        ),
        Some(Action::FormOption(-1))
    );
    assert!(
        update(
            &mut state,
            Msg::CancelForm {
                form_id: "q_home".into()
            }
        )
        .is_empty()
    );
    assert!(request_head(&state).is_none());
    assert!(state.home_visible());
    Ok(())
}
