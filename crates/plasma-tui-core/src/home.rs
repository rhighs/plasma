//! The home: what Plasma is doing and what it did lately, drawn in place of
//! an empty transcript while no session is open.
//!
//! The panels are derived from state the client already holds. A new read
//! happens once, when the home opens; events keep it current afterwards.

use crate::app::AppState;
use crate::msg::Effect;
use crate::overlay::{self, Overlay, format_age, format_in, stem_state};
use crate::update::{fetch_active, open_workflow, push_overlay, select_session};
use crate::workflow::{PhaseStatus, RowState, elapsed_text};
use plasma_protocol::{TaskStatus, WorkflowStatus};

const NOW_SESSIONS: usize = 5;
const NOW_TASKS: usize = 3;
const NOW_RUNS: usize = 3;
const NOW_STEMS: usize = 3;
const RECENT: usize = 8;
const STEMS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelId {
    Now,
    Recent,
    Stems,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Session,
    Task,
    Workflow,
    Stem,
}

/// What Enter opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Session(String),
    Run(String),
    Stem(String),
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
    pub stems: Panel,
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
        [
            (PanelId::Now, &self.now),
            (PanelId::Recent, &self.recent),
            (PanelId::Stems, &self.stems),
        ]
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
    let runs = live_runs(state, now);
    let stem_runs = running_stems(state, now);
    let total = sessions.1 + tasks.1 + runs.1 + stem_runs.1;
    let mut rows = sessions.0;
    rows.extend(tasks.0);
    rows.extend(runs.0);
    rows.extend(stem_runs.0);
    Home {
        now: Panel { rows, total },
        recent: recent(state, now, here, &running_ids),
        stems: stems(state, now),
    }
}

