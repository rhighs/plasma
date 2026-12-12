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
    if done == items.len() {
        return Vec::new();
    }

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

    let panel = crate::agents::panel(state);
    let lead_live = state
        .active_session()
        .is_some_and(|sid| state.sessions.is_running(sid))
        || state.starting_turn().is_some();
    let live = |owner: Option<&str>| match owner {
        None => lead_live,
        Some(name) => panel.agents.iter().skip(1).any(|a| {
            a.kind == crate::agents::RowKind::Agent
                && a.name.eq_ignore_ascii_case(name)
                && crate::agents::live(a.status)
        }),
    };
    let rows = tree_rows(items);
    let window = visible_window(&rows);
    let hidden = rows.len().saturating_sub(window.len());
    for row in &rows[window] {
        out.push(match row {
            Row::Item {
                item,
                more_siblings,
            } => item_line(
                item,
                *more_siblings,
                live(owner_of(item)),
                now,
                width,
                theme,
            ),
            Row::Owner { name, items } => {
                owner_line(name, items, live(Some(name)), now, width, theme)
            }
        });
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

enum Row<'a> {
    Item {
        item: &'a TodoItem,
        more_siblings: Option<bool>,
    },
    Owner {
        name: &'a str,
        items: Vec<&'a TodoItem>,
    },
}

impl Row<'_> {
    fn status(&self) -> TodoStatus {
        match self {
            Row::Item { item, .. } => item.status,
            Row::Owner { items, .. } => group_status(items),
        }
    }
}

fn group_status(items: &[&TodoItem]) -> TodoStatus {
    let any = |status| items.iter().any(|item| item.status == status);
    if any(TodoStatus::InProgress) {
        TodoStatus::InProgress
    } else if any(TodoStatus::Failed) {
        TodoStatus::Failed
    } else if any(TodoStatus::Pending) {
        TodoStatus::Pending
    } else {
        TodoStatus::Done
    }
}

fn owner_of(item: &TodoItem) -> Option<&str> {
    item.owner
        .as_deref()
        .map(str::trim)
        .filter(|owner| !owner.is_empty() && !owner.eq_ignore_ascii_case("lead"))
}

fn tree_rows(items: &[TodoItem]) -> Vec<Row<'_>> {
    let mut rows: Vec<Row> = items
        .iter()
        .filter(|item| owner_of(item).is_none())
        .map(|item| Row::Item {
            item,
            more_siblings: None,
        })
        .collect();
    let mut groups: Vec<(&str, Vec<&TodoItem>)> = Vec::new();
    for item in items {
        let Some(owner) = owner_of(item) else {
            continue;
        };
        match groups
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(owner))
        {
            Some((_, members)) => members.push(item),
            None => groups.push((owner, vec![item])),
        }
    }
    for (name, members) in groups {
        let last = members.len() - 1;
        let children: Vec<Row> = members
            .iter()
            .enumerate()
            .map(|(index, item)| Row::Item {
                item,
                more_siblings: Some(index != last),
            })
            .collect();
        rows.push(Row::Owner {
            name,
            items: members,
        });
        rows.extend(children);
    }
    rows
}

fn visible_window(rows: &[Row]) -> std::ops::Range<usize> {
    let total = rows.len();
    if total <= MAX_VISIBLE {
        return 0..total;
    }
    let focus = rows
        .iter()
        .position(|row| row.status() == TodoStatus::InProgress)
        .or_else(|| {
            rows.iter()
                .position(|row| row.status() == TodoStatus::Failed)
        })
        .or_else(|| {
            rows.iter()
                .position(|row| row.status() == TodoStatus::Pending)
        })
        .unwrap_or(total.saturating_sub(1));
    let half = MAX_VISIBLE / 2;
    let start = focus.saturating_sub(half).min(total - MAX_VISIBLE);
    start..(start + MAX_VISIBLE)
}

fn status_look(
    status: TodoStatus,
    live: bool,
    now: f64,
    theme: Theme,
) -> (&'static str, TextRole, TextRole, bool) {
    match status {
        TodoStatus::Done => (theme.check(), TextRole::Done, TextRole::Faint, false),
        TodoStatus::InProgress if !live => {
            (theme.dotted(), TextRole::Waiting, TextRole::Primary, false)
        }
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
    }
}

