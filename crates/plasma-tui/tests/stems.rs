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
                      "enabled": true, "dir": "/w", "file": "/h/tidy.md", "model": "varco/glm-5.3",
                      "instructions": "Tidy the repo.\nThen report.",
                      "last": { "sessionID": "s", "started": 400_000, "trigger": "schedule", "status": "stop" } },
                    { "name": "weekly", "enabled": false, "schedule": "0 9 * * 1", "dir": "/w", "file": "/h/w.md" },
                    { "name": "nightly", "enabled": true, "dir": "/w", "file": "/h/n.md",
                      "last": { "sessionID": "t", "started": 900_000, "trigger": "schedule",
                                "status": "running", "running": true } },
                    { "name": "bad", "enabled": false, "dir": "", "file": "/h/b.md", "error": "unknown key x" }
                ]))?),
            );
            let narrow = view(&state, 1_000_000.0, 60, theme).ok_or("the overlay is drawn")?;
            let body: String = narrow.lines.iter().map(text).collect::<Vec<_>>().join("\n");
            assert!(body.contains("ok · 0 3 * * * · next in 5m"), "{body}");
            assert!(body.contains("error · unknown key x"), "{body}");

            let shown = view(&state, 1_000_000.0, 160, theme).ok_or("the overlay is drawn")?;
            assert_eq!(shown.title, "stems");
            assert_eq!(shown.lines.len(), 12);
            let body: String = shown.lines.iter().map(text).collect::<Vec<_>>().join("\n");
            let sep = theme.separator();
            for fact in [
                format!("tidy {sep} ok"),
                format!("weekly {sep} paused"),
                format!("nightly {sep} running"),
                format!("bad {sep} error"),
                format!("schedule  0 3 * * * {sep} next in 5m"),
                "model     varco/glm-5.3".to_owned(),
                "dir       /w".to_owned(),
                format!("last run  stop {sep} schedule"),
                "Tidy the repo.".to_owned(),
                "Then report.".to_owned(),
            ] {
                assert!(body.contains(&fact), "{fact}: {body}");
            }
            let hint: String = shown
                .footer
                .ok_or("a footer")?
                .spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect();
            assert!(
                hint.contains("n new, r run, p pause, m model, d delete"),
                "{hint}"
            );
        }
    }
    Ok(())
}
