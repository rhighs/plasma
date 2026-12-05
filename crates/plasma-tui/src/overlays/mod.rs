pub mod agents;
pub mod answer;
pub mod form;
pub mod help;
pub mod manage;
pub mod models;
mod questions;
pub mod sessions;
mod settings;

use crate::layout::clip_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{AppState, Requests, Row, RowState, Rows, surface_rows};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

pub const OVERLAY_ROWS: u16 = 12;
pub const SETTINGS_OVERLAY_ROWS: u16 = 20;

fn max_rows(kind: plasma_tui_core::Overlay) -> usize {
    if kind == plasma_tui_core::Overlay::Settings {
        usize::from(SETTINGS_OVERLAY_ROWS)
    } else {
        usize::from(OVERLAY_ROWS)
    }
}

#[derive(Debug, Clone, Default)]
pub struct OverlayView {
    pub title: String,
    pub lines: Vec<Line<'static>>,
    pub footer: Option<Line<'static>>,
}

pub fn view(state: &AppState, now: f64, width: u16, theme: Theme) -> Option<OverlayView> {
    let cap = state
        .overlays
        .top()
        .map_or(usize::from(OVERLAY_ROWS), max_rows);
    view_in(state, now, width, cap, theme)
}

pub fn view_in(
    state: &AppState,
    now: f64,
    width: u16,
    rows: usize,
    theme: Theme,
) -> Option<OverlayView> {
    let surface = state.overlays.top_surface()?;
    let rows = rows.min(max_rows(surface.kind()));
    let (mut lines, above, below) = match surface_rows(state, surface) {
        Rows::Loading => (status("loading", TextRole::Faint, width, theme), 0, 0),
        Rows::Error(error) => (
            status(&format!("error: {error}"), TextRole::Failed, width, theme),
            0,
            0,
        ),
        Rows::Empty(message) => (status(message, TextRole::Faint, width, theme), 0, 0),
        Rows::NoMatch(message) => (status(message, TextRole::Faint, width, theme), 0, 0),
        Rows::Items(items) => {
            if surface.kind() == plasma_tui_core::Overlay::Goal {
                (
                    answer::lines(&items, surface.selected(), width, rows, theme),
                    0,
                    0,
                )
            } else {
                let (visible, selected, above, below) = window(&items, surface.selected(), rows);
                let rendered = match surface.kind() {
                    plasma_tui_core::Overlay::Sessions => {
                        sessions::lines(visible, selected, now, width, theme)
                    }
                    plasma_tui_core::Overlay::Models => {
                        models::lines(visible, selected, width, theme)
                    }
                    plasma_tui_core::Overlay::Agents => {
                        agents::lines(visible, selected, width, theme)
                    }
                    plasma_tui_core::Overlay::Questions => {
                        questions::lines(visible, selected, now, width, theme)
                    }
                    plasma_tui_core::Overlay::Help => help::lines(visible, selected, width, theme),
                    plasma_tui_core::Overlay::Settings => settings::lines(
                        visible,
                        selected,
                        &state.settings_custom,
                        state.sandbox.is_some(),
                        width,
                        theme,
                    ),
                    plasma_tui_core::Overlay::Skills
                    | plasma_tui_core::Overlay::Mcp
                    | plasma_tui_core::Overlay::Connect => {
                        models::lines(visible, selected, width, theme)
                    }
                    plasma_tui_core::Overlay::Effort => {
                        models::choice_lines(visible, selected, width, theme)
                    }
                    plasma_tui_core::Overlay::Form => manage::form_lines(
                        visible,
                        selected,
                        state.manage.form.as_ref(),
                        width,
                        theme,
                    ),
                    plasma_tui_core::Overlay::Import => {
                        manage::import_lines(visible, selected, width, theme)
                    }
                    plasma_tui_core::Overlay::Palette => {
                        palette_lines(visible, selected, width, theme)
                    }
                    plasma_tui_core::Overlay::Goal => Vec::new(),
                };
                (rendered, above, below)
            }
        }
    };
    let marker = marker(true, theme);
    if let Some(selected) = lines.iter().position(|line| {
        line.spans
            .first()
            .is_some_and(|span| span.content == marker)
    }) {
        lines.drain(..(selected + 1).saturating_sub(rows));
    }
    lines.resize(rows, Line::default());
    let mut title = match surface.kind() {
        plasma_tui_core::Overlay::Sessions => format!(
            "{}  {}",
            surface.kind().title(),
            if state.sessions.here_only {
                "this directory"
            } else {
                "all directories"
            }
        ),
        plasma_tui_core::Overlay::Form => match state.manage.form.as_ref() {
            Some(f) => match &f.kind {
                plasma_tui_core::manage::Kind::SubagentRows => "edit subagent rows".to_string(),
                plasma_tui_core::manage::Kind::McpAdd => "add mcp server".to_string(),
                plasma_tui_core::manage::Kind::McpEdit => "edit mcp server".to_string(),
                plasma_tui_core::manage::Kind::ConnectKey { integration }
                | plasma_tui_core::manage::Kind::ConnectChoice { integration, .. } => {
                    format!("connect {integration}")
                }
                plasma_tui_core::manage::Kind::ConnectCustom => "add custom provider".to_string(),
                plasma_tui_core::manage::Kind::ConnectOAuthCode { integration, .. } => {
                    format!("{integration} authorization code")
                }
            },
            None => "form".to_string(),
        },
        kind => kind.title().to_string(),
    };
    if above > 0 && below > 0 {
        title.push_str(&format!("  {}{above} {}{below}", theme.up(), theme.down()));
    } else if below > 0 {
        title.push_str(&format!("  {} {below} more", theme.down()));
    } else if above > 0 {
        title.push_str(&format!("  {} {above} above", theme.up()));
    }
    let scrollable = above > 0 || below > 0;
    Some(OverlayView {
        title,
        lines,
        footer: Some(
            if surface.kind() == plasma_tui_core::Overlay::Form
                && state
                    .manage
                    .form
                    .as_ref()
                    .is_some_and(|form| form.kind == plasma_tui_core::manage::Kind::SubagentRows)
            {
                fit_key_hints(
                    &[("enter".into(), "save"), ("esc".into(), "cancel")],
                    width,
                    theme,
                )
            } else {
                footer_for_width_scrollable(surface.kind(), scrollable, width, theme)
            },
        ),
    })
}