fn running_sessions(state: &AppState, now: f64) -> ((Vec<Item>, usize), Vec<String>) {
    let mut found: Vec<(bool, f64, Item)> = Vec::new();
    for s in state.sessions.summaries() {
        if s.parent_id.is_some() || state.resumed_parent(&s.id).is_some() {
            continue;
        }
        let asking: usize = state.requests.pending_for(&s.id)
            + state
                .sessions
                .summaries()
                .into_iter()
                .filter(|c| c.parent_id.as_deref() == Some(s.id.as_str()))
                .map(|c| state.requests.pending_for(&c.id))
                .sum::<usize>();
        let running = state.sessions.is_running(&s.id);
        if !running && asking == 0 {
            continue;
        }
        let held = state
            .workflow
            .tasks()
            .any(|t| t.parent_id == s.id && t.waiting_until.is_some_and(|until| until > now));
        let (label, row_state, warn) = if asking > 0 {
            ("needs you", RowState::Waiting, false)
        } else if s.retrying {
            ("retrying", RowState::Running, true)
        } else if held {
            ("waiting", RowState::Waiting, false)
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
        .workflow
        .tasks()
        .filter(|t| {
            matches!(t.status, TaskStatus::Running | TaskStatus::Waiting)
                && t.workflow.is_none()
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

fn live_runs(state: &AppState, now: f64) -> (Vec<Item>, usize) {
    let live: Vec<_> = state
        .workflow
        .runs()
        .filter(|r| {
            matches!(
                r.status,
                WorkflowStatus::Queued | WorkflowStatus::Running | WorkflowStatus::Waiting
            )
        })
        .collect();
    let total = live.len();
    let rows = live
        .into_iter()
        .take(NOW_RUNS)
        .map(|run| {
            let proj = state.workflow.projection_for(&run.id);
            let (done, all) = proj.totals();
            let mut parts = Vec::new();
            if let Some(phase) = proj
                .phases
                .iter()
                .find(|p| p.status == PhaseStatus::Running)
            {
                parts.push(phase.title.clone());
            }
            if all > 0 {
                parts.push(format!("{done}/{all} agents"));
            }
            let cost = proj.cost();
            if cost > 0.0 {
                parts.push(format!("${cost:.2}"));
            }
            parts.push(elapsed_text(proj.elapsed(now)));
            let row_state = overlay::workflow_state(run.status);
            Item {
                kind: Kind::Workflow,
                target: Some(Target::Run(run.id.clone())),
                name: run.workflow.clone(),
                state: row_state,
                label: row_state.label().to_string(),
                warn: false,
                when: parts,
            }
        })
        .collect();
    (rows, total)
}

fn running_stems(state: &AppState, now: f64) -> (Vec<Item>, usize) {
    let live: Vec<_> = state
        .catalog
        .stems
        .items
        .iter()
        .filter_map(|s| s.last.as_ref().filter(|r| r.running).map(|r| (s, r)))
        .collect();
    let total = live.len();
    let rows = live
        .into_iter()
        .take(NOW_STEMS)
        .map(|(s, r)| Item {
            kind: Kind::Stem,
            target: Some(Target::Stem(s.name.clone())),
            name: s.name.clone(),
            state: RowState::Running,
            label: "running".to_string(),
            warn: false,
            when: vec![elapsed_text(now - r.started as f64)],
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
                    .and_then(|d| d.rsplit('/').find(|part| !part.is_empty()))
                    .unwrap_or("idle")
                    .to_string()
            },
            warn: false,
            when: vec![format_age(now, s.updated)],
        })
        .collect();
    Panel { rows, total }
}

fn stems(state: &AppState, now: f64) -> Panel {
    let mut found: Vec<_> = state.catalog.stems.items.iter().collect();
    found.sort_by(|a, b| {
        let a_next = a.next.filter(|_| a.enabled && a.error.is_none());
        let b_next = b.next.filter(|_| b.enabled && b.error.is_none());
        match (a_next, b_next) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
        .then_with(|| a.name.cmp(&b.name))
    });
    let total = found.len();
    let rows = found
        .into_iter()
        .take(STEMS)
        .map(|s| {
            let (row_state, label) = stem_state(s);
            let when = match (s.next, s.enabled && s.error.is_none(), s.last.as_ref()) {
                (Some(next), true, _) => Some(format!("next {}", format_in(now, next as f64))),
                (_, _, Some(last)) => {
                    Some(format!("last {}", format_age(now, last.started as f64)))
                }
                _ if s.schedule.is_none() && s.triggers.is_empty() => Some("manual".to_string()),
                _ => None,
            };
            Item {
                kind: Kind::Stem,
                target: Some(Target::Stem(s.name.clone())),
                name: s.name.clone(),
                state: row_state,
                label: label.to_string(),
                warn: false,
                when: when.into_iter().collect(),
            }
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

/// The reads the home needs once, when it opens: who is running, the live
/// runs and the stems. Events keep them current afterwards.
pub fn effects(state: &mut AppState) -> Vec<Effect> {
    if !state.connection.is_connected() {
        return Vec::new();
    }
    state.catalog.stems.begin();
    vec![
        fetch_active(state),
        Effect::FetchWorkflowRecent,
        Effect::FetchStems,
    ]
}

/// `/home`: leave the session and show the home.
pub(crate) fn show(state: &mut AppState) -> Vec<Effect> {
    crate::slash::leave_session(state);
    state.home_on = true;
    state.home_sel = None;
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
    let Some(sel) = state.home_selected().cloned() else {
        return Vec::new();
    };
    match sel.target {
        Target::Session(id) => {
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
        Target::Run(id) => {
            let mut effects = push_overlay(state, Overlay::Workflows);
            effects.extend(open_workflow(state, id));
            effects
        }
        Target::Stem(name) => {
            let effects = push_overlay(state, Overlay::Stems);
            let at = state
                .catalog
                .stems
                .items
                .iter()
                .position(|s| s.name == name);
            let len = state.catalog.stems.items.len();
            if let (Some(at), Some(surface)) = (at, state.overlays.surface_mut(Overlay::Stems)) {
                surface.move_selection(at as isize, len);
            }
            effects
        }
    }
}
