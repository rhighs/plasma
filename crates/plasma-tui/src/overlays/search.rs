use plasma_tui_core::AppState;
use ratatui::text::Line;

use crate::{
    layout::{clip_line, wrap_text},
    sanitise::sanitise,
    theme::{TextRole, Theme},
};

use super::OverlayView;

pub(super) fn view(state: &AppState, width: u16, rows: usize, theme: Theme) -> OverlayView {
    let query = state
        .overlays
        .top_surface()
        .map_or("", |surface| surface.filter());
    let mut lines = Vec::new();
    if let Some(search) = &state.search {
        if query.is_empty() {
            lines.extend(wrap_text(
                "type a literal search. only retained history is searched.",
                width,
                theme.style(TextRole::Faint),
            ));
        } else if let Some(doc) = search.document() {
            lines.push(clip_line(
                Line::styled(
                    format!(
                        "{} / {}  {}",
                        search.selected + 1,
                        search.matches.len(),
                        doc.title
                    ),
                    theme.style(TextRole::Primary),
                ),
                width,
                theme,
            ));
            let text = sanitise(&doc.text);
            let wrapped = wrap_text(&text, width, theme.style(TextRole::Primary));
            let offset = search
                .scroll
                .min(wrapped.len().saturating_sub(rows.saturating_sub(1).max(1)));
            lines.extend(wrapped.into_iter().skip(offset));
        } else {
            lines.extend(wrap_text(
                "no matching retained history.",
                width,
                theme.style(TextRole::Faint),
            ));
        }
    }
    lines.truncate(rows);
    OverlayView {
        title: "search retained history".into(),
        lines,
        footer: Some(clip_line(
            Line::styled(
                "up/down match  pgup/pgdn scroll  esc close",
                theme.style(TextRole::Faint),
            ),
            width,
            theme,
        )),
    }
}
