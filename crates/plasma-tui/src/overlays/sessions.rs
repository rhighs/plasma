//! The session switcher rows: state, cost and last activity.

use crate::overlays::{marker, row_line, state_label};
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{Row, format_age};
use ratatui::text::{Line, Span};

/// One row per session. The active session has no special marker: the state
/// hue and the trailing activity are the facts the operator needs.
pub fn lines(
    rows: &[Row],
    selected: usize,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let max = usize::from(width / 2).max(16);
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let mut row = row.clone();
            row.detail = row.detail.map(|dir| short_dir(&dir, max, theme.ellipsis()));
            let row = &row;
            let cost = row
                .cost
                .filter(|cost| *cost > 0.0)
                .map(|cost| format!(" ${cost:.2}"))
                .unwrap_or_default();
            let age = row
                .updated
                .map(|updated| format_age(now, updated))
                .filter(|age| !age.is_empty())
                .map(|age| format!(" {} {age}", theme.separator()))
                .unwrap_or_default();
            row_line(
                row,
                index == selected,
                Some(format!("{cost}{age}")),
                width,
                theme,
            )
        })
        .collect()
}

/// The selected row's summary, used by the status line while the switcher is
/// open so the same facts never appear twice.
pub fn summary(row: &Row, theme: Theme) -> Line<'static> {
    let (label, role) = state_label(row.state);
    Line::from(vec![
        Span::styled(marker(true, theme), theme.style(TextRole::Primary)),
        Span::styled(row.title.clone(), theme.style(TextRole::Primary)),
        Span::styled(format!(" {label}"), theme.style(role)),
    ])
}

/// A directory with `$HOME` written as `~`, cut in the middle past `max` cells.
fn short_dir(dir: &str, max: usize, ellipsis: &str) -> String {
    let home = std::env::var("HOME").ok().filter(|home| !home.is_empty());
    let dir = match home.as_deref().and_then(|home| dir.strip_prefix(home)) {
        Some("") => "~".to_string(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => dir.to_string(),
    };
    let chars: Vec<char> = dir.chars().collect();
    if chars.len() <= max {
        return dir;
    }
    let keep = max.saturating_sub(1);
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}{ellipsis}{end}")
}
