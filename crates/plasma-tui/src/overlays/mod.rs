//! Summoned surfaces and the request zone.
//!
//! Every overlay paints a fixed number of rows so the prompt never jumps when a
//! list is empty, still loading, failed or filtered to nothing. Only the top of
//! the stack is built, matching the input rule in [`crate::keys`].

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

/// The number of content rows every overlay reserves.
pub const OVERLAY_ROWS: u16 = 12;

/// One summoned surface drawn over the viewport.
#[derive(Debug, Clone, Default)]
pub struct OverlayView {
    pub title: String,
    pub lines: Vec<Line<'static>>,
    /// The key hint, pinned to the last row so a clipped body never hides
    /// the keys that answer the dialog.
    pub footer: Option<Line<'static>>,
}

/// Build the top overlay. `None` when nothing is summoned.
pub fn view(state: &AppState, now: f64, width: u16, theme: Theme) -> Option<OverlayView> {
    view_in(state, now, width, usize::from(OVERLAY_ROWS), theme)
}

/// Build the top overlay for a dialog body of `rows`.
pub fn view_in(
    state: &AppState,
    now: f64,
    width: u16,
    rows: usize,
    theme: Theme,
) -> Option<OverlayView> {
    let surface = state.overlays.top_surface()?;
    let mut lines = match surface_rows(state, surface) {
        Rows::Loading => status("loading", TextRole::Faint, width, theme),
        Rows::Error(error) => status(&format!("error: {error}"), TextRole::Failed, width, theme),
        Rows::Empty(message) => status(message, TextRole::Faint, width, theme),
        Rows::NoMatch(message) => status(message, TextRole::Faint, width, theme),
        Rows::Items(items) => {
            let (visible, selected) = window(&items, surface.selected(), rows);
            match surface.kind() {
                plasma_tui_core::Overlay::Sessions => {
                    sessions::lines(visible, selected, now, width, theme)
                }
                plasma_tui_core::Overlay::Models => models::lines(visible, selected, width, theme),
                plasma_tui_core::Overlay::Agents => agents::lines(visible, selected, width, theme),
                plasma_tui_core::Overlay::Questions => {
                    questions::lines(visible, selected, now, width, theme)
                }
                plasma_tui_core::Overlay::Help => help::lines(visible, selected, width, theme),
                plasma_tui_core::Overlay::Settings => {
                    settings::lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Goal => {
                    answer::lines(&items, surface.selected(), width, rows, theme)
                }
                plasma_tui_core::Overlay::Skills
                | plasma_tui_core::Overlay::Mcp
                | plasma_tui_core::Overlay::Connect => {
                    models::lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Effort => {
                    models::choice_lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Form => {
                    manage::form_lines(visible, selected, state.manage.form.as_ref(), width, theme)
                }
                plasma_tui_core::Overlay::Import => {
                    manage::import_lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Palette => palette_lines(visible, selected, width, theme),
            }
        }
    };
    let rows = rows.min(usize::from(OVERLAY_ROWS));
    let marker = marker(true, theme);
    if let Some(selected) = lines.iter().position(|line| {
        line.spans
            .first()
            .is_some_and(|span| span.content == marker)
    }) {
        lines.drain(..(selected + 1).saturating_sub(rows));
    }
    lines.resize(rows, Line::default());
    let title = match surface.kind() {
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
    Some(OverlayView {
        title,
        lines,
        footer: Some(footer_for_width(surface.kind(), width, theme)),
    })
}

/// The one format of every key hint row: `key action` parts spaced cleanly.
pub(crate) fn key_hints(parts: &[String], _theme: Theme) -> String {
    parts.join("   ")
}

/// Two-tone key hint row with a chosen gap between pairs.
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

/// Two-tone key hint row: keycap in `Dim`, action verb in `Faint`.
pub(crate) fn styled_key_hints(pairs: &[(String, &str)], theme: Theme) -> Line<'static> {
    styled_key_hints_sep(pairs, "   ", theme)
}

/// Fit key hints to `width`: tighten gaps first, then drop secondary hints
/// while preserving `enter` and `esc` (primary action and exit).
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
        Overlay::Palette | Overlay::Help => vec![("enter".into(), "run")],
        Overlay::Skills => vec![("enter".into(), "insert")],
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

/// The key hint under a list overlay: concise, key-highlighted actions without
/// static filler text.
pub fn footer(kind: plasma_tui_core::Overlay, theme: Theme) -> Line<'static> {
    styled_key_hints(&footer_pairs(kind, theme), theme)
}

/// The key hint under a list overlay, fitted to `width` so `enter` and `esc`
/// survive narrow mobile viewports.
pub fn footer_for_width(kind: plasma_tui_core::Overlay, width: u16, theme: Theme) -> Line<'static> {
    fit_key_hints(&footer_pairs(kind, theme), width, theme)
}

/// The request zone: the head form raised in `scope` (the active session and
/// active session, then its descendants), capped at
/// [`crate::layout::REQUEST_ROWS`] and scrolled by the stored offset. A request
/// raised by a descendant names the session it came from.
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

/// The request zone in at most `rows` rows, resolving descendant session ids
/// to human-readable agent names from `state` when available.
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
            .or_else(|| {
                state
                    .sessions
                    .get(sid)
                    .and_then(|s| s.agent.as_deref())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = task
            .map(|t| t.title.as_str())
            .or_else(|| {
                state
                    .sessions
                    .get(sid)
                    .and_then(|s| s.title.as_deref())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (name, title) {
            (Some(name), Some(title)) if name != title => Some(format!("{name} · {title}")),
            (Some(name), _) => Some(name.to_owned()),
            (None, Some(title)) => Some(title.to_owned()),
            (None, None) => None,
        }
    })
}

/// The request zone in at most `rows` rows.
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
    let Some(active) = scope.first().filter(|_| rows > 0) else {
        return Vec::new();
    };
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
            return questions::origin(form, theme);
        }
        let label = resolve_origin(&form.session_id).unwrap_or_else(|| form.session_id.clone());
        Line::from(vec![
            Span::styled(
                format!("{} ", theme.check()),
                theme.style(TextRole::Waiting),
            ),
            Span::styled(
                crate::sanitise::one_line(&label),
                theme.style(TextRole::AgentName),
            ),
        ])
    };
    let form = requests.form_in(scope);
    // The zone shows at most one form of this scope, and counts only the
    // waiting requests this composer can reach.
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
            lines.push(questions::origin(form, theme));
        } else if form.session_id != *active && max_rows > 3 {
            lines.push(origin(form));
        }
        let view = form::lines(
            form,
            requests.form_input(&form.id),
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
        // Keep the tabs, the question and the hints pinned, and window the
        // choices around the highlighted one.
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
        shown.push(Line::from(Span::styled(
            format!("{hidden} more waiting"),
            theme.style(TextRole::Faint),
        )));
    }
    shown
}

