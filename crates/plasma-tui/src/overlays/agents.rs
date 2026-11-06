//! The child-session overlay.

use crate::overlays::row_line;
use crate::theme::Theme;
use plasma_tui_core::Row;
use ratatui::text::Line;

/// One row per child session, with cost as the trailing fact.
pub fn lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let cost = row
                .cost
                .filter(|cost| *cost > 0.0)
                .map(|cost| format!(" ${cost:.2}"));
            row_line(row, index == selected, cost, width, theme)
        })
        .collect()
}
