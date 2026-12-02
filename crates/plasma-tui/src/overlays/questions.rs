use crate::layout::clip_line;
use crate::overlays::marker;
use crate::sanitise::one_line;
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
            let badge = match row.state {
                RowState::Waiting => Some(("waiting", TextRole::Waiting)),
                RowState::Blocked => Some(("stale", TextRole::FeedbackWarning)),
                _ => None,
            };
            let raw_title = one_line(&row.title).replace('\t', " ");
            let fitted_title = if let Some((label, _)) = badge {
                let badge_w = crate::layout::measure(label) + 2;
                let room = usize::from(width).saturating_sub(2 + badge_w);
                if room >= 6 && crate::layout::measure(&raw_title) > room {
                    crate::layout::fit_end(&raw_title, room, theme.overflow())
                } else {
                    raw_title
                }
            } else {
                raw_title
            };
            let mut used = 2 + crate::layout::measure(&fitted_title);
            let mut spans = vec![
                Span::styled(marker(selected, theme), theme.style(TextRole::Primary)),
                Span::styled(
                    fitted_title,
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
            if let Some((label, role)) = badge {
                spans.push(Span::styled("  ", theme.style(TextRole::Faint)));
                spans.push(Span::styled(label, theme.style(role)));
                used += 2 + crate::layout::measure(label);
            }
            if let Some(detail) = &row.detail
                && used + 3 <= usize::from(width)
            {
                let text = format!(
                    "  {}",
                    theme.chrome_text(&one_line(detail).replace('\t', " "))
                );
                used += crate::layout::measure(&text);
                spans.push(Span::styled(text, theme.style(TextRole::Faint)));
            }
            if let Some(age) = row
                .updated
                .map(|asked| format_age(now, asked))
                .filter(|age| !age.is_empty())
                && used + 3 <= usize::from(width)
            {
                spans.push(Span::styled(
                    format!("  {age}"),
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
    let session = one_line(meta("sessionTitle").unwrap_or("session")).replace('\t', " ");
    let mut spans = vec![Span::styled(
        format!("{} ", theme.check()),
        theme.style(TextRole::Waiting),
    )];
    if let Some(agent) = meta("agent") {
        spans.push(Span::styled(
            one_line(agent).replace('\t', " "),
            theme.style(TextRole::AgentName),
        ));
        spans.push(Span::styled(
            format!(" {} ", theme.separator()),
            theme.style(TextRole::Faint),
        ));
    }
    spans.push(Span::styled(session, theme.style(TextRole::Dim)));
    Line::from(spans)
}
