//! The home: what Plasma is doing and what it did lately, drawn in place of
//! an empty transcript while no session is open.
//!
//! The panels are derived from state the client already holds. A new read
//! happens once, when the home opens; events keep it current afterwards.

use crate::app::AppState;
use crate::msg::Effect;
use crate::overlay::{RowState, format_age};
use crate::update::{fetch_active, select_session};
use plasma_protocol::TaskStatus;
use std::collections::HashMap;

const NOW_SESSIONS: usize = 5;
const NOW_TASKS: usize = 3;
const RECENT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelId {
    Now,
    Recent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Session,
    Task,
}

/// What Enter opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Session(String),
}

/// One row, `{name} · {state} · {when}`.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub target: Option<Target>,
    pub name: String,
    pub state: RowState,
    pub label: String,
    /// A state that wants a warning hue, such as a provider retry.
    pub warn: bool,
    /// The facts after the state, joined by the theme separator.
    pub when: Vec<String>,
}

/// The rows of one panel and how many exist beyond the ones kept.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Panel {
    pub rows: Vec<Item>,
    pub total: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Home {
    pub now: Panel,
    pub recent: Panel,
}

/// The row Enter would open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    pub panel: PanelId,
    pub target: Target,
}

impl Home {
    /// The rows a selection can land on, in reading order.
    pub fn selectable(&self) -> Vec<(PanelId, &Item)> {
        [(PanelId::Now, &self.now), (PanelId::Recent, &self.recent)]
            .into_iter()
            .flat_map(|(id, panel)| panel.rows.iter().map(move |item| (id, item)))
            .filter(|(_, item)| item.target.is_some())
            .collect()
    }

    pub fn is_selected(&self, panel: PanelId, item: &Item, sel: Option<&Selected>) -> bool {
        sel.is_some_and(|sel| {
            sel.panel == panel && item.target.as_ref().is_some_and(|t| *t == sel.target)
        })
    }
}

impl AppState {
    /// The home shows while no session is open and `/home` asked for it.
    pub fn home_visible(&self) -> bool {
        self.active_session.is_none() && self.home_on
    }

    /// The selection, which only exists while the draft is empty.
    pub fn home_selected(&self) -> Option<&Selected> {
        self.home_sel
            .as_ref()
            .filter(|_| self.home_visible() && self.composer.draft().is_empty())
    }

    /// Whether the arrows and tab move the home's selection.
    pub fn home_navigates(&self) -> bool {
        self.home_visible()
            && self.composer.draft().is_empty()
            && self.composer.mode() != crate::composer::Mode::Shell
            && !home(self).selectable().is_empty()
    }

    /// Whether something on the home moves with the clock.
    pub fn home_live(&self) -> bool {
        self.home_visible() && !home(self).now.rows.is_empty()
    }
}

pub fn home(state: &AppState) -> Home {
    let now = state.connection.now();
    let here = state.location.directory();
    let (sessions, running_ids) = running_sessions(state, now);
    let tasks = running_tasks(state, now);
    let total = sessions.1 + tasks.1;
    let mut rows = sessions.0;
    rows.extend(tasks.0);
    Home {
        now: Panel { rows, total },
        recent: recent(state, now, here, &running_ids),
    }
}

