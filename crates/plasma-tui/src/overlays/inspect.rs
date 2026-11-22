use super::OverlayView;
use crate::layout::{clip_line, measure};
use crate::theme::{TextRole, Theme};
use plasma_protocol::{ContextBreakdown, ContextCategory};
use plasma_tui_core::{AppState, Overlay};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget};

pub fn view(state: &AppState, tab: usize, width: u16, rows: usize, theme: Theme) -> OverlayView {
    let tabs = ["overview", "context", "tools", "servers"]
        .iter()
        .enumerate()
        .map(|(index, name)| {
            Span::styled(
                format!(" {name} "),
                theme.style(if index == tab {
                    TextRole::Selected
                } else {
                    TextRole::Faint
                }),
            )
        })
        .collect::<Vec<_>>();
    let mut lines = vec![Line::from(tabs)];
    if rows >= 12 {
        lines.push(Line::default());
    }
    match tab {
        0 => overview(state, &mut lines, theme),
        1 => context(state, &mut lines, width, rows, theme),
        2 => tools(state, &mut lines, rows, theme),
        _ => servers(state, &mut lines, rows, theme),
    }
    lines = lines
        .into_iter()
        .take(rows)
        .map(|line| {
            if width == 0 {
                Line::default()
            } else {
                clip_line(line, width, theme)
            }
        })
        .collect();
    let (lr, ud) = (
        format!("{}{} tabs", theme.left(), theme.right()),
        |what: &str| format!("{}{} {what}", theme.up(), theme.down()),
    );
    let mut parts = vec![lr];
    match tab {
        1 => {
            parts.push(ud("partitions"));
            parts.push("pgup/pgdn items".to_string());
        }
        2 => parts.push(ud("tools")),
        3 => parts.push(ud("servers")),
        _ => {}
    }
    parts.push("r refresh".to_string());
    parts.push("esc close".to_string());
    let hint = super::key_hints(&parts, theme);
    OverlayView {
        title: Overlay::Inspect.title().to_string(),
        lines,
        footer: Some(text(&hint, TextRole::Faint, theme)),
    }
}

fn overview(state: &AppState, lines: &mut Vec<Line<'static>>, theme: Theme) {
    let footer = state.footer();
    lines.push(text("model", TextRole::Faint, theme));
    lines.push(text(
        footer.model.as_deref().unwrap_or("not available"),
        TextRole::Title,
        theme,
    ));
    lines.push(Line::default());
    lines.push(text("session", TextRole::Faint, theme));
    let Some(id) = state.active_session() else {
        lines.push(text("no active session", TextRole::Dim, theme));
        return;
    };
    lines.push(pair("ID", id, theme));
    if let Some(session) = state.sessions.get(id) {
        lines.push(pair(
            "total input (uncached)",
            &format!("{} tokens", number(footer.input)),
            theme,
        ));
        lines.push(pair(
            "total output",
            &format!("{} tokens", number(footer.output)),
            theme,
        ));
        let cost = if session.cost.is_finite() && session.cost >= 0.0 {
            format!("${:.4}", session.cost)
        } else {
            "not available".to_string()
        };
        lines.push(pair("cost", &cost, theme));
    } else {
        lines.push(text("session summary not available", TextRole::Dim, theme));
    }
    lines.push(Line::default());
    lines.push(text("connections", TextRole::Faint, theme));
    let mcp = &state.catalog.mcp;
    let value = if mcp.loaded {
        format!("{} servers configured", mcp.items.len())
    } else if mcp.loading {
        "loading servers".to_string()
    } else {
        "not available".to_string()
    };
    lines.push(pair("MCP", &value, theme));
}

