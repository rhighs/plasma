//! The `/mcp` list and the failed-server line: every colour and glyph tier.

use plasma_tui::layout::measure;
use plasma_tui::overlays::view;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{Block, BlockId, BlockKind, Msg, Overlay, update};
use std::sync::Arc;

mod common;

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];

fn text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn open(
    servers: serde_json::Value,
) -> Result<plasma_tui_core::AppState, Box<dyn std::error::Error>> {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Mcp,
        },
    );
    update(&mut state, Msg::McpLoaded(serde_json::from_value(servers)?));
    Ok(state)
}

#[test]
fn the_mcp_overlay_lists_state_transport_tools_tokens_and_the_failure()
-> Result<(), Box<dyn std::error::Error>> {
    for tier in TIERS {
        let theme = Theme::new(tier, GlyphTier::Ascii, true);
        let state = open(serde_json::json!([
            {
                "name": "files", "status": { "status": "connected" },
                "transport": "stdio npx", "tools": 14, "tokens": 2324,
                "toolNames": ["mcp__files__read", "mcp__files__write", "mcp__files__list"]
            },
            {
                "name": "gh", "status": { "status": "failed", "error": "401 unauthorized" },
                "transport": "api.githubcopilot.com", "tools": 0, "tokens": 0, "toolNames": []
            },
            { "name": "wip", "status": { "status": "pending" }, "transport": "stdio uvx" },
            { "name": "idle", "status": { "status": "disabled", "error": "set enabled = true to run it" } }
        ]))?;
        let shown = view(&state, 5_000.0, 160, theme).ok_or("the overlay is drawn")?;
        assert_eq!(shown.title, "mcp servers");
        let body: String = shown.lines.iter().map(text).collect::<Vec<_>>().join("\n");
        assert!(
            body.contains("connected · stdio npx · 14 tools (mcp__files__read, mcp__files__write, mcp__files__list, +11) · ~2324 tokens"),
            "{body}"
        );
        assert!(
            body.contains("failed · api.githubcopilot.com · 401 unauthorized"),
            "{body}"
        );
        assert!(body.contains("starting · stdio uvx"), "{body}");
        assert!(
            body.contains("disabled · set enabled = true to run it"),
            "{body}"
        );
        let hint: String = shown
            .footer
            .ok_or("a footer")?
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(hint.contains("connect or disconnect"), "{hint}");
    }
    Ok(())
}

#[test]
fn an_empty_mcp_overlay_says_how_to_add_a_server() -> Result<(), Box<dyn std::error::Error>> {
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii, true);
    let state = open(serde_json::json!([]))?;
    let shown = view(&state, 5_000.0, 120, theme).ok_or("the overlay is drawn")?;
    let body: String = shown.lines.iter().map(text).collect::<Vec<_>>().join("\n");
    assert!(
        body.contains("add [mcp.<name>] to ~/.plasma/config.toml and restart"),
        "{body}"
    );
    Ok(())
}

fn render(theme: Theme, width: u16) -> Vec<ratatui::text::Line<'static>> {
    let block = Arc::new(Block {
        id: BlockId::new("mcpfail_1", 0),
        kind: BlockKind::McpFailed {
            server: "files".into(),
            reason: "cannot start npx: no such file".into(),
        },
        complete: true,
        version: 1,
    });
    let mut renderer = Renderer::new(theme);
    let plan = renderer.plan(&[block], &[], false, 1000.0, width);
    plan.commit
        .into_iter()
        .chain(plan.tail)
        .flat_map(|r| r.lines)
        .collect()
}

#[test]
fn a_failed_server_line_names_it_and_shows_the_reason_as_a_failure() {
    for tier in TIERS {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(tier, glyphs, true);
            let lines = render(theme, 100);
            assert_eq!(lines.len(), 1);
            let t = text(&lines[0]);
            assert!(
                t.contains("mcp files: failed to start: cannot start npx: no such file"),
                "{t}"
            );
            assert_eq!(
                lines[0].spans.last().map(|s| s.style),
                Some(theme.style(TextRole::Failed))
            );
        }
    }
}

#[test]
fn a_narrow_terminal_wraps_the_failure_instead_of_overflowing() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    for l in &render(theme, 24) {
        assert!(measure(&text(l)) <= 24, "{}", text(l));
    }
}
