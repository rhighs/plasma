//! The help sheet and the settings list: section titles, then one row per
//! command, setting or key in two columns.

use crate::layout::clip_line;
use crate::overlays::marker;
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{Row, RowKind};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// The width of the first column.
const COLUMN: usize = 24;

/// One row per entry; a section title is bold and unindented.
pub fn lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let chosen = index == selected;
            if row.kind == RowKind::Header && row.detail.is_none() {
                return clip_line(
                    Line::from(Span::styled(
                        one_line(&row.title),
                        theme.style(TextRole::Dim).add_modifier(Modifier::BOLD),
                    )),
                    width,
                    theme,
                );
            }
            let title = format!("{:<COLUMN$}", one_line(&row.title));
            let mut spans = vec![
                Span::styled(marker(chosen, theme), theme.style(TextRole::Primary)),
                Span::styled(
                    title,
                    theme.style(TextRole::Primary).add_modifier(if chosen {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
                ),
            ];
            if let Some(detail) = &row.detail {
                spans.push(Span::styled(
                    format!(" {}", one_line(detail)),
                    theme.style(TextRole::Faint),
                ));
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}
