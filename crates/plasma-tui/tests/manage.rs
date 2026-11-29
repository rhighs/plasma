//! The `/mcp` add form and import list.

use plasma_tui::overlays::view_in;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{AppState, Msg, Overlay, update};

mod common;

const FAKE: &str = "fake-secret-88";

type R = Result<(), Box<dyn std::error::Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
}

fn body(state: &AppState, theme: Theme) -> Result<String, Box<dyn std::error::Error>> {
    let v = view_in(state, 5_000.0, 120, 24, theme).ok_or("the overlay is drawn")?;
    Ok(v.lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn opened() -> AppState {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Mcp,
        },
    );
    update(&mut state, Msg::McpLoaded(Vec::new()));
    state
}

#[test]
fn the_form_masks_a_typed_secret_in_every_tier_and_shows_a_refusal() -> R {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Ascii, GlyphTier::Blocks] {
            let theme = Theme::new(color, glyph);
            let mut state = opened();
            update(&mut state, Msg::OverlayKey { key: 'a' });
            for value in "end".chars() {
                update(&mut state, Msg::FormInsert { value });
            }
            for _ in 0..3 {
                update(&mut state, Msg::OverlayAccept);
            }
            for value in format!("Authorization=Bearer {FAKE}").chars() {
                update(&mut state, Msg::FormInsert { value });
            }
            let shown = body(&state, theme)?;
            assert!(
                !shown.contains(FAKE) && !shown.contains("Bearer"),
                "{shown}"
            );
            assert!(shown.contains("Authorization="), "{shown}");
            assert!(shown.contains("[mcp.end]"), "{shown}");
            update(
                &mut state,
                Msg::ManageFailed {
                    message: "url must start with http".into(),
                },
            );
            let shown = body(&state, theme)?;
            assert!(shown.contains("url must start with http"), "{shown}");
            assert!(!shown.contains(FAKE));
        }
    }
    Ok(())
}

#[test]
fn the_import_list_marks_picks_and_notes_skipped_rows() -> R {
    let mut state = opened();
    update(&mut state, Msg::OverlayKey { key: 'i' });
    update(
        &mut state,
        Msg::McpCandidates(serde_json::from_value(serde_json::json!([
            { "id": "codex:a", "source": "codex", "name": "a", "skip": true, "note": "already configured" },
            { "id": "opencode:b", "source": "opencode", "name": "b", "skip": false }
        ]))?),
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    update(&mut state, Msg::OverlayKey { key: ' ' });
    let shown = body(&state, theme())?;
    assert!(
        shown.contains(&format!("{} opencode b", theme().checkbox(true))),
        "{shown}"
    );
    assert!(shown.contains("already configured"), "{shown}");
    Ok(())
}
