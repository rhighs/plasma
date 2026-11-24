//! Summoned surfaces and the request zone.
//!
//! Every overlay paints a fixed number of rows so the prompt never jumps when a
//! list is empty, still loading, failed or filtered to nothing. Only the top of
//! the stack is built, matching the input rule in [`crate::keys`].

pub mod agents;
pub mod answer;
pub mod form;
pub mod help;
mod inspect;
pub mod manage;
pub mod models;
pub mod permission;
mod questions;
mod search;
pub mod sessions;
mod settings;
mod stems;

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
    if surface.kind() == plasma_tui_core::Overlay::Search {
        return Some(search::view(state, width, rows, theme));
    }
    if surface.kind() == plasma_tui_core::Overlay::Inspect {
        return Some(inspect::view(
            state,
            surface.inspect_tab(),
            width,
            rows,
            theme,
        ));
    }
    if surface.kind() == plasma_tui_core::Overlay::Workflows
        && let Some(view) = crate::workflow::overlay(state, width, rows, theme)
    {
        return Some(view);
    }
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
                plasma_tui_core::Overlay::Answer | plasma_tui_core::Overlay::Goal => {
                    answer::lines(&items, surface.selected(), width, theme)
                }
                plasma_tui_core::Overlay::Inspect
                | plasma_tui_core::Overlay::Search
                | plasma_tui_core::Overlay::Skills
                | plasma_tui_core::Overlay::Mcp
                | plasma_tui_core::Overlay::Aclp
                | plasma_tui_core::Overlay::Connect => {
                    models::lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Themes | plasma_tui_core::Overlay::Effort => {
                    models::choice_lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Stems => {
                    stems::lines(state, visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Form => {
                    manage::form_lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Import => {
                    manage::import_lines(visible, selected, width, theme)
                }
                plasma_tui_core::Overlay::Palette => palette_lines(visible, selected, width, theme),
                plasma_tui_core::Overlay::Workflows => {
                    crate::workflow::list::lines(visible, selected, now, width, theme)
                }
                plasma_tui_core::Overlay::Approvals => {
                    crate::workflow::approvals(state, visible, selected, width, theme)
                }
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
            "{} {} {}",
            surface.kind().title(),
            theme.separator(),
            if state.sessions.here_only {
                "this directory"
            } else {
                "all directories"
            }
        ),
        plasma_tui_core::Overlay::Form => match state.manage.form.as_ref().map(|f| f.kind) {
            Some(plasma_tui_core::manage::Kind::McpAdd) => "add mcp server".to_string(),
            Some(plasma_tui_core::manage::Kind::McpEdit) => "edit mcp server".to_string(),
            Some(plasma_tui_core::manage::Kind::AclpAdd) => "add aclp server".to_string(),
            None => "server".to_string(),
        },
        plasma_tui_core::Overlay::Answer if state.pending_details.is_some() => {
            "pending prompts".to_string()
        }
        kind => kind.title().to_string(),
    };
    Some(OverlayView {
        title,
        lines,
        footer: Some(footer(surface.kind(), theme)),
    })
}

/// The one format of every key hint row: `key action` parts joined by the
/// theme separator.
pub(crate) fn key_hints(parts: &[String], theme: Theme) -> String {
    parts.join(&format!(" {} ", theme.separator()))
}

/// The key hint under a list overlay: what enter does, then moving,
/// filtering and closing. These keys are fixed, so the hint never drifts
/// from the keymap.
pub fn footer(kind: plasma_tui_core::Overlay, theme: Theme) -> Line<'static> {
    use plasma_tui_core::Overlay;
    let accept = match kind {
        Overlay::Sessions => Some("switch"),
        Overlay::Models => Some("switch model"),
        Overlay::Agents => Some("open"),
        Overlay::Questions => Some("answer"),
        Overlay::Workflows => Some("open"),
        Overlay::Palette => Some("run"),
        Overlay::Help => Some("use"),
        Overlay::Skills => Some("insert"),
        Overlay::Mcp => Some("connect or disconnect"),
        Overlay::Aclp => Some("details"),
        Overlay::Stems => Some("open the latest run"),
        Overlay::Form => Some("next or confirm"),
        Overlay::Import => Some("import"),
        Overlay::Connect => Some("connect"),
        Overlay::Themes => Some("apply"),
        Overlay::Effort => Some("set effort"),
        Overlay::Settings => Some("change"),
        Overlay::Search
        | Overlay::Inspect
        | Overlay::Approvals
        | Overlay::Answer
        | Overlay::Goal => None,
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(accept) = accept {
        if kind == Overlay::Settings {
            parts.push(format!(
                "enter or {}{} {accept}",
                theme.left(),
                theme.right()
            ));
        } else {
            parts.push(format!("enter {accept}"));
        }
        parts.push(format!("{}{} move", theme.up(), theme.down()));
        let keys = match kind {
            Overlay::Mcp => Some("a add, e edit, d delete, i import, l login, x logout, r reload"),
            Overlay::Aclp => Some("a add, d delete, t test, e toggle, r reload"),
            Overlay::Stems => Some("n new, r run, p pause, m model, d delete"),
            Overlay::Questions => Some("d dismiss"),
            Overlay::Settings => Some("type to filter"),
            Overlay::Form => Some("type to fill, space changes a choice"),
            Overlay::Import => Some("space marks, a marks all"),
            _ => None,
        };
        parts.push(keys.unwrap_or("type to filter").to_string());
        if kind == Overlay::Sessions {
            parts.push("r resume".to_string());
            parts.push("tab all or this directory".to_string());
        }
    }
    if kind == Overlay::Approvals {
        parts.push(format!("{}{} move", theme.up(), theme.down()));
        parts.push("x revoke".to_string());
    }
    parts.push("esc close".to_string());
    Line::from(Span::styled(
        key_hints(&parts, theme),
        theme.style(TextRole::Faint),
    ))
}

/// The request zone: the head permission and head form raised in `scope` (the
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

/// The request zone in at most `rows` rows.
pub fn request_zone_in(
    requests: &Requests,
    scope: &[String],
    width: u16,
    rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let Some(active) = scope.first().filter(|_| rows > 0) else {
        return Vec::new();
    };
    let origin = |session_id: &str| {
        Line::from(Span::styled(
            format!(
                "{} from subagent {}",
                theme.arrow(),
                crate::sanitise::one_line(session_id)
            ),
            theme.style(TextRole::Faint),
        ))
    };
    let permission = requests.permission_in(scope);
    let form = requests.form_in(scope);
    // The zone shows at most one permission and one form of this scope, and
    // counts only the waiting requests this composer can reach.
    let shown = usize::from(permission.is_some()) + usize::from(form.is_some());
    let in_scope = |session_id: &String| scope.contains(session_id);
    let hidden = (requests
        .permissions()
        .iter()
        .filter(|request| in_scope(&request.session_id))
        .count()
        + requests
            .forms()
            .iter()
            .filter(|form| in_scope(&form.session_id) && !plasma_tui_core::is_posted(form))
            .count())
    .saturating_sub(shown);
    let hidden_row = hidden > 0 && rows > if form.is_some() { 3 } else { 1 };
    let max_rows = rows.saturating_sub(usize::from(hidden_row));
    let mut lines: Vec<Line<'static>> = Vec::new();
    if let Some(request) = permission {
        if request.session_id != *active {
            lines.push(origin(&request.session_id));
        }
        lines.extend(permission::lines(request, width, theme));
    }
    let mut form_rows = None;
    if let Some(form) = form {
        if plasma_tui_core::is_posted(form) {
            lines.push(questions::origin(form, theme));
        } else if form.session_id != *active && (permission.is_some() || max_rows > 3) {
            lines.push(origin(&form.session_id));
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
        // A form owns the keys when no permission is shown: keep the tabs,
        // the question and the hints pinned, and window the choices around
        // the highlighted one.
        Some((head, focus, tail)) if permission.is_none() && lines.len() > max_rows => {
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
        RowState::Cancelled | RowState::Interrupted => ("cancelled", TextRole::Queued),
        RowState::Unknown => ("unknown", TextRole::Faint),
    }
}

/// One list row: marker, title, detail, state and an optional trailing fact.
pub fn row_line(
    row: &Row,
    selected: bool,
    trailing: Option<String>,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let (label, role) = state_label(row.state);
    let mut spans = vec![
        Span::styled(marker(selected, theme), theme.style(TextRole::Primary)),
        Span::styled(
            crate::sanitise::sanitise(&row.title),
            theme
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
                }),
        ),
        Span::styled(
            format!(" {} ", theme.separator()),
            theme.style(TextRole::Faint),
        ),
        Span::styled(label, theme.style(role)),
    ];
    if let Some(detail) = &row.detail {
        spans.push(Span::styled(
            format!(
                " {} {}",
                theme.separator(),
                crate::sanitise::one_line(detail)
            ),
            theme.style(TextRole::Faint),
        ));
    }
    if let Some(trailing) = trailing {
        spans.push(Span::styled(trailing, theme.style(TextRole::Faint)));
    }
    clip_line(Line::from(spans), width, theme)
}

fn palette_lines(rows: &[Row], selected: usize, width: u16, theme: Theme) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let selected = index == selected;
            let mut spans = vec![
                Span::styled(marker(selected, theme), theme.style(TextRole::Primary)),
                Span::styled(
                    crate::sanitise::sanitise(&row.title),
                    theme
                        .style(if selected {
                            TextRole::FormSelected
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
            if let Some(detail) = &row.detail {
                spans.push(Span::styled(
                    format!(
                        " {} {}",
                        theme.separator(),
                        crate::sanitise::one_line(detail)
                    ),
                    theme.style(TextRole::Faint),
                ));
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
            crate::sanitise::sanitise(message),
            theme.style(role),
        )),
        width,
        theme,
    )]
}

/// The page of a scrollable body at `scroll`, clamped so the last page stays
/// full, and whether rows lie beyond it on either side.
pub(crate) fn scrolled(lines: Vec<Line<'static>>, scroll: usize) -> (Vec<Line<'static>>, bool) {
    let rows = usize::from(OVERLAY_ROWS);
    let overflow = lines.len() > rows;
    let start = scroll.min(lines.len().saturating_sub(rows));
    (lines.into_iter().skip(start).take(rows).collect(), overflow)
}

pub(crate) fn pad(lines: &mut Vec<Line<'static>>) {
    let rows = usize::from(OVERLAY_ROWS);
    if lines.len() < rows {
        lines.resize(rows, Line::default());
    }
    lines.truncate(rows);
}

trait SkipLines {
    fn skip_lines(self, skip: usize, take: usize) -> Self;
}

impl SkipLines for Vec<Line<'static>> {
    fn skip_lines(self, skip: usize, take: usize) -> Self {
        self.into_iter().skip(skip).take(take).collect()
    }
}
