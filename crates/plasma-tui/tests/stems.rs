//! The `/stem` list: every colour and glyph tier.

use plasma_tui::overlays::view;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{Msg, Overlay, update};

mod common;

fn text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn the_stem_overlay_lists_state_schedule_next_run_and_its_keys()
-> Result<(), Box<dyn std::error::Error>> {
    for tier in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Ascii, GlyphTier::Blocks] {
            let theme = Theme::new(tier, glyphs, true);
            let mut state = common::ready();
            update(&mut state, Msg::Tick { now: 1_000_000.0 });
            update(
                &mut state,
                Msg::PushOverlay {
                    overlay: Overlay::Stems,
                },
            );
            update(
                &mut state,
                Msg::StemsLoaded(serde_json::from_value(serde_json::json!([
                    { "name": "tidy", "description": "tidy up", "schedule": "0 3 * * *", "next": 1_300_000,
                      "enabled": true, "dir": "/w", "file": "/h/tidy.md",
                      "last": { "sessionID": "s", "started": 400_000, "trigger": "schedule", "status": "stop" } },
                    { "name": "weekly", "enabled": false, "schedule": "0 9 * * 1", "dir": "/w", "file": "/h/w.md" },
                    { "name": "nightly", "enabled": true, "dir": "/w", "file": "/h/n.md",
                      "last": { "sessionID": "t", "started": 900_000, "trigger": "schedule",
                                "status": "running", "running": true, "approval": true } },
                    { "name": "bad", "enabled": false, "dir": "", "file": "/h/b.md", "error": "unknown key x" }
                ]))?),
            );
            let shown = view(&state, 1_000_000.0, 160, theme).ok_or("the overlay is drawn")?;
            assert_eq!(shown.title, "stems");
            let body: String = shown.lines.iter().map(text).collect::<Vec<_>>().join("\n");
            assert!(body.contains("ok · 0 3 * * * · next in 5m"), "{body}");
            assert!(body.contains("paused · 0 9 * * 1"), "{body}");
            assert!(body.contains("needs approval"), "{body}");
            assert!(body.contains("error · unknown key x"), "{body}");
            let hint: String = shown
                .footer
                .ok_or("a footer")?
                .spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect();
            assert!(hint.contains("n new, r run, p pause, d delete"), "{hint}");
        }
    }
    Ok(())
}

#[test]
fn the_status_line_counts_stems_waiting_for_approval_at_every_tier() {
    use plasma_tui::layout::{self, StatusInput};
    let input = |n| StatusInput {
        stem_approvals: n,
        focused: true,
        ..StatusInput::default()
    };
    assert!(
        layout::status_segments(&input(0))
            .iter()
            .all(|s| !s.text().contains("stem"))
    );
    let one = layout::status_segments(&input(1));
    let two = layout::status_segments(&input(2));
    assert!(one.iter().any(|s| s.text() == "1 stem needs approval"));
    assert!(two.iter().any(|s| s.text() == "2 stems need approval"));
    assert_eq!(
        two.iter()
            .find(|s| s.text().contains("stems"))
            .map(|s| s.parts[0].role),
        Some(plasma_tui::theme::TextRole::Waiting)
    );
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph, true);
            let line: String = layout::status_line(&input(2), 80, theme)
                .spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect();
            assert!(
                line.contains("2 stems need approval"),
                "{color:?} {glyph:?}: {line}"
            );
        }
    }
}
