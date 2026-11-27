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
/// a check instead of a state word, with a fixed label column so details align.
pub fn choice_lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    const LABEL_COL: usize = 16;
    let fixed = usize::from(width) >= LABEL_COL + 10;
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let chosen = index == selected;
            let title = sanitise(&row.title);
            let check = (row.state == RowState::Running).then(|| format!(" {}", theme.check()));
            let check_w = check.as_deref().map_or(0, crate::layout::measure);
            let mut spans = vec![Span::styled(
                marker(chosen, theme),
                theme.style(TextRole::Primary),
            )];
            let title_style = theme.style(TextRole::Primary).add_modifier(if chosen {
                Modifier::BOLD
            } else {
                Modifier::empty()
            });
            if fixed {
                let room = LABEL_COL.saturating_sub(check_w);
                let fitted = crate::layout::fit_end(&title, room, theme.overflow());
                let used = crate::layout::measure(&fitted) + check_w;
                spans.push(Span::styled(fitted, title_style));
                if let Some(check) = check {
                    spans.push(Span::styled(check, theme.style(TextRole::Done)));
                }
                if let Some(detail) = &row.detail {
                    let pad = LABEL_COL.saturating_sub(used);
                    spans.push(Span::raw(" ".repeat(pad + 2)));
                    spans.push(Span::styled(one_line(detail), theme.style(TextRole::Faint)));
                }
            } else {
                spans.push(Span::styled(title, title_style));
                if let Some(check) = check {
                    spans.push(Span::styled(check, theme.style(TextRole::Done)));
                }
                if let Some(detail) = &row.detail {
                    spans.push(Span::styled(
                        format!("  {}", one_line(detail)),
                        theme.style(TextRole::Faint),
                    ));
                }
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}