pub(crate) fn key_hints(parts: &[String], _theme: Theme) -> String {
    parts.join("   ")
}

fn styled_key_hints_sep(pairs: &[(String, &str)], sep: &str, theme: Theme) -> Line<'static> {
    let mut spans = Vec::with_capacity(pairs.len() * 3);
    for (idx, (key, action)) in pairs.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(sep.to_string()));
        }
        spans.push(Span::styled(key.clone(), theme.style(TextRole::Dim)));
        if !action.is_empty() {
            spans.push(Span::styled(
                format!(" {action}"),
                theme.style(TextRole::Faint),
            ));
        }
    }
    Line::from(spans)
}

pub(crate) fn fit_key_hints(pairs: &[(String, &str)], width: u16, theme: Theme) -> Line<'static> {
    if width == 0 || pairs.is_empty() {
        return Line::default();
    }
    let limit = usize::from(width);
    let mut kept: Vec<(String, &str)> = pairs.to_vec();
    loop {
        for sep in ["   ", "  ", " "] {
            let line = styled_key_hints_sep(&kept, sep, theme);
            if crate::layout::measured(&line) <= limit {
                return line;
            }
        }
        if kept.len() <= 1 {
            return clip_line(styled_key_hints_sep(&kept, " ", theme), width, theme);
        }
        let drop_at = kept
            .iter()
            .rposition(|(key, _)| !key.starts_with("enter") && key != "esc")
            .unwrap_or(0);
        kept.remove(drop_at);
    }
}

fn footer_pairs(kind: plasma_tui_core::Overlay, theme: Theme) -> Vec<(String, &'static str)> {
    use plasma_tui_core::Overlay;
    let mut pairs: Vec<(String, &str)> = match kind {
        Overlay::Sessions => vec![
            ("enter".into(), "switch"),
            ("r".into(), "resume"),
            ("tab".into(), "scope"),
        ],
        Overlay::Models => vec![("enter".into(), "switch")],
        Overlay::Agents => vec![
            ("enter".into(), "open"),
            ("x".into(), "stop"),
            ("r".into(), "restart"),
        ],
        Overlay::Questions => vec![("enter".into(), "answer"), ("d".into(), "dismiss")],
        Overlay::Palette => vec![("enter".into(), "run")],
        Overlay::Help | Overlay::Skills => vec![("enter".into(), "insert")],
        Overlay::Mcp => vec![
            ("enter".into(), "toggle"),
            ("a".into(), "add"),
            ("e".into(), "edit"),
            ("d".into(), "del"),
            ("i".into(), "import"),
            ("l".into(), "login"),
            ("r".into(), "reload"),
        ],
        Overlay::Form => vec![("enter".into(), "next"), ("space".into(), "toggle")],
        Overlay::Import => vec![
            ("space".into(), "toggle"),
            ("a".into(), "all"),
            ("enter".into(), "import"),
        ],
        Overlay::Connect => vec![("enter".into(), "connect")],
        Overlay::Effort => vec![("enter".into(), "set")],
        Overlay::Settings => vec![(
            format!("enter / {}{}", theme.left(), theme.right()),
            "change",
        )],
        Overlay::Goal => Vec::new(),
    };
    pairs.push((
        "esc".into(),
        if kind == Overlay::Form {
            "cancel"
        } else {
            "close"
        },
    ));
    pairs
}

