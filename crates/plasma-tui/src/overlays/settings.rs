use crate::layout::{clip_line, fit_end, measure};
use crate::overlays::marker;
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::settings::Setting;
use plasma_tui_core::{COMPACT_AT, RESOURCE_CPU, RESOURCE_MEMORY, Row, RowKind};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

const COLUMN: usize = 20;

pub fn lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| line(row, index == selected, width, theme))
        .collect()
}

fn line(row: &Row, chosen: bool, width: u16, theme: Theme) -> Line<'static> {
    if row.kind == RowKind::Header {
        return clip_line(
            Line::from(Span::styled(
                one_line(&row.title),
                theme.style(TextRole::Dim).add_modifier(Modifier::BOLD),
            )),
            width,
            theme,
        );
    }
    let label = theme.style(TextRole::Primary).add_modifier(if chosen {
        Modifier::BOLD
    } else {
        Modifier::empty()
    });
    let inner = usize::from(width).saturating_sub(2);
    let title = one_line(&row.title);
    let (title_text, col_used) = if usize::from(width) >= 48 {
        let fitted = fit_end(&title, COLUMN, theme.overflow());
        let pad = COLUMN.saturating_sub(measure(&fitted));
        let used = measure(&fitted) + pad;
        (format!("{fitted}{}", " ".repeat(pad)), used)
    } else {
        let col = (inner * 40 / 100).clamp(8, COLUMN);
        let fitted = fit_end(&title, col, theme.overflow());
        let pad = col.saturating_sub(measure(&fitted)) + 1;
        let used = measure(&fitted) + pad;
        (format!("{fitted}{}", " ".repeat(pad)), used)
    };
    let value_room = inner.saturating_sub(col_used);
    let mut spans = vec![
        Span::styled(marker(chosen, theme), theme.style(TextRole::Primary)),
        Span::styled(title_text, label),
    ];
    let value = row.detail.as_deref().unwrap_or("");
    let choices: Option<Vec<String>> = match Setting::from_id(&row.id) {
        Some(Setting::SubagentRows) => None,
        Some(setting) => Some(setting.choices().into_iter().map(str::to_owned).collect()),
        None if row.id == "compact:at" => {
            let mut list: Vec<String> = COMPACT_AT.iter().map(|p| format!("{p}%")).collect();
            if !value.is_empty() && !list.iter().any(|c| c == value) {
                list.insert(0, value.to_string());
            }
            Some(list)
        }
        None if row.id == "res:enabled" => Some(vec!["off".to_owned(), "on".to_owned()]),
        None if row.id == "res:memory" => {
            let mut list: Vec<String> = RESOURCE_MEMORY.iter().map(|v| (*v).to_owned()).collect();
            if !value.is_empty() && !list.iter().any(|c| c == value) {
                list.insert(0, value.to_string());
            }
            Some(list)
        }
        None if row.id == "res:cpu" => {
            let mut list: Vec<String> = RESOURCE_CPU.iter().map(|v| (*v).to_owned()).collect();
            if !value.is_empty() && !list.iter().any(|c| c == value) {
                list.insert(0, value.to_string());
            }
            Some(list)
        }
        None => None,
    };
    match choices {
        Some(choices) => {
            let gap = if measure(&choices.join("  ")) <= value_room {
                Some("  ")
            } else if measure(&choices.join(" ")) <= value_room {
                Some(" ")
            } else {
                None
            };
            if let Some(sep) = gap {
                for (index, choice) in choices.into_iter().enumerate() {
                    if index > 0 {
                        spans.push(Span::raw(sep));
                    }
                    spans.push(if choice == value {
                        Span::styled(
                            choice,
                            theme.style(TextRole::Selected).add_modifier(Modifier::BOLD),
                        )
                    } else {
                        Span::styled(choice, theme.style(TextRole::Faint))
                    });
                }
            } else {
                spans.push(Span::styled(
                    format!("{} ", theme.left()),
                    theme.style(TextRole::Faint),
                ));
                spans.push(Span::styled(
                    one_line(value),
                    theme.style(TextRole::Selected).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled(
                    format!(" {}", theme.right()),
                    theme.style(TextRole::Faint),
                ));
            }
        }
        None => spans.push(Span::styled(
            one_line(value),
            theme.style(if read_only(&row.id) {
                TextRole::Faint
            } else {
                TextRole::ModeValue
            }),
        )),
    }
    clip_line(Line::from(spans), width, theme)
}

fn read_only(id: &str) -> bool {
    matches!(id, "info:branch" | "info:agent" | "info:configured model") || id.starts_with("key:")
}
