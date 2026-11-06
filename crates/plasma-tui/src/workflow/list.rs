//! The across-session workflow list. A run's row leads with its status icon,
//! then its name, elapsed time, agents and tokens; the active session's
//! definitions follow so the same surface launches them.

use crate::layout::measure;
use crate::overlays::row_line;
use crate::sanitise::sanitise;
use crate::theme::{TextRole, Theme};
use crate::workflow::progress::{fit, plain};
use plasma_tui_core::{Row, RowKind, RowState};
use ratatui::text::{Line, Span};

/// One row per run, then one row per definition.
pub fn lines(
    rows: &[Row],
    selected: usize,
    _now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            if row.kind == RowKind::WorkflowDefinition {
                return row_line(row, index == selected, None, width, theme);
            }
            run_line(row, index == selected, usize::from(width), theme)
        })
        .collect()
}

fn run_line(row: &Row, selected: bool, width: usize, theme: Theme) -> Line<'static> {
    let (icon, role) = icon(row.state, theme);
    let pointer = if selected {
        format!("{} ", theme.pointer())
    } else {
        "  ".to_string()
    };
    let mut spans = vec![
        Span::styled(pointer, theme.style(TextRole::Selected)),
        Span::styled(icon.to_string(), theme.style(role)),
        Span::raw(" "),
        Span::styled(
            sanitise(&row.title),
            if selected {
                theme.style(TextRole::Selected)
            } else {
                theme.style(TextRole::Primary)
            },
        ),
    ];
    if let Some(detail) = &row.detail {
        spans.push(Span::styled(
            format!(" {} {}", theme.separator(), sanitise(detail)),
            theme.style(TextRole::Faint),
        ));
    }
    let used: usize = spans.iter().map(|span| measure(&span.content)).sum();
    Line::from(fit(spans, used.min(width), theme))
}

/// A run's status icon: queued or paused rings, a running dot, a tick for a
/// completed run and a cross for one that failed or was stopped.
fn icon(state: RowState, theme: Theme) -> (&'static str, TextRole) {
    match state {
        RowState::Running => (theme.dot(), TextRole::Faint),
        RowState::Completed => (theme.tick(), TextRole::Done),
        RowState::Failed | RowState::TimedOut | RowState::Cancelled | RowState::Interrupted => {
            (theme.heavy_cross(), TextRole::Failed)
        }
        _ => (theme.ring(), TextRole::Faint),
    }
}

/// The plain text of a list row, for snapshot tests.
pub fn text(line: &Line<'static>) -> String {
    plain(line)
}