/// Columns reserved for the selected-row margin so rows never shift sideways.
pub fn marker(selected: bool, theme: Theme) -> String {
    if selected {
        format!("{} ", theme.arrow())
    } else {
        "  ".to_string()
    }
}

/// The label and hue for one row state.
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

/// Fixed column tracks so state and detail stay aligned across every row
/// regardless of title width.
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
                crate::sanitise::one_line(detail).replace('\t', " "),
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
            let text = format!("  {}", crate::sanitise::one_line(detail).replace('\t', " "));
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
                        crate::sanitise::one_line(detail).replace('\t', " "),
                        theme.style(TextRole::Faint),
                    ));
                }
            } else {
                spans.push(Span::styled(title, title_style));
                if let Some(detail) = &row.detail {
                    spans.push(Span::styled(
                        format!("  {}", crate::sanitise::one_line(detail).replace('\t', " ")),
                        theme.style(TextRole::Faint),
                    ));
                }
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}

/// The visible slice of a list and the selection index inside it.
fn window(rows: &[Row], selected: usize, height: usize) -> (&[Row], usize) {
    let height = height.min(usize::from(OVERLAY_ROWS));
    if selected == usize::MAX {
        return (&rows[..rows.len().min(height)], selected);
    }
    let selected = selected.min(rows.len().saturating_sub(1));
    let start = selected
        .saturating_sub(height.saturating_sub(1))
        .min(rows.len().saturating_sub(height));
    let end = start.saturating_add(height).min(rows.len());
    (&rows[start..end], selected.saturating_sub(start))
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

/// The page of a scrollable body at `scroll` within `rows`, clamped so the last
/// page stays full, and whether rows lie beyond it on either side.
pub(crate) fn scrolled_in(
    lines: Vec<Line<'static>>,
    scroll: usize,
    rows: usize,
) -> (Vec<Line<'static>>, bool) {
    let rows = rows.min(usize::from(OVERLAY_ROWS));
    if rows == 0 {
        return (Vec::new(), !lines.is_empty());
    }
    let overflow = lines.len() > rows;
    let start = scroll.min(lines.len().saturating_sub(rows));
    (lines.into_iter().skip(start).take(rows).collect(), overflow)
}

trait SkipLines {
    fn skip_lines(self, skip: usize, take: usize) -> Self;
}

impl SkipLines for Vec<Line<'static>> {
    fn skip_lines(self, skip: usize, take: usize) -> Self {
        self.into_iter().skip(skip).take(take).collect()
    }
}