fn context(
    state: &AppState,
    lines: &mut Vec<Line<'static>>,
    width: u16,
    rows: usize,
    theme: Theme,
) {
    let Some(session_id) = state.active_session() else {
        lines.push(text("no active session", TextRole::Dim, theme));
        return;
    };
    let result = state
        .inspect_context
        .as_ref()
        .filter(|(id, _)| id == session_id);
    let Some((_, result)) = result else {
        lines.push(text("loading context…", TextRole::Dim, theme));
        return;
    };
    let context = match result {
        Ok(context) => context,
        Err(error) => {
            lines.push(text(
                "context could not be loaded",
                TextRole::FeedbackError,
                theme,
            ));
            lines.push(text(error, TextRole::Dim, theme));
            return;
        }
    };
    capacity(context, lines, width, rows < 12, theme);
    if context.total == 0 {
        lines.push(text("no context content", TextRole::Dim, theme));
        return;
    }
    let categories = context
        .categories
        .iter()
        .filter(|category| category.tokens > 0)
        .collect::<Vec<_>>();
    if categories.is_empty() {
        lines.push(text(
            "category breakdown not available",
            TextRole::Dim,
            theme,
        ));
        return;
    }
    let selected = state
        .overlays
        .top_surface()
        .map_or(0, |surface| surface.selected())
        .min(categories.len() - 1);
    let category = categories[selected];
    let reserved = 3 + usize::from(!category.items.is_empty());
    let mut available = rows.saturating_sub(lines.len() + reserved);
    if available >= 2 {
        lines.push(text("what’s inside", TextRole::Faint, theme));
        available -= 1;
    }
    let tiles = if available >= 6 && width >= 24 && categories.len() <= usize::from(width / 4) {
        partitions(&categories, selected, width, available.min(8) as u16, theme)
    } else {
        None
    };
    if let Some(tiles) = tiles {
        lines.extend(tiles);
    } else {
        if available >= 2 {
            lines.push(partition_bar(&categories, selected, width, theme));
            available -= 1;
        }
        let visible = available.min(categories.len());
        let start = selected.saturating_sub(visible.saturating_sub(1));
        for (index, category) in categories.iter().enumerate().skip(start).take(visible) {
            let label = format!("{} {}", index + 1, category_name(&category.category));
            lines.push(detail(
                &label,
                &number(category.tokens),
                width,
                if index == selected {
                    TextRole::Selected
                } else {
                    TextRole::Primary
                },
                theme,
            ));
        }
    }
    lines.push(text(
        format!(
            "{} / {}  {}  {sep}  {} tokens  {sep}  {:.0}% of used",
            selected + 1,
            categories.len(),
            category_name(&category.category),
            number(category.tokens),
            category.tokens as f64 / context.total as f64 * 100.0,
            sep = theme.separator(),
        ),
        TextRole::Selected,
        theme,
    ));
    let offset = state
        .overlays
        .top_surface()
        .map_or(0, |surface| surface.inspect_item_offset())
        .min(category.items.len().saturating_sub(1));
    let available = rows.saturating_sub(lines.len() + 2);
    let shown = available.min(category.items.len().saturating_sub(offset));
    for item in category.items.iter().skip(offset).take(shown) {
        lines.push(detail(
            &item.label,
            &format!("~{}", number(item.tokens)),
            width,
            TextRole::Primary,
            theme,
        ));
    }
    if category.items.is_empty() {
        lines.push(text("no item details available", TextRole::Dim, theme));
    } else if shown > 0 {
        lines.push(text(
            format!(
                "items {}–{} of {}",
                offset + 1,
                offset + shown,
                category.items.len()
            ),
            TextRole::Dim,
            theme,
        ));
    }
    lines.push(text(
        format!(
            "snapshot {0} category sizes estimated {0} excludes hooks",
            theme.separator()
        ),
        TextRole::Faint,
        theme,
    ));
}

fn capacity(
    context: &ContextBreakdown,
    lines: &mut Vec<Line<'static>>,
    width: u16,
    compact: bool,
    theme: Theme,
) {
    let limit = context.limit.context;
    if limit > 0 {
        let percent = context.total as f64 / limit as f64 * 100.0;
        if compact {
            lines.push(text(
                format!(
                    "context {percent:.0}% used {} {} / {} tokens",
                    theme.separator(),
                    number(context.total),
                    number(limit)
                ),
                TextRole::Title,
                theme,
            ));
            return;
        }
        lines.push(text(
            format!(
                "context  {percent:.0}% used{}",
                if context.estimated {
                    format!(" {} estimated", theme.separator())
                } else {
                    String::new()
                }
            ),
            TextRole::Title,
            theme,
        ));
        let cells = usize::from(width);
        let filled = ((percent / 100.0).clamp(0.0, 1.0) * cells as f64).round() as usize;
        let (fill, track) = theme.hbar(filled, cells);
        lines.push(Line::from(vec![
            Span::styled(fill, theme.style(TextRole::BarFill)),
            Span::styled(track, theme.style(TextRole::BarTrack)),
        ]));
        let remaining = if context.total > limit {
            format!("{} over limit", number(context.total - limit))
        } else {
            format!("{} available", number(limit - context.total))
        };
        lines.push(text(
            format!(
                "{} used {} {remaining}",
                number(context.total),
                theme.separator()
            ),
            TextRole::Dim,
            theme,
        ));
    } else {
        lines.push(text(
            format!(
                "context  {} tokens {} limit unknown",
                number(context.total),
                theme.separator()
            ),
            TextRole::Title,
            theme,
        ));
    }
}

