mod common;

use common as fixture;
use plasma_tui::{
    overlays,
    theme::{ColorTier, GlyphTier, Theme},
};
use plasma_tui_core::{Msg, Overlay, update};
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
