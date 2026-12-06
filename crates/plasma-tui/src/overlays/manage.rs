use crate::layout::clip_line;
use crate::overlays::marker;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::manage::Form;
use plasma_tui_core::{Row, RowState};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

const LABEL: usize = 10;

pub fn form_lines(
    rows: &[Row],
    selected: usize,
    form: Option<&Form>,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let on = i == selected;
            let head = Span::styled(
                marker(on, theme),
                theme.style(if on {
                    TextRole::FormSelected
                } else {
                    TextRole::Primary
                }),
            );
            let detail = row.detail.clone().unwrap_or_default();
            let spans = if row.id == "confirm" {
                let mut out = vec![head];
                let action_style = theme
                    .style(if on {
                        TextRole::FormSelected
                    } else {
                        TextRole::Dim
                    })
                    .add_modifier(if on {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    });
                out.push(Span::styled(
                    crate::sanitise::one_line(&row.title),
                    action_style,
                ));
                out.push(Span::raw("  "));
                match row.state {
                    RowState::Failed => {
                        out.push(Span::styled(
                            format!("{} ", theme.cross()),
                            theme.style(TextRole::Failed),
                        ));
                        out.push(Span::styled(
                            crate::sanitise::one_line(&detail),
                            theme.style(TextRole::Failed),
                        ));
                    }
                    RowState::Running => {
                        out.push(Span::styled(
                            crate::sanitise::one_line(&detail),
                            theme.style(TextRole::Running),
                        ));
                    }
                    _ => {
                        out.push(Span::styled(
                            crate::sanitise::one_line(&detail),
                            theme.style(if on { TextRole::Done } else { TextRole::Faint }),
                        ));
                    }
                }
                out
            } else {
                let field_ref =
                    form.and_then(|f| f.fields.iter().find(|field| field.key == row.id));
                let choices = field_ref
                    .filter(|field| !field.choices.is_empty())
                    .map(|field| field.choices);
                let title_clean = crate::sanitise::one_line(&row.title);
                let title_fitted = crate::layout::fit_end(&title_clean, LABEL, theme.overflow());
                let title_pad = LABEL.saturating_sub(crate::layout::measure(&title_fitted));
                let mut out = vec![
                    head,
                    Span::styled(
                        format!("{title_fitted}{}", " ".repeat(title_pad)),
                        theme
                            .style(if on { TextRole::Primary } else { TextRole::Dim })
                            .add_modifier(if on {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ];
                if let Some(choices) = choices {
                    let value_room = usize::from(width).saturating_sub(2 + LABEL);
                    let gap = if crate::layout::measure(&choices.join("  ")) <= value_room {
                        Some("  ")
                    } else if crate::layout::measure(&choices.join(" ")) <= value_room {
                        Some(" ")
                    } else {
                        None
                    };
                    if let Some(sep) = gap {
                        for (idx, choice) in choices.iter().enumerate() {
                            if idx > 0 {
                                out.push(Span::raw(sep));
                            }
                            if *choice == detail {
                                out.push(Span::styled(
                                    *choice,
                                    theme
                                        .style(TextRole::FormSelected)
                                        .add_modifier(Modifier::BOLD),
                                ));
                            } else {
                                out.push(Span::styled(*choice, theme.style(TextRole::Faint)));
                            }
                        }
                    } else {
                        out.push(Span::styled(
                            format!("{} ", theme.left()),
                            theme.style(TextRole::Faint),
                        ));
                        out.push(Span::styled(
                            crate::sanitise::one_line(&detail),
                            theme
                                .style(TextRole::FormSelected)
                                .add_modifier(Modifier::BOLD),
                        ));
                        out.push(Span::styled(
                            format!(" {}", theme.right()),
                            theme.style(TextRole::Faint),
                        ));
                    }
                } else {
                    let hint = row.state == RowState::Pending;
                    if hint {
                        if on {
                            out.push(Span::styled(
                                theme.cursor(),
                                theme.style(TextRole::FormSelected),
                            ));
                        }
                        out.push(Span::styled(
                            crate::sanitise::one_line(&detail),
                            theme.style(TextRole::Faint),
                        ));
                    } else {
                        let shown = match (form, field_ref) {
                            (Some(f), Some(field)) if field.secret => {
                                let mask = if theme.glyph_tier() == crate::theme::GlyphTier::Ascii {
                                    "*"
                                } else {
                                    theme.bullet()
                                };
                                f.show_with(field, mask)
                            }
                            _ => detail,
                        };
                        out.push(Span::styled(
                            crate::sanitise::one_line(&shown),
                            theme.style(TextRole::FormText),
                        ));
                        if on {
                            out.push(Span::styled(
                                theme.cursor(),
                                theme.style(TextRole::FormSelected),
                            ));
                        }
                    }
                }
                out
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
                RowState::Completed => (format!("{} ", theme.checkbox(true)), TextRole::Done),
                RowState::Blocked => (
                    " ".repeat(crate::layout::measure(theme.checkbox(false)) + 1),
                    TextRole::Faint,
                ),
                _ => (format!("{} ", theme.checkbox(false)), TextRole::Dim),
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
                    format!("  {}", theme.chrome_text(&crate::sanitise::one_line(d))),
                    theme.style(TextRole::Faint),
                ));
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}