fn partition_bar(
    categories: &[&ContextCategory],
    selected: usize,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let total: u64 = categories.iter().map(|category| category.tokens).sum();
    let mut used = 0;
    let mut x = 0;
    let spans = categories
        .iter()
        .enumerate()
        .map(|(index, category)| {
            used += category.tokens;
            let end = (f64::from(width) * used as f64 / total as f64).round() as usize;
            let (fill, _) = theme.hbar(end - x, end - x);
            x = end;
            Span::styled(
                fill,
                theme.style(if index == selected {
                    TextRole::Selected
                } else {
                    TextRole::ContextPartition(index)
                }),
            )
        })
        .collect::<Vec<_>>();
    Line::from(spans)
}

fn partitions(
    categories: &[&ContextCategory],
    selected: usize,
    width: u16,
    height: u16,
    theme: Theme,
) -> Option<Vec<Line<'static>>> {
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    let total: u64 = categories.iter().map(|category| category.tokens).sum();
    let split = (1..categories.len())
        .min_by_key(|index| {
            let left: u64 = categories[..*index]
                .iter()
                .map(|category| category.tokens)
                .sum();
            left.abs_diff(total.saturating_sub(left))
        })
        .unwrap_or(categories.len());
    let bands = if split == categories.len() {
        vec![(0, categories, area)]
    } else {
        let top = categories[..split]
            .iter()
            .map(|category| category.tokens)
            .sum::<u64>();
        let top_height = (height as f64 * top as f64 / total as f64).round() as u16;
        if !(3..=height - 3).contains(&top_height) {
            return None;
        }
        vec![
            (0, &categories[..split], Rect::new(0, 0, width, top_height)),
            (
                split,
                &categories[split..],
                Rect::new(0, top_height, width, height - top_height),
            ),
        ]
    };
    for (offset, band, area) in bands {
        let mut x = area.x;
        let mut remaining: u64 = band.iter().map(|category| category.tokens).sum();
        for (index, category) in band.iter().enumerate() {
            let left = area.right() - x;
            let count = (band.len() - index) as u16;
            let tile_width = if count == 1 {
                left
            } else {
                (left as f64 * category.tokens as f64 / remaining as f64).round() as u16
            };
            if tile_width < 4 || tile_width > left.saturating_sub((count - 1) * 4) {
                return None;
            }
            let rect = Rect::new(x, area.y, tile_width, area.height);
            let role = if offset + index == selected {
                TextRole::Selected
            } else {
                TextRole::ContextPartition(offset + index)
            };
            let block = Block::default()
                .borders(Borders::ALL)
                .border_set(theme.partition_border())
                .border_style(theme.style(role));
            let inner = block.inner(rect);
            block.render(rect, &mut buffer);
            let label = format!(
                "{} {}",
                offset + index + 1,
                category_name(&category.category)
            );
            let label = if measure(&label) <= usize::from(inner.width) {
                label
            } else {
                (offset + index + 1).to_string()
            };
            let content = vec![
                text(label, role, theme),
                text(number(category.tokens), TextRole::Dim, theme),
            ];
            Paragraph::new(content).render(inner, &mut buffer);
            x += tile_width;
            remaining = remaining.saturating_sub(category.tokens);
        }
    }
    Some(
        (0..height)
            .map(|y| {
                Line::from(
                    (0..width)
                        .map(|x| {
                            let cell = &buffer[(x, y)];
                            let mut style = cell.style();
                            style.fg = style
                                .fg
                                .filter(|color| *color != ratatui::style::Color::Reset);
                            style.bg = style
                                .bg
                                .filter(|color| *color != ratatui::style::Color::Reset);
                            style.underline_color = style
                                .underline_color
                                .filter(|color| *color != ratatui::style::Color::Reset);
                            Span::styled(cell.symbol().to_string(), style)
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect(),
    )
}

fn tools(state: &AppState, lines: &mut Vec<Line<'static>>, rows: usize, theme: Theme) {
    let Some(session_id) = state.active_session() else {
        lines.push(text("no active session", TextRole::Dim, theme));
        return;
    };
    let Some((_, result)) = state
        .inspect_tools
        .as_ref()
        .filter(|(id, _)| id == session_id)
    else {
        lines.push(text("loading tools…", TextRole::Dim, theme));
        return;
    };
    let tools = match result {
        Ok(tools) => tools,
        Err(_) => {
            lines.push(text(
                "tools could not be loaded",
                TextRole::FeedbackError,
                theme,
            ));
            return;
        }
    };
    if tools.tools.is_empty() {
        lines.push(text("no tools visible to the model", TextRole::Dim, theme));
        return;
    }
    let selected = state
        .overlays
        .top_surface()
        .map_or(0, |surface| surface.selected())
        .min(tools.tools.len() - 1);
    let tool = &tools.tools[selected];
    lines.push(text(
        format!("{} tools visible to the model", tools.tools.len()),
        TextRole::Title,
        theme,
    ));
    let visible = rows.saturating_sub(lines.len() + 4).max(1);
    let start = selected.saturating_sub(visible - 1);
    for (index, t) in tools.tools.iter().enumerate().skip(start).take(visible) {
        let role = if index == selected {
            TextRole::Selected
        } else {
            TextRole::Primary
        };
        lines.push(text(
            format!(
                "{} {:<26} {:<8} {}",
                if index == selected {
                    theme.arrow()
                } else {
                    " "
                },
                t.name,
                t.source,
                t.permission
            ),
            role,
            theme,
        ));
    }
    lines.push(text(
        format!("tool {} of {}", selected + 1, tools.tools.len()),
        TextRole::Faint,
        theme,
    ));
    lines.push(pair("source", &tool.source, theme));
    lines.push(pair(
        "permission",
        &format!(
            "{} {} {}",
            tool.permission,
            theme.separator(),
            if tool.permission == "allow" {
                "runs without asking"
            } else if tool.permission == "deny" {
                "refused"
            } else {
                "asks before running"
            }
        ),
        theme,
    ));
}

fn servers(state: &AppState, lines: &mut Vec<Line<'static>>, rows: usize, theme: Theme) {
    let mcp = &state.catalog.mcp;
    lines.push(text("MCP servers", TextRole::Faint, theme));
    if mcp.loading {
        lines.push(text("loading servers…", TextRole::Dim, theme));
    }
    if let Some(error) = &mcp.error {
        lines.push(text(error, TextRole::FeedbackError, theme));
    }
    if !mcp.loaded {
        return;
    }
    if mcp.items.is_empty() {
        lines.push(text("no MCP servers configured", TextRole::Dim, theme));
        return;
    }
    let selected = state
        .overlays
        .top_surface()
        .map_or(0, |surface| surface.selected())
        .min(mcp.items.len() - 1);
    let visible = rows.saturating_sub(lines.len() + 2).max(1);
    let start = selected.saturating_sub(visible - 1);
    for (index, server) in mcp.items.iter().enumerate().skip(start).take(visible) {
        let role = if index == selected {
            TextRole::Selected
        } else {
            TextRole::Primary
        };
        lines.push(text(
            format!(
                "{} {:<24} {}",
                if index == selected {
                    theme.arrow()
                } else {
                    " "
                },
                server.name,
                server.status.status
            ),
            role,
            theme,
        ));
    }
    if let Some(error) = &mcp.items[selected].status.error {
        lines.push(text(error, TextRole::FeedbackError, theme));
    }
    lines.push(text(
        format!("server {} of {}", selected + 1, mcp.items.len()),
        TextRole::Faint,
        theme,
    ));
}

fn category_name(category: &str) -> &str {
    match category {
        "instructions" | "system" => "instructions",
        "tool_definitions" | "tools" => "tool definitions",
        "conversation" | "messages" => "conversation",
        "files" => "files",
        "tool_results" => "tool results",
        "reasoning" => "reasoning",
        "other" => "other",
        other => other,
    }
}

fn text(value: impl Into<String>, role: TextRole, theme: Theme) -> Line<'static> {
    Line::from(Span::styled(
        crate::sanitise::one_line(&value.into()),
        theme.style(role),
    ))
}

fn pair(label: &str, value: &str, theme: Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{:<12} ", crate::sanitise::one_line(label)),
            theme.style(TextRole::Dim),
        ),
        Span::styled(
            crate::sanitise::one_line(value),
            theme.style(TextRole::Primary),
        ),
    ])
}

fn detail(label: &str, value: &str, width: u16, role: TextRole, theme: Theme) -> Line<'static> {
    let label_width = width.saturating_sub(measure(value) as u16 + 2);
    let mut label = clip_line(text(label, role, theme), label_width, theme);
    let padding = usize::from(width).saturating_sub(measure(value) + label.width());
    label.spans.push(Span::raw(" ".repeat(padding)));
    label
        .spans
        .push(Span::styled(value.to_string(), theme.style(role)));
    label
}

fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result
}
