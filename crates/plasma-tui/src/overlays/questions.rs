use crate::layout::clip_line;
use crate::overlays::marker;
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use plasma_protocol::FormInfo;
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
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let selected = i == selected;
            let mut spans = vec![
                Span::styled(marker(selected, theme), theme.style(TextRole::Primary)),
                Span::styled(
                    sanitise(&row.title),
                    theme
                        .style(if selected {
                            TextRole::Primary
                        } else {
                            TextRole::Dim
                        })
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ];
            let badge = match row.state {
                RowState::Waiting => Some(("waits", TextRole::Waiting)),
                RowState::Blocked => Some(("stale", TextRole::FeedbackWarning)),
                _ => None,
            };
            if let Some((label, role)) = badge {
                spans.push(Span::styled(
                    format!(" {} ", theme.separator()),
                    theme.style(TextRole::Faint),
                ));
                spans.push(Span::styled(label, theme.style(role)));
            }
            if let Some(detail) = &row.detail {
                spans.push(Span::styled(
                    format!(" {} {}", theme.separator(), one_line(detail)),
                    theme.style(TextRole::Faint),
                ));
            }
            if let Some(age) = row
                .updated
                .map(|asked| format_age(now, asked))
                .filter(|age| !age.is_empty())
            {
                spans.push(Span::styled(
                    format!(" {} {age}", theme.separator()),
                    theme.style(TextRole::Faint),
                ));
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}

pub fn origin(form: &FormInfo, theme: Theme) -> Line<'static> {
    let meta = |key: &str| {
        form.metadata
            .as_ref()
            .and_then(|m| m.get(key))
            .and_then(serde_json::Value::as_str)
    };
    let session = meta("sessionTitle").unwrap_or("session");
    let who = match meta("agent") {
        Some(agent) => format!("{agent} in {session}"),
        None => session.to_string(),
    };
    Line::from(Span::styled(
        format!("{} question from {}", theme.arrow(), one_line(&who)),
        theme.style(TextRole::Faint),
    ))
}