fn owner_line(
    name: &str,
    items: &[&TodoItem],
    live: bool,
    now: f64,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let (glyph, glyph_role, _, _) = status_look(group_status(items), live, now, theme);
    let done = items
        .iter()
        .filter(|item| matches!(item.status, TodoStatus::Done | TodoStatus::Skipped))
        .count();
    let count = format!("  {done}/{}", items.len());
    let room = usize::from(width)
        .saturating_sub(5 + measure(&count))
        .max(4);
    let label = format!("@{}", one_line(name));
    clip_line(
        Line::from(vec![
            Span::styled(format!("   {glyph} "), theme.style(glyph_role)),
            Span::styled(
                crate::layout::fit_end(&label, room, theme.overflow()),
                theme
                    .style(TextRole::AgentName)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(count, theme.style(TextRole::Faint)),
        ]),
        width,
        theme,
    )
}

fn item_line(
    item: &TodoItem,
    more_siblings: Option<bool>,
    live: bool,
    now: f64,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let (glyph, glyph_role, title_role, bold) = status_look(item.status, live, now, theme);
    let mut title_style = theme.style(title_role);
    if bold {
        title_style = title_style.add_modifier(Modifier::BOLD);
    }
    let (lead, lead_width) = match more_siblings {
        Some(more) => (
            format!("   {}", theme.tree_branch(more, true)),
            3 + measure(theme.tree_branch(more, true)),
        ),
        None => ("   ".to_owned(), 3),
    };
    let title_room = usize::from(width)
        .saturating_sub(lead_width + measure(glyph) + 1)
        .max(4);
    let title = crate::layout::fit_end(&one_line(&item.title), title_room, theme.overflow());
    clip_line(
        Line::from(vec![
            Span::styled(lead, theme.style(TextRole::Faint)),
            Span::styled(format!("{glyph} "), theme.style(glyph_role)),
            Span::styled(title, title_style),
        ]),
        width,
        theme,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ColorTier, GlyphTier};

    fn item(id: &str, title: &str, status: TodoStatus, owner: Option<&str>) -> TodoItem {
        TodoItem {
            id: id.into(),
            title: title.into(),
            status,
            owner: owner.map(Into::into),
        }
    }

    fn render(items: &[TodoItem], glyph: GlyphTier) -> Vec<String> {
        let theme = Theme::new(ColorTier::Mono, glyph);
        tree_rows(items)
            .iter()
            .map(|row| match row {
                Row::Item {
                    item,
                    more_siblings,
                } => item_line(item, *more_siblings, true, 0.0, 60, theme).to_string(),
                Row::Owner { name, items } => {
                    owner_line(name, items, true, 0.0, 60, theme).to_string()
                }
            })
            .collect()
    }

    #[test]
    fn owned_items_nest_under_their_owner_with_tree_branches() {
        let items = [
            item("1", "Plan", TodoStatus::Done, Some("lead")),
            item("2", "Fix cli", TodoStatus::Done, Some("cli")),
            item("3", "Fix tui", TodoStatus::InProgress, Some("CLI")),
            item("4", "Docs", TodoStatus::Pending, Some("docs")),
        ];
        let rows = render(&items, GlyphTier::Blocks);
        assert_eq!(rows.len(), 6);
        assert!(rows[0].contains("Plan") && !rows[0].contains('@'));
        assert!(rows[1].contains("@cli") && rows[1].contains("1/2"));
        assert!(rows[2].contains("├─") && rows[2].contains("Fix cli"));
        assert!(rows[3].contains("└─") && rows[3].contains("Fix tui"));
        assert!(rows[4].contains("@docs") && rows[4].contains("0/1"));
        assert!(rows[5].contains("└─") && rows[5].contains("Docs"));
    }

    #[test]
    fn ascii_theme_uses_ascii_branches() {
        let items = [item("1", "Fix cli", TodoStatus::Pending, Some("cli"))];
        let rows = render(&items, GlyphTier::Ascii);
        assert!(rows[1].contains("+-"), "{rows:?}");
        assert!(rows.iter().all(|row| row.is_ascii()), "{rows:?}");
    }

    #[test]
    fn a_group_shows_its_most_urgent_child_status() {
        let items = [
            item("1", "a", TodoStatus::Done, Some("w")),
            item("2", "b", TodoStatus::Failed, Some("w")),
            item("3", "c", TodoStatus::Pending, Some("w")),
        ];
        let owned: Vec<&TodoItem> = items.iter().collect();
        assert_eq!(group_status(&owned), TodoStatus::Failed);
        assert_eq!(group_status(&owned[..1]), TodoStatus::Done);
    }

    #[test]
    fn an_in_progress_step_spins_only_while_its_owner_works() {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(ColorTier::Mono, glyph);
            let step = item("1", "Ship", TodoStatus::InProgress, None);
            let busy = item_line(&step, None, true, 0.0, 60, theme).to_string();
            let idle = item_line(&step, None, false, 0.0, 60, theme).to_string();
            assert!(busy.contains(theme.spinner(0.0)), "{busy}");
            assert!(idle.contains(theme.dotted()), "{idle}");
            assert!(!idle.contains(theme.spinner(0.0)), "{idle}");
        }
    }
}