fn running_sessions(state: &AppState, now: f64) -> ((Vec<Item>, usize), Vec<String>) {
    let summaries = state.sessions.summaries();
    let mut child_pending: HashMap<&str, usize> = HashMap::new();
    for s in &summaries {
        if let Some(parent_id) = s.parent_id.as_deref() {
            let pending = state.requests.pending_for(&s.id);
            if pending > 0 {
                *child_pending.entry(parent_id).or_default() += pending;
            }
        }
    }
    let mut found: Vec<(bool, f64, Item)> = Vec::new();
    for s in summaries {
        if s.parent_id.is_some() || state.resumed_parent(&s.id).is_some() {
            continue;
        }
        let asking = state.requests.pending_for(&s.id)
            + child_pending.get(s.id.as_str()).copied().unwrap_or(0);
        let running = state.sessions.is_running(&s.id);
        if !running && asking == 0 {
            continue;
        }
        let (label, row_state, warn) = if asking > 0 {
            ("needs you", RowState::Waiting, false)
        } else if s.retrying {
            ("retrying", RowState::Running, true)
        } else {
            ("working", RowState::Running, false)
        };
        found.push((
            asking > 0,
            s.updated,
            Item {
                kind: Kind::Session,
                target: Some(Target::Session(s.id.clone())),
                name: title(s.title.as_deref()),
                state: row_state,
                label: label.to_string(),
                warn,
                when: s
                    .running_since
                    .map(|since| elapsed_text(now - since))
                    .into_iter()
                    .collect(),
            },
        ));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    let ids = found
        .iter()
        .filter_map(|(_, _, item)| match &item.target {
            Some(Target::Session(id)) => Some(id.clone()),
            _ => None,
        })
        .collect();
    let total = found.len();
    let rows = found
        .into_iter()
        .take(NOW_SESSIONS)
        .map(|(_, _, item)| item)
        .collect();
    ((rows, total), ids)
}

fn running_tasks(state: &AppState, now: f64) -> (Vec<Item>, usize) {
    let mut tasks: Vec<_> = state
        .tasks
        .tasks()
        .filter(|t| {
            matches!(t.status, TaskStatus::Running | TaskStatus::Waiting)
                && t.kind.as_deref() != Some("resumed")
        })
        .collect();
    tasks.sort_by(|a, b| {
        b.time
            .updated
            .total_cmp(&a.time.updated)
            .then_with(|| a.id.cmp(&b.id))
    });
    let total = tasks.len();
    let rows = tasks
        .into_iter()
        .take(NOW_TASKS)
        .map(|t| {
            let (label, row_state) = match t.status {
                TaskStatus::Waiting => ("needs you", RowState::Waiting),
                _ => ("working", RowState::Running),
            };
            Item {
                kind: Kind::Task,
                target: t.session_id.clone().map(Target::Session),
                name: title(Some(&t.title)),
                state: row_state,
                label: label.to_string(),
                warn: false,
                when: vec![elapsed_text(now - t.time.started.unwrap_or(t.time.created))],
            }
        })
        .collect();
    (rows, total)
}

fn recent(state: &AppState, now: f64, here: Option<&str>, running: &[String]) -> Panel {
    let mut found: Vec<_> = state
        .sessions
        .summaries()
        .into_iter()
        .filter(|s| {
            s.parent_id.is_none()
                && state.resumed_parent(&s.id).is_none()
                && !running.contains(&s.id)
        })
        .collect();
    found.sort_by(|a, b| {
        let a_here = a.directory.as_deref() == here;
        let b_here = b.directory.as_deref() == here;
        b_here
            .cmp(&a_here)
            .then_with(|| b.updated.total_cmp(&a.updated))
            .then_with(|| a.id.cmp(&b.id))
    });
    let total = found.len();
    let rows = found
        .into_iter()
        .take(RECENT)
        .map(|s| Item {
            kind: Kind::Session,
            target: Some(Target::Session(s.id.clone())),
            name: title(s.title.as_deref()),
            state: RowState::Idle,
            label: if s.missing {
                "missing".to_string()
            } else {
                s.directory
                    .as_deref()
                    .and_then(|d| d.rsplit(['/', '\\']).find(|part| !part.is_empty()))
                    .unwrap_or("idle")
                    .to_string()
            },
            warn: false,
            when: vec![format_age(now, s.updated)],
        })
        .collect();
    Panel { rows, total }
}

fn title(text: Option<&str>) -> String {
    text.map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("untitled")
        .to_string()
}

/// Read active sessions when the home opens. Events keep them current.
pub fn effects(state: &mut AppState) -> Vec<Effect> {
    if !state.connection.is_connected() {
        return Vec::new();
    }
    vec![fetch_active(state)]
}

/// `/home`: leave the session and show the home.
pub(crate) fn show(state: &mut AppState) -> Vec<Effect> {
    let prior = state.active_session.clone();
    crate::slash::leave_session(state);
    state.home_on = true;
    state.home_sel = None;
    state.home_return = prior;
    state.home_return_rev = state
        .home_return
        .as_ref()
        .map(|_| state.composer.revision());
    effects(state)
}

/// Move the selection one row, wrapping; the first move lands on the first
/// or last row.
pub(crate) fn step(state: &mut AppState, delta: isize) {
    if !state.home_navigates() {
        return;
    }
    let all = home(state);
    let rows = all.selectable();
    let cur = state.home_selected().and_then(|sel| {
        rows.iter()
            .position(|(p, i)| all.is_selected(*p, i, Some(sel)))
    });
    let len = rows.len() as isize;
    let next = match cur {
        None if delta < 0 => len - 1,
        None => 0,
        Some(i) => (i as isize + delta).rem_euclid(len),
    };
    let Some((panel, item)) = rows.get(next as usize) else {
        return;
    };
    let Some(target) = item.target.clone() else {
        return;
    };
    state.home_sel = Some(Selected {
        panel: *panel,
        target,
    });
}

/// Enter on the selected row, through the action that already opens it.
pub(crate) fn open(state: &mut AppState) -> Vec<Effect> {
    let Some(Target::Session(id)) = state.home_selected().map(|sel| sel.target.clone()) else {
        return Vec::new();
    };
    state.home_sel = None;
    if state.sessions.get(&id).is_some_and(|s| s.missing) {
        crate::slash::warn(
            state,
            "that session's directory no longer exists; /cd to another directory first",
        );
        return Vec::new();
    }
    select_session(state, &id)
}

/// A compact elapsed time: `51s`, `3m43s`, `2h05m`, `1d03h`.
fn elapsed_text(milliseconds: f64) -> String {
    let seconds = (milliseconds.max(0.0) / 1000.0).floor() as u64;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m{:02}s", seconds % 60);
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h{:02}m", minutes % 60);
    }
    format!("{}d{:02}h", hours / 24, hours % 24)
}