pub fn footer_for_width(kind: plasma_tui_core::Overlay, width: u16, theme: Theme) -> Line<'static> {
    fit_key_hints(&footer_pairs(kind, theme), width, theme)
}

fn footer_for_width_scrollable(
    kind: plasma_tui_core::Overlay,
    scrollable: bool,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let mut pairs = footer_pairs(kind, theme);
    if scrollable {
        let at = pairs.len().saturating_sub(1);
        pairs.insert(at, (format!("{}{}", theme.up(), theme.down()), "scroll"));
    }
    fit_key_hints(&pairs, width, theme)
}

pub fn request_zone(
    requests: &Requests,
    scope: &[String],
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    request_zone_in(
        requests,
        scope,
        width,
        usize::from(crate::layout::REQUEST_ROWS),
        theme,
    )
}

pub fn request_zone_for_state(
    state: &AppState,
    width: u16,
    rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let scope = state.request_scope();
    request_zone_with_origin(&state.requests, &scope, width, rows, theme, |sid| {
        let task = state
            .tasks
            .tasks()
            .filter(|task| task.session_id.as_deref() == Some(sid))
            .max_by(|a, b| {
                a.time
                    .updated
                    .total_cmp(&b.time.updated)
                    .then_with(|| a.id.cmp(&b.id))
            });
        let name = task
            .and_then(|t| t.slug.as_deref().or(t.agent.as_deref()))
            .or_else(|| state.sessions.get(sid).and_then(|s| s.agent.as_deref()))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = task
            .map(|t| t.title.as_str())
            .or_else(|| state.sessions.get(sid).and_then(|s| s.title.as_deref()))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (name, title) {
            (Some(name), Some(title)) if name != title => {
                Some(format!("{name} {} {title}", theme.separator()))
            }
            (Some(name), _) => Some(name.to_owned()),
            (None, Some(title)) => Some(title.to_owned()),
            (None, None) => None,
        }
    })
}

pub fn request_zone_in(
    requests: &Requests,
    scope: &[String],
    width: u16,
    rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    request_zone_with_origin(requests, scope, width, rows, theme, |_| None)
}

