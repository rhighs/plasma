//! Live checklist panel above the composer (`session.todo`).
//!
//! Renders the shared root-session checklist across single-agent and multi-agent
//! runs. When parallel subagents own steps, `@owner` badges identify who holds
//! each slice; once every step settles and the run goes idle, the panel folds
//! to one quiet summary line.

use crate::layout::{clip_line, measure};
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{AppState, TodoItem, TodoStatus};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

const MAX_VISIBLE: usize = 5;

pub fn lines(state: &AppState, now: f64, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let items = state.active_todos();
    if width < 8 || items.is_empty() {
        return Vec::new();
    }
    let done = items
        .iter()
        .filter(|i| matches!(i.status, TodoStatus::Done | TodoStatus::Skipped))
        .count();
    let running = state.starting_turn().is_some()
        || state
            .active_session()
            .is_some_and(|sid| state.sessions.is_running(sid));
    let all_settled = done == items.len();
    if all_settled && !running {
        return vec![clip_line(
            Line::from(vec![
                Span::styled(format!(" {} ", theme.check()), theme.style(TextRole::Done)),
                Span::styled(
                    format!(
                        "{done}/{} task{} completed",
                        items.len(),
                        if items.len() == 1 { "" } else { "s" }
                    ),
                    theme.style(TextRole::Faint),
                ),
            ]),
            width,
            theme,
        )];
    }

    let show_owners = items.iter().any(|i| {
        i.owner
            .as_deref()
            .is_some_and(|o| !o.eq_ignore_ascii_case("lead"))
    });
    let mut out = Vec::new();
    out.push(clip_line(
        Line::from(vec![
            Span::styled(
                " Tasks".to_owned(),
                theme.style(TextRole::Dim).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {done}/{}", items.len()),
                theme.style(TextRole::Faint),
            ),
        ]),
        width,
        theme,
    ));

    let window = visible_window(items);
    let hidden = items.len().saturating_sub(window.len());
    for item in &items[window] {
        out.push(item_line(item, show_owners, now, width, theme));
    }
    if hidden > 0 {
        out.push(clip_line(
            Line::from(Span::styled(
                format!("   +{hidden} more"),
                theme.style(TextRole::Faint),
            )),
            width,
            theme,
        ));
    }
    out
}

fn visible_window(items: &[TodoItem]) -> std::ops::Range<usize> {
    let total = items.len();
    if total <= MAX_VISIBLE {
        return 0..total;
    }
    let focus = items
        .iter()
        .position(|i| i.status == TodoStatus::InProgress)
        .or_else(|| items.iter().position(|i| i.status == TodoStatus::Failed))
        .or_else(|| items.iter().position(|i| i.status == TodoStatus::Pending))
        .unwrap_or(total.saturating_sub(1));
    let half = MAX_VISIBLE / 2;
    let start = focus.saturating_sub(half).min(total - MAX_VISIBLE);
    start..(start + MAX_VISIBLE)
}

fn item_line(
    item: &TodoItem,
    show_owners: bool,
    now: f64,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let (glyph, glyph_role, title_role, bold) = match item.status {
        TodoStatus::Done => (theme.check(), TextRole::Done, TextRole::Faint, false),
        TodoStatus::InProgress => (
            theme.spinner(now),
            TextRole::Running,
            TextRole::Primary,
            true,
        ),
        TodoStatus::Pending => (
            theme.pending_circle(),
            TextRole::Faint,
            TextRole::Dim,
            false,
        ),
        TodoStatus::Skipped => (theme.range(), TextRole::Faint, TextRole::Faint, false),
        TodoStatus::Failed => (theme.cross(), TextRole::Failed, TextRole::Failed, false),
    };
    let mut title_style = theme.style(title_role);
    if bold {
        title_style = title_style.add_modifier(Modifier::BOLD);
    }
    let owner = item
        .owner
        .as_deref()
        .filter(|o| !o.is_empty() && (show_owners || !o.eq_ignore_ascii_case("lead")));
    const OWNER_COL: usize = 16;
    let mut spans = vec![Span::styled(
        format!("   {glyph} "),
        theme.style(glyph_role),
    )];
    let clean = |input: &str| one_line(input).replace('\t', " ");
    if show_owners && usize::from(width) >= 40 {
        let title_col = usize::from(width).saturating_sub(5 + 2 + OWNER_COL).max(8);
        let title = crate::layout::fit_end(&clean(&item.title), title_col, theme.overflow());
        let used = measure(&title);
        spans.push(Span::styled(title, title_style));
        if let Some(owner) = owner {
            let tag =
                crate::layout::fit_end(&format!("@{}", clean(owner)), OWNER_COL, theme.overflow());
            let pad = title_col.saturating_sub(used);
            spans.push(Span::raw(" ".repeat(pad + 2)));
            spans.push(Span::styled(tag, theme.style(TextRole::AgentName)));
        }
    } else {
        let owner_tag = owner.map(|o| format!("  @{}", clean(o)));
        let owner_w = owner_tag.as_deref().map_or(0, measure);
        let title_room = usize::from(width).saturating_sub(5 + owner_w).max(4);
        let title = crate::layout::fit_end(&clean(&item.title), title_room, theme.overflow());
        spans.push(Span::styled(title, title_style));
        if let Some(tag) = owner_tag {
            spans.push(Span::styled(tag, theme.style(TextRole::AgentName)));
        }
    }
    clip_line(Line::from(spans), width, theme)
}
