mod common;

use common as fixture;
use plasma_protocol::SessionMessage;
use plasma_tui::{
    runtime::fullscreen_tail,
    theme::{ColorTier, GlyphTier, Theme},
    transcript::Renderer,
};
use plasma_tui_core::{AppState, Msg, Overlay, ScreenMode, update};
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const ROWS: usize = 10;

fn theme() -> Theme {
    Theme::new(ColorTier::Mono, GlyphTier::Ascii, false)
}

fn conversation(from: usize, to: usize) -> Vec<SessionMessage> {
    (from..to)
        .flat_map(|turn| {
            let at = 1_000.0 + turn as f64 * 10.0;
            let ask = if turn == 3 {
                "question needle".to_string()
            } else {
                format!("question {turn}")
            };
            [
                fixture::user(&format!("msg_u{turn}"), &ask, at),
                fixture::assistant(
                    &format!("msg_a{turn}"),
                    at + 1.0,
                    at + 2.0,
                    vec![fixture::text(&format!("answer {turn}"))],
                ),
            ]
        })
        .collect()
}

fn rows(renderer: &mut Renderer, state: &mut AppState, width: u16) -> Vec<String> {
    fullscreen_tail(renderer, state, 5_000.0, width, ROWS, theme())
        .lines
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn command(state: &mut AppState, text: &str) {
    state.composer.set_draft(text);
    update(state, Msg::SubmitPrompt);
}

fn search_and_accept(state: &mut AppState, query: &str) {
    command(state, "/search");
    assert_eq!(state.overlays.top(), Some(Overlay::Search));
    update(
        state,
        Msg::OverlayFilter {
            filter: query.into(),
        },
    );
    update(state, Msg::OverlayAccept);
}

#[test]
fn enter_scrolls_to_the_hit_and_return_goes_back_while_output_streams() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(0, 30));
    let mut renderer = Renderer::new(theme());
    assert!(
        rows(&mut renderer, &mut state, 80)
            .join("\n")
            .contains("answer 29")
    );
    search_and_accept(&mut state, "needle");
    assert!(state.overlays.is_empty());
    let shown = rows(&mut renderer, &mut state, 80);
    assert!(shown[0].contains("question needle"), "{shown:?}");
    assert!(!state.scroll.following());
    assert_eq!(state.reading.len(), 1);
    assert!(state.notice.as_ref().is_some_and(|n| !n.error));

    fixture::load(&mut state, conversation(0, 40));
    let shown = rows(&mut renderer, &mut state, 80);
    assert!(
        shown[0].contains("question needle"),
        "pinned while it grows"
    );

    let narrow = rows(&mut renderer, &mut state, 30);
    assert!(narrow[0].contains("question needle"), "{narrow:?}");

    command(&mut state, "/return");
    let back = rows(&mut renderer, &mut state, 80);
    assert!(back.join("\n").contains("answer 39"), "{back:?}");
    assert!(state.reading.is_empty());
    Ok(())
}

#[test]
fn return_restores_the_row_the_reader_was_on() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(0, 30));
    let mut renderer = Renderer::new(theme());
    rows(&mut renderer, &mut state, 80);
    update(&mut state, Msg::ScrollTranscript { delta: -20 });
    let origin = rows(&mut renderer, &mut state, 80);
    search_and_accept(&mut state, "needle");
    let shown = rows(&mut renderer, &mut state, 80);
    assert!(shown[0].contains("question needle"));
    command(&mut state, "/return");
    assert_eq!(rows(&mut renderer, &mut state, 80), origin);
    Ok(())
}

#[test]
fn a_pruned_origin_is_reported_and_nothing_moves() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(0, 30));
    let mut renderer = Renderer::new(theme());
    rows(&mut renderer, &mut state, 80);
    update(&mut state, Msg::ScrollTranscript { delta: -1000 });
    let origin = rows(&mut renderer, &mut state, 80);
    assert!(origin[0].contains("question 0"), "{origin:?}");
    search_and_accept(&mut state, "needle");
    rows(&mut renderer, &mut state, 80);
    assert_eq!(state.reading.len(), 1);
    fixture::load(&mut state, conversation(2, 30));
    let before = rows(&mut renderer, &mut state, 80);
    command(&mut state, "/return");
    let after = rows(&mut renderer, &mut state, 80);
    assert_eq!(before, after);
    let notice = state.notice.as_ref().ok_or("notice")?;
    assert!(
        notice.error && notice.text.contains("no longer retained"),
        "{notice:?}"
    );
    command(&mut state, "/return");
    assert_eq!(
        state.notice.as_ref().map(|n| n.text.as_str()),
        Some("no reading position to return to")
    );
    Ok(())
}

#[test]
fn inline_keeps_the_read_only_view_and_a_session_switch_clears_the_stack() -> Test {
    let mut state = fixture::ready();
    state.screen = ScreenMode::Inline;
    fixture::load(&mut state, conversation(0, 30));
    search_and_accept(&mut state, "needle");
    assert_eq!(state.overlays.top(), Some(Overlay::Search));
    assert!(state.jump.is_none() && state.reading.is_empty());

    state.screen = ScreenMode::Fullscreen;
    update(&mut state, Msg::OverlayAccept);
    assert!(state.jump.is_some());
    let mut renderer = Renderer::new(theme());
    rows(&mut renderer, &mut state, 80);
    assert_eq!(state.reading.len(), 1);
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_string(),
        },
    );
    assert!(state.reading.is_empty());
    Ok(())
}

#[test]
fn a_hit_inside_a_grouped_tool_run_jumps_to_the_group() -> Test {
    let mut state = fixture::ready();
    let call = |id: &str, out: &str, at: f64| {
        fixture::tool_completed(id, "shell", serde_json::json!({}), out, at, at + 1.0)
    };
    let mut msgs = conversation(0, 30);
    msgs.push(fixture::assistant(
        "msg_t1",
        2_000.0,
        2_005.0,
        vec![call("c1", "first output", 2_000.0)],
    ));
    msgs.push(fixture::assistant(
        "msg_t2",
        2_010.0,
        2_015.0,
        vec![call("c2", "second zebra output", 2_010.0)],
    ));
    fixture::load(&mut state, msgs);
    let mut renderer = Renderer::new(theme());
    rows(&mut renderer, &mut state, 80);
    search_and_accept(&mut state, "zebra");
    rows(&mut renderer, &mut state, 80);
    let notice = state.notice.as_ref().ok_or("notice")?;
    assert!(!notice.error, "{notice:?}");
    assert_eq!(state.reading.len(), 1);
    Ok(())
}
