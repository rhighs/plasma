//! The rows of the `/mcp` and `/aclp` add and edit form and of the import checklist.

use crate::layout::clip_line;
use crate::overlays::marker;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{Row, RowState};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

const LABEL: usize = 8;

pub fn form_lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let on = i == selected;
            let head = Span::styled(marker(on, theme), theme.style(TextRole::Primary));
            let detail = row.detail.clone().unwrap_or_default();
            let spans = if row.id == "confirm" {
                let role = match row.state {
                    RowState::Failed => TextRole::Failed,
                    RowState::Running => TextRole::Running,
                    _ => TextRole::Faint,
                };
                vec![
                    head,
                    Span::styled(
                        crate::sanitise::one_line(&row.title),
                        theme
                            .style(if on { TextRole::Primary } else { TextRole::Dim })
                            .add_modifier(if on {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                    Span::styled(
                        format!(" {} ", theme.separator()),
                        theme.style(TextRole::Faint),
                    ),
                    Span::styled(crate::sanitise::one_line(&detail), theme.style(role)),
                ]
            } else {
                let hint = row.state == RowState::Pending;
                let cursor = if on && !detail.ends_with("(space changes)") && !hint {
                    "_"
                } else {
                    ""
                };
                vec![
                    head,
                    Span::styled(
                        format!("{:<LABEL$}", crate::sanitise::one_line(&row.title)),
                        theme.style(if on { TextRole::Primary } else { TextRole::Dim }),
                    ),
                    Span::styled(
                        format!("{}{cursor}", crate::sanitise::one_line(&detail)),
                        theme.style(if hint {
                            TextRole::Faint
                        } else {
                            TextRole::Primary
                        }),
                    ),
                ]
            };
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}

pub fn import_lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let on = i == selected;
            let (mark, role) = match row.state {
                RowState::Completed => ("[x] ", TextRole::Done),
                RowState::Blocked => ("    ", TextRole::Faint),
                _ => ("[ ] ", TextRole::Dim),
            };
            let mut spans = vec![
                Span::styled(marker(on, theme), theme.style(TextRole::Primary)),
                Span::styled(mark, theme.style(role)),
                Span::styled(
                    crate::sanitise::one_line(&row.title),
                    theme
                        .style(if on { TextRole::Primary } else { role })
                        .add_modifier(if on {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ];
            if let Some(d) = &row.detail {
                spans.push(Span::styled(
                    format!(" {} {}", theme.separator(), crate::sanitise::one_line(d)),
                    theme.style(TextRole::Faint),
                ));
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}
