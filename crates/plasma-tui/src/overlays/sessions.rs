//! The recent session tree. Fixed columns keep scan targets aligned.

use super::{marker, state_label};
use crate::layout::{clip_line, measured};
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::RowState;
use plasma_tui_core::overlay::{Row, format_age};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

pub fn lines(
    rows: &[Row],
    selected: usize,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let directory_width = if width >= 68 { (width / 3).min(32) } else { 0 };
    let usage_width = if width >= 92 {
        19
    } else if width >= 51 {
        10
    } else {
        0
    };
    let status_width = 10;
    let title_width = width.saturating_sub(directory_width + usage_width + status_width + 6);
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let selected = i == selected;
            let (label, status_role) = state_label(row.state);
            let role = if row.state == RowState::Running && row.subagent {
                TextRole::ResumedRunning
            } else {
                status_role
            };
            let mut line = Line::from(Span::styled(
                marker(selected, theme),
                theme.style(TextRole::Primary),
            ));
            let depth = row.branches.len();
            let max_depth = usize::from(title_width.saturating_sub(6) / 3);
            let mut tree: String = row
                .branches
                .iter()
                .enumerate()
                .skip(depth.saturating_sub(max_depth))
                .map(|(i, &more)| theme.tree_branch(more, i + 1 == depth))
                .collect();
            if row.resumed {
                tree.push_str("resumed ");
            } else if row.subagent && depth == 0 {
                tree.push_str("agent ");
            }
            let title_role = if selected {
                TextRole::Primary
            } else if row.missing {
                TextRole::Faint
            } else {
                TextRole::Dim
            };
            let title = Span::styled(
                one_line(&row.title),
                theme.style(title_role).add_modifier(if selected {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
            );
            if title_width < 12 {
                line.spans.push(title);
                line.spans
                    .push(Span::styled(format!(" {label}"), theme.style(role)));
                return clip_line(line, width, theme);
            }
            let title = Line::from(vec![
                Span::styled(tree, theme.style(TextRole::Faint)),
                title,
            ]);
            column(&mut line, title, title_width, theme);
            let icon = if row.state == RowState::Running {
                theme.spinner(now)
            } else {
                theme.dotted()
            };
            column(
                &mut line,
                Line::styled(format!("{icon} {label}"), theme.style(role)),
                status_width,
                theme,
            );
            if directory_width > 0 {
                let dir = row.detail.as_deref().map(one_line).unwrap_or_default();
                column(
                    &mut line,
                    Line::styled(
                        short_dir(&dir, usize::from(directory_width), theme.overflow()),
                        theme.style(TextRole::Faint),
                    ),
                    directory_width,
                    theme,
                );
            }
            if usage_width > 0 {
                let age = row
                    .updated
                    .map(|updated| format_age(now, updated))
                    .unwrap_or_default();
                let usage = match row.cost {
                    Some(cost) if cost > 0.0 && usage_width > 10 => format!("${cost:.2}  {age}"),
                    _ => age,
                };
                line.spans
                    .push(Span::styled(usage, theme.style(TextRole::Faint)));
            }
            clip_line(line, width, theme)
        })
        .collect()
}

fn column(line: &mut Line<'static>, value: Line<'static>, width: u16, theme: Theme) {
    let value = clip_line(value, width, theme);
    let pad = usize::from(width).saturating_sub(measured(&value)) + 1;
    line.spans.extend(value.spans);
    line.spans.push(Span::raw(" ".repeat(pad)));
}

/// A directory with `$HOME` written as `~`, cut in the middle past `max` cells.
pub fn short_dir(dir: &str, max: usize, ellipsis: &str) -> String {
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
