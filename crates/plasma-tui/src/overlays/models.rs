//! The model picker rows.

use crate::layout::clip_line;
use crate::overlays::{marker, row_line};
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{Row, RowState};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// One row per model, with the context window as the trailing fact.
pub fn lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| row_line(row, index == selected, None, width, theme))
        .collect()
}

/// A pick-one list such as `/effort` or `/theme`: the current choice carries
/// a check instead of a state word.
pub fn choice_lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let chosen = index == selected;
            let mut spans = vec![
                Span::styled(marker(chosen, theme), theme.style(TextRole::Primary)),
                Span::styled(
                    sanitise(&row.title),
                    theme.style(TextRole::Primary).add_modifier(if chosen {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
                ),
            ];
            if row.state == RowState::Running {
                spans.push(Span::styled(
                    format!(" {}", theme.check()),
                    theme.style(TextRole::Done),
                ));
            }
            if let Some(detail) = &row.detail {
                spans.push(Span::styled(
                    format!(" {} {}", theme.separator(), one_line(detail)),
                    theme.style(TextRole::Faint),
                ));
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}
