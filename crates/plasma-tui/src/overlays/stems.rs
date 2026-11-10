//! The `/stem` list beside the selected stem's definition and last run.

use super::{OVERLAY_ROWS, marker, row_line, state_label};
use crate::layout::{clip_line, measured};
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use plasma_protocol::StemInfo;
use plasma_tui_core::{AppState, Row, format_age, format_in, stem_state};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// Below this width the list keeps one row per stem with its summary.
const SPLIT_MIN: u16 = 72;

pub fn lines(
    state: &AppState,
    rows: &[Row],
    selected: usize,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    if width < SPLIT_MIN {
        return rows
            .iter()
            .enumerate()
            .map(|(i, row)| row_line(row, i == selected, None, width, theme))
            .collect();
    }
    let left = (width * 2 / 5).clamp(24, 40);
    let right = width.saturating_sub(left + 3);
    let find = |row: &Row| state.catalog.stems.items.iter().find(|s| s.name == row.id);
    let list: Vec<Line<'static>> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| match find(row) {
            Some(s) => item(s, i == selected, left, theme),
            None => row_line(row, i == selected, None, left, theme),
        })
        .collect();
    let detail = match rows.get(selected) {
        Some(row) => match find(row) {
            Some(s) => detail(state, s, right, theme),
            None => row
                .detail
                .iter()
                .map(|d| text(d, TextRole::Faint, right, theme))
                .collect(),
        },
        None => Vec::new(),
    };
    (0..usize::from(OVERLAY_ROWS))
        .map(|i| {
            let mut spans = pad(list.get(i).cloned().unwrap_or_default(), left, theme).spans;
            spans.push(Span::styled(
                format!(" {} ", theme.pipe()),
                theme.style(TextRole::Faint),
            ));
            spans.extend(detail.get(i).cloned().unwrap_or_default().spans);
            Line::from(spans)
        })
        .collect()
}

fn item(s: &StemInfo, selected: bool, width: u16, theme: Theme) -> Line<'static> {
    let (st, label) = stem_state(s);
    let name = theme.style(if selected {
        TextRole::Primary
    } else {
        TextRole::Dim
    });
    clip_line(
        Line::from(vec![
            Span::styled(marker(selected, theme), theme.style(TextRole::Primary)),
            Span::styled(
                sanitise(&s.name),
                if selected {
                    name.add_modifier(Modifier::BOLD)
                } else {
                    name
                },
            ),
            Span::styled(
                format!(" {} ", theme.separator()),
                theme.style(TextRole::Faint),
            ),
            Span::styled(label, theme.style(state_label(st).1)),
        ]),
        width,
        theme,
    )
}

fn detail(state: &AppState, s: &StemInfo, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let now = state.connection.now();
    let sep = format!(" {} ", theme.separator());
    let (st, label) = stem_state(s);
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled(
                sanitise(&s.name),
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            ),
            Span::styled(sep.clone(), theme.style(TextRole::Faint)),
            Span::styled(label, theme.style(state_label(st).1)),
        ]),
        width,
        theme,
    )];
    if !s.description.is_empty() {
        out.push(text(&s.description, TextRole::Dim, width, theme));
    }
    if let Some(e) = &s.error {
        out.push(field("error", e, TextRole::Failed, width, theme));
        out.push(field("file", &s.file, TextRole::Dim, width, theme));
        return out;
    }
    let mut when = s.schedule.clone().unwrap_or_else(|| "manual".to_owned());
    if let Some(next) = s.next {
        when.push_str(&format!("{sep}next {}", format_in(now, next as f64)));
    }
    out.push(field("schedule", &when, TextRole::Primary, width, theme));
    if !s.triggers.is_empty() {
        out.push(field(
            "triggers",
            &s.triggers.join(", "),
            TextRole::Primary,
            width,
            theme,
        ));
    }
    out.push(match &s.model {
        Some(m) => field("model", m, TextRole::Primary, width, theme),
        None => field("model", "server default", TextRole::Faint, width, theme),
    });
    out.push(field("dir", &s.dir, TextRole::Dim, width, theme));
    if let Some(c) = &s.check {
        out.push(field("check", c, TextRole::Dim, width, theme));
    }
    if let Some(r) = &s.last {
        let mut last = format!("{}{sep}{}", r.status, r.trigger);
        let age = format_age(now, r.started as f64);
        if !age.is_empty() {
            last.push_str(&format!("{sep}{age}"));
        }
        if let Some(why) = &r.reason {
            last.push_str(&format!("{sep}{why}"));
        }
        out.push(field("last run", &last, TextRole::Dim, width, theme));
    }
    let body: Vec<&str> = s
        .instructions
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    if !body.is_empty() {
        out.push(Line::from(Span::styled(
            "instructions",
            theme.style(TextRole::Faint),
        )));
        out.extend(body.iter().map(|l| text(l, TextRole::Dim, width, theme)));
    }
    out
}

fn field(key: &str, val: &str, role: TextRole, width: u16, theme: Theme) -> Line<'static> {
    clip_line(
        Line::from(vec![
            Span::styled(format!("{key:<10}"), theme.style(TextRole::Faint)),
            Span::styled(one_line(val), theme.style(role)),
        ]),
        width,
        theme,
    )
}

fn text(val: &str, role: TextRole, width: u16, theme: Theme) -> Line<'static> {
    clip_line(
        Line::from(Span::styled(one_line(val), theme.style(role))),
        width,
        theme,
    )
}

fn pad(line: Line<'static>, width: u16, theme: Theme) -> Line<'static> {
    let mut line = clip_line(line, width, theme);
    let gap = usize::from(width).saturating_sub(measured(&line));
    if gap > 0 {
        line.spans.push(Span::raw(" ".repeat(gap)));
    }
    line
}
