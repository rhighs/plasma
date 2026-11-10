//! The `/mcp` and `/aclp` add form, delete hint and import list: every colour and glyph tier.

use plasma_tui::overlays::view;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{AppState, Msg, Overlay, update};

mod common;

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];
const GLYPHS: [GlyphTier; 2] = [GlyphTier::Ascii, GlyphTier::Blocks];
const FAKE: &str = "fake-secret-88";

type R = Result<(), Box<dyn std::error::Error>>;

fn text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn shown(
    state: &AppState,
    theme: Theme,
) -> Result<(String, String, String), Box<dyn std::error::Error>> {
    let v = view(state, 5_000.0, 120, theme).ok_or("the overlay is drawn")?;
    let body = v.lines.iter().map(text).collect::<Vec<_>>().join("\n");
    let foot: String = v
        .footer
        .ok_or("a footer")?
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    Ok((v.title, body, foot))
}

fn opened(overlay: Overlay) -> Result<AppState, Box<dyn std::error::Error>> {
    let mut state = common::ready();
    update(&mut state, Msg::PushOverlay { overlay });
    update(&mut state, Msg::McpLoaded(Vec::new()));
    update(&mut state, Msg::AclpLoaded(Vec::new()));
    Ok(state)
}

#[test]
fn the_empty_lists_offer_their_actions_and_the_keys() -> R {
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs, true);
            let mut state = opened(Overlay::Mcp)?;
            update(
                &mut state,
                Msg::McpCandidates(vec![serde_json::from_value(serde_json::json!({
                    "id": "endurance:endurance", "source": "endurance", "name": "endurance", "skip": false
                }))?]),
            );
            let (title, body, foot) = shown(&state, theme)?;
            assert_eq!(title, "mcp servers");
            assert!(
                body.contains("add a server")
                    && body.contains("import")
                    && body.contains("Endurance"),
                "{body}"
            );
            assert!(
                foot.contains("a add")
                    && foot.contains("e edit")
                    && foot.contains("d delete")
                    && foot.contains("i import"),
                "{foot}"
            );
            let state = opened(Overlay::Aclp)?;
            let (_, body, foot) = shown(&state, theme)?;
            assert!(body.contains("add a server"), "{body}");
            assert!(foot.contains("a add") && foot.contains("t test"), "{foot}");
        }
    }
    Ok(())
}

#[test]
fn the_form_shows_the_target_masks_a_typed_secret_and_shows_a_refusal() -> R {
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs, true);
            let mut state = opened(Overlay::Mcp)?;
            update(&mut state, Msg::OverlayKey { key: 'a' });
            for value in "end".chars() {
                update(&mut state, Msg::FormInsert { value });
            }
            update(&mut state, Msg::OverlayAccept);
            update(&mut state, Msg::OverlayAccept);
            update(&mut state, Msg::OverlayAccept);
            for value in format!("Authorization=Bearer {FAKE}").chars() {
                update(&mut state, Msg::FormInsert { value });
            }
            let (title, body, foot) = shown(&state, theme)?;
            assert_eq!(title, "add mcp server");
            assert!(!body.contains(FAKE) && !body.contains("Bearer"), "{body}");
            assert!(body.contains("Authorization="), "{body}");
            assert!(
                body.contains("will write [mcp.end] to ~/.plasma/config.toml"),
                "{body}"
            );
            assert!(foot.contains("space changes"), "{foot}");
            update(
                &mut state,
                Msg::ManageFailed {
                    message: "url must start with http".into(),
                },
            );
            let (_, body, _) = shown(&state, theme)?;
            assert!(body.contains("url must start with http"), "{body}");
            assert!(!body.contains(FAKE));
        }
    }
    Ok(())
}

#[test]
fn the_import_list_marks_picks_and_dims_skipped_rows() -> R {
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs, true);
            let mut state = opened(Overlay::Mcp)?;
            update(&mut state, Msg::OverlayKey { key: 'i' });
            update(
                &mut state,
                Msg::McpCandidates(serde_json::from_value(serde_json::json!([
                    { "id": "codex:a", "source": "codex", "name": "a", "skip": true, "note": "already configured" },
                    { "id": "claude:b", "source": "claude", "name": "b", "skip": false }
                ]))?),
            );
            update(&mut state, Msg::OverlayMove { delta: 1 });
            update(&mut state, Msg::OverlayKey { key: ' ' });
            let (title, body, foot) = shown(&state, theme)?;
            assert_eq!(title, "import mcp servers");
            assert!(
                body.contains("[x] claude b")
                    && body.contains("codex a")
                    && body.contains("already configured"),
                "{body}"
            );
            assert!(foot.contains("space marks"), "{foot}");
        }
    }
    Ok(())
}

#[test]
fn inspect_renders_all_tabs_without_a_session() -> R {
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs, true);
            let mut state = AppState::default();
            update(
                &mut state,
                Msg::PushOverlay {
                    overlay: Overlay::Inspect,
                },
            );
            update(&mut state, Msg::McpLoaded(Vec::new()));
            let (_, body, foot) = shown(&state, theme)?;
            assert!(body.contains("no active session"), "{body}");
            assert!(foot.contains("tab/shift-tab"), "{foot}");
            for expected in [
                "no active session",
                "Tool inventory",
                "No MCP servers configured",
            ] {
                update(&mut state, Msg::OverlaySideways { delta: 1 });
                let (_, body, _) = shown(&state, theme)?;
                assert!(body.contains(expected), "{body}");
            }
        }
    }
    Ok(())
}
