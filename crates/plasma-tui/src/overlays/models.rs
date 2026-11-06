//! The model picker rows.

use crate::overlays::row_line;
use crate::theme::Theme;
use plasma_tui_core::Row;
use ratatui::text::Line;

/// One row per model, with the context window as the trailing fact.
pub fn lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| row_line(row, index == selected, None, width, theme))
        .collect()
}
