mod common;

use common as fixture;
use plasma_tui::{
    overlays,
    theme::{ColorTier, GlyphTier, TextRole, Theme},
};
use plasma_tui_core::{Msg, Overlay, update};
use ratatui::style::Modifier;
use serde_json::json;

#[test]
fn search_reads_folded_tool_output_without_mutating_the_transcript()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "message",
            1.0,
            2.0,
            vec![fixture::tool_completed(
                "tool",
                "shell",
                json!({"command":"printf needle"}),
                "hidden needle output",
                1.0,
                2.0,
            )],
        )],
    );
    state.composer.set_draft("keep draft");
    let messages = format!("{:?}", state.transcript.messages("ses_1"));
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Search,
        },
    );
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "needle".into(),
        },
    );
    for colors in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            for width in [12, 40, 80] {
                let shown =
                    overlays::view(&state, 5000.0, width, Theme::new(colors, glyphs, false))
                        .ok_or("search view")?;
                let text = shown
                    .lines
                    .iter()
                    .flat_map(|line| &line.spans)
                    .map(|span| span.content.as_ref())
                    .collect::<String>();
                assert!(text.contains("needle"));
                assert!(
                    shown
                        .lines
                        .iter()
                        .all(|line| line.width() <= usize::from(width))
                );
            }
        }
    }
    update(&mut state, Msg::PopOverlay);
    assert_eq!(state.composer.draft(), "keep draft");
    assert_eq!(
        format!("{:?}", state.transcript.messages("ses_1")),
        messages
    );
    Ok(())
}

fn spans_of<'a>(shown: &'a overlays::OverlayView) -> Vec<(&'a str, ratatui::style::Style)> {
    shown
        .lines
        .iter()
        .flat_map(|line| &line.spans)
        .map(|span| (span.content.as_ref(), span.style))
        .collect()
}

#[test]
fn hits_are_marked_without_colour_and_never_split_a_letter()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::user(
            "m",
            "a\tcafe\u{301} cafe\u{301}\u{1b}[31m x",
            1.0,
        )],
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Search,
        },
    );
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "cafe".into(),
        },
    );
    for colors in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        let theme = Theme::new(colors, GlyphTier::Ascii, false);
        let shown = overlays::view(&state, 5000.0, 40, theme).ok_or("search view")?;
        let spans = spans_of(&shown);
        let current = theme.style(TextRole::MatchCurrent);
        let other = theme.style(TextRole::Match);
        assert_ne!(current, other);
        assert_ne!(other, theme.style(TextRole::Primary));
        assert!(other.add_modifier.contains(Modifier::REVERSED));
        assert!(current.add_modifier.contains(Modifier::UNDERLINED));
        assert!(spans.contains(&("cafe\u{301}", current)), "{colors:?}");
        assert!(spans.contains(&("cafe\u{301}", other)), "{colors:?}");
        let text = spans.iter().map(|(text, _)| *text).collect::<String>();
        assert!(!text.contains('\u{1b}') && !text.contains('\t'));
        assert!(
            text.contains("a   cafe"),
            "tab stops stay aligned: {text:?}"
        );
    }
    Ok(())
}

#[test]
fn the_view_shows_the_selected_hit_and_says_when_a_move_wraps()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = fixture::ready();
    let long = (0..60)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    fixture::load(
        &mut state,
        vec![fixture::user("m", &format!("{long}\nneedle end"), 1.0)],
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Search,
        },
    );
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "needle".into(),
        },
    );
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii, false);
    let shown = overlays::view(&state, 5000.0, 40, theme).ok_or("search view")?;
    let spans = spans_of(&shown);
    assert!(spans.iter().any(|(text, _)| *text == "needle"));
    assert!(spans.iter().all(|(text, _)| !text.contains("line 0")));
    Ok(())
}

#[test]
fn a_move_past_the_last_hit_says_it_wrapped() -> Result<(), Box<dyn std::error::Error>> {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("a", "needle a", 1.0),
            fixture::user("b", "needle b", 2.0),
        ],
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Search,
        },
    );
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "needle".into(),
        },
    );
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii, false);
    let header = |state: &plasma_tui_core::AppState| -> Result<String, Box<dyn std::error::Error>> {
        Ok(overlays::view(state, 5000.0, 60, theme)
            .ok_or("search view")?
            .title)
    };
    assert_eq!(header(&state)?, "search 1 / 2  user");
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(header(&state)?, "search 2 / 2  user");
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(header(&state)?, "search 1 / 2  user  wrapped");
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(header(&state)?, "search 2 / 2  user");
    Ok(())
}
