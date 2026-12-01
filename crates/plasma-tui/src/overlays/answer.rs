//! Wrapped text lines for the `/goal` overlay, scrolled by the selection.

use crate::layout::wrap_text;
use crate::overlays::scrolled_in;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{Row, RowKind};
use ratatui::style::Modifier;
use ratatui::text::Line;

pub fn lines(
    rows: &[Row],
    scroll: usize,
    width: u16,
    height: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let wrapped: Vec<Line<'static>> = rows
        .iter()
        .flat_map(|row| {
            let style = if row.kind == RowKind::Header {
                theme.style(TextRole::Dim).add_modifier(Modifier::BOLD)
            } else {
                theme.style(TextRole::Primary)
            };
            wrap_text(&row.title, width, style)
        })
        .collect();
    scrolled_in(wrapped, scroll, height).0
}
