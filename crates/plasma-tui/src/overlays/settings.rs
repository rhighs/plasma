use crate::layout::{clip_line, fit_end, measure};
use crate::overlays::marker;
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::settings::Setting;
use plasma_tui_core::{
    Row, RowKind, SettingsCustom, compact_at_choices, format_cpu_budget, resource_cpu_choices,
    resource_memory_choices,
};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

const COLUMN: usize = 20;

pub fn lines(
    rows: &[Row],
    selected: usize,
    custom: &SettingsCustom,
    sandbox: bool,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| line(row, index == selected, custom, sandbox, width, theme))
        .collect()
}

fn line(
    row: &Row,
    chosen: bool,
    custom: &SettingsCustom,
    sandbox: bool,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    if row.kind == RowKind::Header {
        return clip_line(
            Line::from(Span::styled(
                theme.chrome_text(&one_line(&row.title)).into_owned(),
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
        let fitted = fit_end(&title, COLUMN - 1, theme.overflow());
        let pad = COLUMN.saturating_sub(measure(&fitted)).max(1);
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
        None if matches!(
            row.id.as_str(),
            "skill:enabled" | "skill:model" | "res:enabled"
        ) =>
        {
            Some(vec!["off".to_owned(), "on".to_owned()])
        }
        None if row.id == "info:reasoning here" => {
            Some(vec!["shown".to_owned(), "hidden".to_owned()])
        }
        None if row.id == "compact:at" => {
            let mut list: Vec<String> = compact_at_choices(custom.compact_at)
                .into_iter()
                .map(|p| format!("{p}%"))
                .collect();
            if !value.is_empty() && !list.iter().any(|c| c == value) {
                list.insert(0, value.to_string());
            }
            Some(list)
        }
        None if row.id == "res:memory" => {
            let mut list = resource_memory_choices(custom.resource_memory.as_deref());
            if !value.is_empty() && !list.iter().any(|c| c == value) {
                list.insert(0, value.to_string());
            }
            Some(list)
        }
        None if row.id == "res:cpu" => {
            let mut list: Vec<String> = resource_cpu_choices(custom.resource_cpu.as_deref())
                .into_iter()
                .map(|v| format_cpu_budget(&v))
                .collect();
            if !value.is_empty() && !list.iter().any(|c| c == value) {
                list.insert(0, value.to_string());
            }
            Some(list)
        }
        None => None,
    };
    match choices {
        Some(choices) => {
            let choices: Vec<String> = choices
                .into_iter()
                .map(|choice| theme.chrome_text(&one_line(&choice)).into_owned())
                .collect();
            let active = theme.chrome_text(&one_line(value)).into_owned();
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
                    spans.push(if choice == active {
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
                    active,
                    theme.style(TextRole::Selected).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled(
                    format!(" {}", theme.right()),
                    theme.style(TextRole::Faint),
                ));
            }
        }
        None => spans.push(Span::styled(
            theme.chrome_text(&one_line(value)).into_owned(),
            theme.style(if read_only(&row.id, sandbox) {
                TextRole::Faint
            } else {
                TextRole::ModeValue
            }),
        )),
    }
    clip_line(Line::from(spans), width, theme)
}

fn read_only(id: &str, sandbox: bool) -> bool {
    matches!(id, "info:branch" | "info:agent" | "info:configured model")
        || (sandbox && id == "info:directory")
        || id.starts_with("key:")
}