fn request_zone_with_origin(
    requests: &Requests,
    scope: &[String],
    width: u16,
    rows: usize,
    theme: Theme,
    resolve_origin: impl Fn(&str) -> Option<String>,
) -> Vec<Line<'static>> {
    if rows == 0 {
        return Vec::new();
    }
    let origin = |form: &plasma_protocol::FormInfo| {
        let has_meta_origin = form.metadata.as_ref().is_some_and(|meta| {
            meta.get("agent")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
                || meta
                    .get("sessionTitle")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
        });
        if has_meta_origin {
            return clip_line(questions::origin(form, theme), width, theme);
        }
        let label = resolve_origin(&form.session_id).unwrap_or_else(|| form.session_id.clone());
        clip_line(
            Line::from(vec![
                Span::styled(
                    format!("{} ", theme.check()),
                    theme.style(TextRole::Waiting),
                ),
                Span::styled(
                    crate::sanitise::one_line(&label),
                    theme.style(TextRole::AgentName),
                ),
            ]),
            width,
            theme,
        )
    };
    let form = requests.form_in(scope);
    let shown = usize::from(form.is_some());
    let in_scope = |session_id: &String| scope.contains(session_id);
    let hidden = requests
        .forms()
        .iter()
        .filter(|form| in_scope(&form.session_id) && !plasma_tui_core::is_posted(form))
        .count()
        .saturating_sub(shown);
    let hidden_row = hidden > 0 && rows > if form.is_some() { 3 } else { 1 };
    let max_rows = rows.saturating_sub(usize::from(hidden_row));
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut form_rows = None;
    if let Some(form) = form {
        if plasma_tui_core::is_posted(form) {
            lines.push(clip_line(questions::origin(form, theme), width, theme));
        } else if scope.first() != Some(&form.session_id) && max_rows > 3 {
            lines.push(origin(form));
        }
        let view = form::lines(
            form,
            requests.form_input(&form.id),
            requests.opened() == Some(&form.id),
            width,
            max_rows.saturating_sub(lines.len()),
            theme,
        );
        let offset = lines.len();
        form_rows = Some((
            offset + view.head,
            offset + view.focus.start..offset + view.focus.end,
            view.tail,
        ));
        lines.extend(view.lines);
    }
    if lines.is_empty() {
        return lines;
    }
    let mut shown = match form_rows {
        Some((head, focus, tail)) if lines.len() > max_rows => {
            let hints = lines.split_off(lines.len() - tail);
            let rest = lines.split_off(head.min(lines.len()));
            let body = max_rows.saturating_sub(tail + lines.len()).max(1);
            let focus = focus.start.saturating_sub(head)..focus.end.saturating_sub(head);
            let skip = requests
                .scroll()
                .min(focus.start)
                .max(focus.end.saturating_sub(body));
            let mut rows = lines;
            rows.extend(rest.skip_lines(skip, body));
            rows.extend(hints);
            rows.truncate(max_rows);
            rows
        }
        _ => {
            let scroll = requests.scroll().min(lines.len().saturating_sub(max_rows));
            lines.skip_lines(scroll, max_rows)
        }
    };
    if hidden_row {
        shown.push(clip_line(
            Line::from(Span::styled(
                format!("{hidden} more waiting"),
                theme.style(TextRole::Faint),
            )),
            width,
            theme,
        ));
    }
    shown
}

pub fn marker(selected: bool, theme: Theme) -> String {
    if selected {
        format!("{} ", theme.arrow())
    } else {
        "  ".to_string()
    }
}

pub fn state_label(state: RowState) -> (&'static str, TextRole) {
    match state {
        RowState::Idle => ("idle", TextRole::Faint),
        RowState::Pending => ("queued", TextRole::Queued),
        RowState::Ready => ("ready", TextRole::Queued),
        RowState::Blocked => ("blocked", TextRole::Blocked),
        RowState::Running => ("running", TextRole::Running),
        RowState::Waiting => ("waiting", TextRole::Waiting),
        RowState::Completed => ("done", TextRole::Done),
        RowState::Failed | RowState::TimedOut => ("failed", TextRole::Failed),
        RowState::Cancelled => ("cancelled", TextRole::Queued),
        RowState::Unknown => ("unknown", TextRole::Faint),
    }
}

pub fn row_line(
    row: &Row,
    selected: bool,
    trailing: Option<String>,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let (label, role) = state_label(row.state);
    let title_style = theme
        .style(if selected {
            TextRole::Primary
        } else if row.missing {
            TextRole::Faint
        } else {
            TextRole::Dim
        })
        .add_modifier(if selected {
            Modifier::BOLD
        } else {
            Modifier::empty()
        });
    let title = crate::sanitise::one_line(&row.title).replace('\t', " ");
    let mut spans = vec![Span::styled(
        marker(selected, theme),
        theme.style(TextRole::Primary),
    )];
    let inner = usize::from(width).saturating_sub(2);
    if inner >= 36 {
        let title_w = (inner * 42 / 100).clamp(16, 36);
        let state_w = 10usize;
        let fitted = crate::layout::fit_end(&title, title_w, theme.overflow());
        let pad_title = title_w.saturating_sub(crate::layout::measure(&fitted));
        spans.push(Span::styled(fitted, title_style));
        spans.push(Span::raw(" ".repeat(pad_title + 2)));
        let pad_state = state_w.saturating_sub(crate::layout::measure(label));
        spans.push(Span::styled(label, theme.style(role)));
        spans.push(Span::raw(" ".repeat(pad_state + 2)));
        if let Some(detail) = &row.detail {
            spans.push(Span::styled(
                theme
                    .chrome_text(&crate::sanitise::one_line(detail).replace('\t', " "))
                    .into_owned(),
                theme.style(TextRole::Faint),
            ));
        }
        if let Some(trailing) = trailing {
            spans.push(Span::styled(trailing, theme.style(TextRole::Faint)));
        }
    } else {
        let state_w = crate::layout::measure(label);
        let title_room = inner.saturating_sub(state_w + 2);
        let fitted_title = if title_room >= 6 {
            crate::layout::fit_end(&title, title_room, theme.overflow())
        } else {
            title
        };
        let mut used = 2 + crate::layout::measure(&fitted_title) + 2 + state_w;
        spans.push(Span::styled(fitted_title, title_style));
        spans.push(Span::styled("  ", theme.style(TextRole::Faint)));
        spans.push(Span::styled(label, theme.style(role)));
        if let Some(detail) = &row.detail
            && used + 3 <= usize::from(width)
        {
            let text = format!(
                "  {}",
                theme.chrome_text(&crate::sanitise::one_line(detail).replace('\t', " "))
            );
            used += crate::layout::measure(&text);
            spans.push(Span::styled(text, theme.style(TextRole::Faint)));
        }
        if let Some(trailing) = trailing
            && used + 2 <= usize::from(width)
        {
            spans.push(Span::styled(trailing, theme.style(TextRole::Faint)));
        }
    }
    clip_line(Line::from(spans), width, theme)
}

