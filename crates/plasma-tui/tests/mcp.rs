use plasma_tui::layout::measure;
use plasma_tui::overlays::view;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{Block, BlockId, BlockKind, Msg, Overlay, update};
use std::sync::Arc;

mod common;

fn text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn the_mcp_overlay_lists_state_transport_tools_and_the_failure()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Mcp,
        },
    );
    update(&mut state, Msg::McpLoaded(Vec::new()));
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let shown = view(&state, 5_000.0, 160, theme).ok_or("the overlay is drawn")?;
    let body: String = shown.lines.iter().map(text).collect::<Vec<_>>().join("\n");
    assert!(
        body.contains("add a server") && !body.contains("import"),
        "{body}"
    );

    update(
        &mut state,
        Msg::McpLoaded(serde_json::from_value(serde_json::json!([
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
            { "name": "lazy", "status": { "status": "idle" }, "transport": "stdio" },
            { "name": "other", "status": { "status": "novel" }, "transport": "http" }
        ]))?),
    );
    let shown = view(&state, 5_000.0, 160, theme).ok_or("the overlay is drawn")?;
    let body: String = shown.lines.iter().map(text).collect::<Vec<_>>().join("\n");
    assert!(body.contains("14 tools"), "{body}");
    assert!(body.contains("+11"), "{body}");
    assert!(body.contains("401 unauthorized"), "{body}");
    assert!(body.contains("starting"), "{body}");
    assert!(body.contains("idle - stdio"), "{body}");
    assert!(body.contains("unknown - http"), "{body}");
    Ok(())
}

#[test]
fn a_failed_server_line_shows_the_reason_as_a_failure_and_wraps() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let block = Arc::new(Block {
        id: BlockId::new("mcpfail_1", 0),
        kind: BlockKind::McpFailed {
            server: "files".into(),
            reason: "cannot start npx: no such file".into(),
        },
        complete: true,
        version: 1,
    });
    let render = |width: u16| -> Vec<ratatui::text::Line<'static>> {
        let plan =
            Renderer::new(theme).plan(std::slice::from_ref(&block), &[], false, 1000.0, width);
        plan.commit
            .into_iter()
            .chain(plan.tail)
            .flat_map(|r| r.lines)
            .collect()
    };
    let lines = render(100);
    assert_eq!(lines.len(), 1);
    assert!(text(&lines[0]).contains("files"));
    assert!(text(&lines[0]).contains("cannot start npx: no such file"));
    assert_eq!(
        lines[0].spans.last().map(|s| s.style),
        Some(theme.style(TextRole::Failed))
    );
    for l in &render(24) {
        assert!(measure(&text(l)) <= 24, "{}", text(l));
    }
}
