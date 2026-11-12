use super::{OverlayView, pad};
use crate::layout::clip_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{AppState, Overlay};
use ratatui::text::{Line, Span};

pub fn view(state: &AppState, tab: usize, width: u16, theme: Theme) -> OverlayView {
    let names = ["Overview", "Context", "Tools", "Servers"];
    let tabs = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            Span::styled(
                format!(" {name} "),
                theme.style(if i == tab {
                    TextRole::Selected
                } else {
                    TextRole::Faint
                }),
            )
        })
        .collect::<Vec<_>>();
    let mut lines = vec![Line::from(tabs), Line::default()];
    let footer = state.footer();
    let mut body = Vec::new();
    match tab {
        0 => {
            body.push(format!(
                "Session: {}",
                state.active_session().unwrap_or("none")
            ));
            body.push(format!(
                "Agent / model (active or next): {}",
                footer.model.as_deref().unwrap_or("unavailable")
            ));
            if state
                .active_session()
                .is_some_and(|id| state.sessions.get(id).is_some())
            {
                body.push(format!(
                    "Session summary tokens: {} input / {} output",
                    footer.input, footer.output
                ));
                body.push(format!(
                    "Session cost: {}",
                    footer.cost.map_or_else(
                        || "unavailable or zero".to_string(),
                        |cost| format!("${cost:.4}")
                    )
                ));
            } else {
                body.push(
                    if state.active_session().is_some() {
                        "Session usage and cost: unavailable (summary not loaded)"
                    } else {
                        "Session usage and cost: unavailable (no active session)"
                    }
                    .to_string(),
                );
            }
            body.push(format!(
                "MCP servers: {}",
                if state.catalog.mcp.loaded {
                    state.catalog.mcp.items.len().to_string()
                } else {
                    "unavailable".to_string()
                }
            ));
        }
        1 => {
            if state.active_session().is_none() {
                body.push("Context usage unavailable (no active session).".to_string());
            } else if let Some(window) = footer.context.window.filter(|window| *window > 0) {
                let percent = footer.context.percent().unwrap_or(0.0);
                let filled = (percent / 10.0).round().clamp(0.0, 10.0) as usize;
                body.push(format!(
                    "Context: {percent:.0}%  {} / {} tokens",
                    footer.context.used, window
                ));
                body.push(format!("{}{}", "█".repeat(filled), "░".repeat(10 - filled)));
            } else {
                body.push("Context usage unavailable (window unknown).".to_string());
            }
            body.push(
                "Usage reflects the latest assistant step, not a category breakdown.".to_string(),
            );
        }
        2 => {
            body.push("Tool inventory and per-tool usage are unavailable.".to_string());
            body.push("MCP connection status is available under Servers.".to_string());
        }
        _ => {
            let mcp = &state.catalog.mcp;
            if mcp.loading {
                body.push("Loading MCP servers…".to_string());
            }
            if let Some(error) = &mcp.error {
                body.push(format!("MCP status error: {error}"));
            }
            if mcp.loaded {
                if mcp.items.is_empty() {
                    body.push("No MCP servers configured.".to_string());
                }
                let selected = state.overlays.top_surface().map_or(0, |s| s.selected());
                let start = selected.saturating_sub(8);
                for server in mcp.items.iter().skip(start).take(9) {
                    let mut text = format!("{}  ·  {}", server.name, server.status.status);
                    if let Some(error) = &server.status.error {
                        text.push_str(&format!(" · {error}"));
                    }
                    body.push(text);
                }
                if mcp.items.len() > 9 {
                    body.push(format!(
                        "Server {} of {} · ↑/↓ scroll",
                        selected + 1,
                        mcp.items.len()
                    ));
                }
            } else if !mcp.loading && mcp.error.is_none() {
                body.push("MCP status unavailable.".to_string());
            }
        }
    }
    lines.extend(body.into_iter().map(|s| {
        clip_line(
            Line::from(Span::styled(s, theme.style(TextRole::Primary))),
            width,
            theme,
        )
    }));
    pad(&mut lines);
    OverlayView {
        title: Overlay::Inspect.title().to_string(),
        lines,
        footer: Some(Line::from(Span::styled(
            "left/right or tab/shift-tab tabs · esc close",
            theme.style(TextRole::Faint),
        ))),
    }
}