fn palette_lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    const TITLE_COL: usize = 24;
    let fixed = usize::from(width) >= TITLE_COL + 12;
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let selected = index == selected;
            let title_style = theme
                .style(if selected {
                    TextRole::FormSelected
                } else {
                    TextRole::Dim
                })
                .add_modifier(if selected {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                });
            let title = crate::sanitise::one_line(&row.title).replace('\t', " ");
            let mut spans = vec![Span::styled(
                marker(selected, theme),
                theme.style(TextRole::Primary),
            )];
            if fixed {
                let fitted = crate::layout::fit_end(&title, TITLE_COL, theme.overflow());
                let pad = TITLE_COL.saturating_sub(crate::layout::measure(&fitted));
                spans.push(Span::styled(fitted, title_style));
                spans.push(Span::raw(" ".repeat(pad + 2)));
                if let Some(detail) = &row.detail {
                    spans.push(Span::styled(
                        theme
                            .chrome_text(&crate::sanitise::one_line(detail).replace('\t', " "))
                            .into_owned(),
                        theme.style(TextRole::Faint),
                    ));
                }
            } else {
                spans.push(Span::styled(title, title_style));
                if let Some(detail) = &row.detail {
                    spans.push(Span::styled(
                        format!(
                            "  {}",
                            theme
                                .chrome_text(&crate::sanitise::one_line(detail).replace('\t', " "))
                        ),
                        theme.style(TextRole::Faint),
                    ));
                }
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}

fn window(rows: &[Row], selected: usize, height: usize) -> (&[Row], usize, usize, usize) {
    if height == 0 || rows.is_empty() {
        return (&[], selected, 0, rows.len());
    }
    if selected == usize::MAX {
        let end = rows.len().min(height);
        return (&rows[..end], selected, 0, rows.len().saturating_sub(end));
    }
    let selected = selected.min(rows.len().saturating_sub(1));
    let start = selected
        .saturating_sub(height.saturating_sub(1))
        .min(rows.len().saturating_sub(height));
    let end = start.saturating_add(height).min(rows.len());
    (
        &rows[start..end],
        selected.saturating_sub(start),
        start,
        rows.len().saturating_sub(end),
    )
}

fn status(message: &str, role: TextRole, width: u16, theme: Theme) -> Vec<Line<'static>> {
    vec![clip_line(
        Line::from(Span::styled(
            crate::sanitise::one_line(message).replace('\t', " "),
            theme.style(role),
        )),
        width,
        theme,
    )]
}

pub(crate) fn scrolled_in(
    lines: Vec<Line<'static>>,
    scroll: usize,
    rows: usize,
) -> Vec<Line<'static>> {
    let rows = rows.min(usize::from(OVERLAY_ROWS));
    if rows == 0 {
        return Vec::new();
    }
    let start = scroll.min(lines.len().saturating_sub(rows));
    lines.into_iter().skip(start).take(rows).collect()
}

trait SkipLines {
    fn skip_lines(self, skip: usize, take: usize) -> Self;
}

impl SkipLines for Vec<Line<'static>> {
    fn skip_lines(self, skip: usize, take: usize) -> Self {
        self.into_iter().skip(skip).take(take).collect()
    }
}
