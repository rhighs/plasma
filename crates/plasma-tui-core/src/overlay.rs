//! Summoned surfaces, their row models and per-session display preferences.
//!
//! Only the top surface receives input. Rows are derived here from state so the
//! renderer chooses colors and widths but never decides what exists. Every
//! surface distinguishes loading, error, zero rows and no filter match so the
//! renderer can reserve one fixed height for all four.

use crate::app::AppState;
use crate::commands::{self, Group};
use crate::settings::{Setting, screen_label};
use plasma_protocol::TaskStatus;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowState {
    Idle,
    Pending,
    Ready,
    Blocked,
    Running,
    Waiting,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
    #[default]
    Unknown,
}

/// One summoned surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Overlay {
    Sessions,
    Models,
    Help,
    Agents,
    Questions,
    Palette,
    Skills,
    Mcp,
    /// The form `/mcp` opens to add or edit a server.
    Form,
    /// The servers other harnesses configure, to import.
    Import,
    /// Integrations `/connect` can add a key to.
    Connect,
    Settings,
    Goal,
    /// The reasoning effort levels of the session's model.
    Effort,
}

impl Overlay {
    /// The title drawn over the surface.
    pub fn title(self) -> &'static str {
        match self {
            Self::Sessions => "sessions",
            Self::Models => "models",
            Self::Help => "help",
            Self::Agents => "tasks",
            Self::Questions => "questions",
            Self::Palette => "commands",
            Self::Skills => "skills",
            Self::Mcp => "mcp servers",
            Self::Form => "form",
            Self::Import => "import mcp servers",
            Self::Connect => "integrations",
            Self::Settings => "settings",
            Self::Goal => "goal",
            Self::Effort => "effort",
        }
    }

    /// Whether arrow keys move a row selection.
    pub fn selectable(self) -> bool {
        true
    }

    /// Whether typing filters the rows of this overlay.
    pub fn filterable(self) -> bool {
        !matches!(
            self,
            Self::Mcp | Self::Form | Self::Import | Self::Questions | Self::Settings | Self::Goal
        )
    }

    /// The line shown before the first read completes.
    pub fn empty_message(self) -> &'static str {
        match self {
            Self::Sessions => "no sessions",
            Self::Models => "no models",
            Self::Help => "no help",
            Self::Agents => "no tasks",
            Self::Questions => "no questions waiting",
            Self::Palette => "no commands",
            Self::Skills => "no skills installed",
            Self::Mcp => "no mcp servers; a adds one, i imports from Codex or opencode",
            Self::Form => "no form",
            Self::Import => "no servers found in Codex or opencode",
            Self::Connect => "no integrations",
            Self::Settings => "no settings",
            Self::Goal => "no goal set",
            Self::Effort => {
                "this model has no effort levels; declare [[providers.<name>.models]] efforts in config.toml, or set discovery = \"litellm\" on a gateway provider"
            }
        }
    }

    /// The message shown when a filter matches nothing.
    pub fn no_match_message(self) -> &'static str {
        match self {
            Self::Sessions => "no matching sessions",
            Self::Models => "no matching models",
            Self::Help => "no matching help",
            Self::Agents => "no matching tasks",
            Self::Questions => "no matching questions",
            Self::Palette => "no matching commands",
            Self::Skills => "no matching skills",
            Self::Mcp => "no matching mcp servers",
            Self::Form => "no matching fields",
            Self::Import => "no matching servers",
            Self::Connect => "no matching integrations",
            Self::Settings => "no matching settings",
            Self::Goal => "no matching lines",
            Self::Effort => "no matching effort",
        }
    }
}

/// What activating a row means beyond selecting it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowKind {
    /// The surface's own entity, such as a session, model or command.
    #[default]
    Item,
    /// A section title of the help sheet; accepting it does nothing.
    Header,
    /// A help row for a slash command; accepting it puts it in the draft.
    Command,
}

/// One row of a summoned surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub state: RowState,
    pub cost: Option<f64>,
    pub updated: Option<f64>,
    pub kind: RowKind,
    /// The row's subject is gone; it renders dim.
    pub missing: bool,
    /// Sibling rails from the root to this row; the last is its own branch.
    pub branches: Vec<bool>,
    pub resumed: bool,
    pub subagent: bool,
}

impl Row {
    fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            detail: None,
            state: RowState::Pending,
            cost: None,
            updated: None,
            kind: RowKind::Item,
            missing: false,
            branches: Vec::new(),
            resumed: false,
            subagent: false,
        }
    }

    fn kind(mut self, kind: RowKind) -> Self {
        self.kind = kind;
        self
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    fn state(mut self, state: RowState) -> Self {
        self.state = state;
        self
    }

    fn usage(mut self, cost: f64, updated: f64) -> Self {
        self.cost = Some(cost);
        self.updated = Some(updated);
        self
    }
}

/// The four non-list states plus the list itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Rows {
    Loading,
    Error(String),
    Empty(&'static str),
    NoMatch(&'static str),
    Items(Vec<Row>),
}

impl Rows {
    pub fn len(&self) -> usize {
        match self {
            Self::Items(rows) => rows.len(),
            _ => 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn items(&self) -> &[Row] {
        match self {
            Self::Items(rows) => rows,
            _ => &[],
        }
    }
}

/// One entry on the stack and its transient interaction state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surface {
    kind: Overlay,
    filter: String,
    selected: usize,
    loading: bool,
    error: Option<String>,
}

impl Surface {
    fn new(kind: Overlay) -> Self {
        Self {
            kind,
            filter: String::new(),
            selected: 0,
            loading: false,
            error: None,
        }
    }

    pub fn kind(&self) -> Overlay {
        self.kind
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The selected index, or `usize::MAX` when selection was cleared.
    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn clear_selection(&mut self) {
        self.selected = usize::MAX;
    }

    /// Reset row selection back to the first item, e.g. when a scope toggle
    /// changes the displayed rows without changing the filter text.
    pub fn reset_selection(&mut self) {
        self.selected = 0;
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Mark the surface as waiting for its first read.
    pub fn begin(&mut self) {
        self.loading = true;
        self.error = None;
    }

    /// Record a read failure. The message stays visible until a retry starts.
    pub fn fail(&mut self, error: String) {
        self.loading = false;
        self.error = Some(error);
    }

    /// Clear a completed read.
    pub fn complete(&mut self) {
        self.loading = false;
        self.error = None;
    }

    pub fn set_filter(&mut self, filter: String) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.selected = 0;
    }

    /// Move the selection inside `rows`, wrapping at both ends.
    /// Wrapped text overlays such as [`Overlay::Goal`] treat `selected` as a
    /// vertical scroll offset rather than a row index.
    pub fn move_selection(&mut self, delta: isize, rows: usize) {
        if rows == 0 || !self.kind.selectable() {
            return;
        }
        if self.kind == Overlay::Goal {
            self.selected = self.selected.saturating_add_signed(delta);
            return;
        }
        if self.selected == usize::MAX {
            self.selected = if delta < 0 { rows - 1 } else { 0 };
            return;
        }
        let rows = rows as isize;
        let current = self.selected.min(rows as usize - 1) as isize;
        let next = (current + delta).rem_euclid(rows);
        self.selected = next as usize;
    }

    /// Adjust the scroll offset of a wrapped-text surface without wrapping.
    pub fn scroll_selection(&mut self, delta: isize) {
        if self.selected == usize::MAX {
            self.selected = 0;
        }
        self.selected = self.selected.saturating_add_signed(delta);
    }
}

/// The overlay stack plus per-session display preferences.
#[derive(Debug, Clone, Default)]
pub struct Overlays {
    stack: Vec<Surface>,
    reasoning_hidden: BTreeSet<String>,
}

impl Overlays {
    /// Push an overlay, or move an existing one to the top without losing its
    /// filter or selection.
    pub fn push(&mut self, overlay: Overlay) {
        if self.top() == Some(overlay) {
            return;
        }
        if let Some(index) = self
            .stack
            .iter()
            .position(|surface| surface.kind == overlay)
        {
            let surface = self.stack.remove(index);
            self.stack.push(surface);
            return;
        }
        self.stack.push(Surface::new(overlay));
    }

    /// Pop the top overlay. Escape on an empty stack is a no-op.
    pub fn pop(&mut self) -> Option<Overlay> {
        self.stack.pop().map(|surface| surface.kind)
    }

    /// Close one overlay wherever it sits on the stack.
    pub fn close(&mut self, overlay: Overlay) -> bool {
        let Some(index) = self
            .stack
            .iter()
            .position(|surface| surface.kind == overlay)
        else {
            return false;
        };
        self.stack.remove(index);
        true
    }

    /// The overlay that owns input, if any.
    pub fn top(&self) -> Option<Overlay> {
        self.stack.last().map(Surface::kind)
    }

    pub fn top_surface(&self) -> Option<&Surface> {
        self.stack.last()
    }

    pub fn top_surface_mut(&mut self) -> Option<&mut Surface> {
        self.stack.last_mut()
    }

    /// The top surface of one kind, even when another overlay is above it.
    pub fn surface_mut(&mut self, overlay: Overlay) -> Option<&mut Surface> {
        self.stack
            .iter_mut()
            .find(|surface| surface.kind == overlay)
    }

    pub fn surface(&self, overlay: Overlay) -> Option<&Surface> {
        self.stack.iter().find(|surface| surface.kind == overlay)
    }

    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    pub fn stack(&self) -> &[Surface] {
        &self.stack
    }

    /// Reasoning is visible by default; the toggle is per session.
    pub fn reasoning_visible(&self, session_id: &str) -> bool {
        !self.reasoning_hidden.contains(session_id)
    }

    /// Toggle reasoning for one session and return the new visibility.
    pub fn toggle_reasoning(&mut self, session_id: &str) -> bool {
        if self.reasoning_hidden.remove(session_id) {
            return true;
        }
        self.reasoning_hidden.insert(session_id.to_string());
        false
    }

    pub fn set_reasoning_visible(&mut self, session_id: &str, visible: bool) {
        if visible {
            self.reasoning_hidden.remove(session_id);
            return;
        }
        self.reasoning_hidden.insert(session_id.to_string());
    }
}

/// Derive the rows of one surface. `filter` usually comes from the surface.
pub fn rows(state: &AppState, overlay: Overlay, filter: &str) -> Rows {
    let needle = filter.trim().to_ascii_lowercase();
    let mut items = match overlay {
        Overlay::Sessions => session_tree(state, &needle),
        Overlay::Models => model_rows(state),
        Overlay::Agents => agent_rows(state),
        Overlay::Questions => question_rows(state),
        Overlay::Palette => command_rows(state),
        Overlay::Help => help_rows(state),
        Overlay::Skills => skill_rows(state),
        Overlay::Mcp => mcp_rows(state),
        Overlay::Form => form_rows(state),
        Overlay::Import => import_rows(state),
        Overlay::Connect => integration_rows(state),
        Overlay::Settings => settings_rows(state),
        Overlay::Goal => vec![Row::new(
            "goal",
            crate::goal::summary(
                state
                    .active_session()
                    .and_then(|id| state.sessions.get(id))
                    .and_then(|session| session.metadata.as_ref()),
            ),
        )],
        Overlay::Effort => effort_rows(state),
    };
    if matches!(overlay, Overlay::Palette | Overlay::Help) && !state.scroll.following() {
        items.push(Row::new("latest", "latest").detail("jump to the newest transcript output"));
    }
    // The palette ranks by the fuzzy scorer; lists keep their own order. A
    // filtered help sheet drops its section titles.
    let filtered: Vec<Row> = if overlay == Overlay::Sessions {
        items
    } else if overlay == Overlay::Palette {
        crate::fuzzy::filter(items, &needle, |row| row.title.as_str())
    } else if overlay == Overlay::Help && !needle.is_empty() {
        items
            .into_iter()
            .filter(|row| row.kind != RowKind::Header && matches(row, &needle))
            .collect()
    } else {
        items
            .into_iter()
            .filter(|row| matches(row, &needle))
            .collect()
    };
    if filtered.is_empty() {
        if !needle.is_empty() {
            return Rows::NoMatch(overlay.no_match_message());
        }
        return Rows::Empty(overlay.empty_message());
    }
    Rows::Items(filtered)
}

/// Rows respecting a surface's loading and error states.
pub fn surface_rows(state: &AppState, surface: &Surface) -> Rows {
    if let Some(error) = surface.error() {
        return Rows::Error(error.to_string());
    }
    if surface.loading() {
        return Rows::Loading;
    }
    rows(state, surface.kind(), surface.filter())
}

fn session_tree(state: &AppState, needle: &str) -> Vec<Row> {
    let here = state.location.directory();
    let candidates: Vec<_> = state
        .sessions
        .summaries()
        .into_iter()
        .filter(|s| !state.sessions.here_only || s.directory.as_deref() == here)
        .map(|s| {
            let mut row = Row::new(&s.id, s.title.as_deref().unwrap_or(&s.id))
                .state(if state.sessions.is_running(&s.id) {
                    RowState::Running
                } else {
                    RowState::Idle
                })
                .usage(s.cost, s.updated);
            row.missing = s.missing;
            if let Some(dir) = &s.directory {
                row.detail = Some(if s.missing {
                    format!("{dir} (missing)")
                } else {
                    dir.clone()
                });
            }
            let resumed = state.resumed_parent(&s.id);
            row.resumed = resumed.is_some();
            let parent = resumed.or(s.parent_id.as_deref());
            row.subagent = parent.is_some();
            (row, parent)
        })
        .filter(|(row, _)| matches(row, needle))
        .collect();
    let indices: HashMap<_, _> = candidates
        .iter()
        .enumerate()
        .map(|(i, (row, _))| (row.id.as_str(), i))
        .collect();
    let mut children: HashMap<_, Vec<_>> = HashMap::new();
    let mut roots = Vec::new();
    for (i, (_, parent)) in candidates.iter().enumerate() {
        if let Some(p) = parent.and_then(|id| indices.get(id)) {
            children.entry(*p).or_default().push(i);
        } else {
            roots.push(i);
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    // The fallback keeps every row reachable even if old data has a cycle.
    for root in roots.into_iter().chain(0..candidates.len()) {
        let mut stack = vec![(root, Vec::new())];
        while let Some((i, branches)) = stack.pop() {
            if !seen.insert(i) {
                continue;
            }
            if let Some(kids) = children.get(&i) {
                for (n, &kid) in kids.iter().enumerate().rev() {
                    let mut path = branches.clone();
                    path.push(n + 1 < kids.len());
                    stack.push((kid, path));
                }
            }
            let mut row = candidates[i].0.clone();
            row.branches = branches;
            out.push(row);
        }
    }
    out
}

/// `<provider>/<model>`: the row key, since a model id repeats across providers.
pub(crate) fn model_key(model: &plasma_protocol::ModelInfo) -> String {
    format!("{}/{}", model.provider_id, model.model_id)
}

/// Every enabled model, provider ordered.
pub fn model_rows(state: &AppState) -> Vec<Row> {
    state
        .catalog
        .models
        .items
        .iter()
        .map(|model| {
            Row::new(model_key(model), model_key(model))
                .detail(if model.variants.is_empty() {
                    model.name.clone()
                } else {
                    format!("{} · {} efforts", model.name, model.variants.len())
                })
                .state(if model.enabled {
                    RowState::Ready
                } else {
                    RowState::Blocked
                })
        })
        .collect()
}

/// Every child of the active session: loaded summaries plus parented tasks.
pub fn question_rows(state: &AppState) -> Vec<Row> {
    let mut forms: Vec<&plasma_protocol::FormInfo> = state
        .requests
        .forms()
        .iter()
        .filter(|form| crate::is_question(form))
        .collect();
    let asked = |form: &plasma_protocol::FormInfo| {
        form.metadata
            .as_ref()
            .and_then(|m| m.get("asked"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_default()
    };
    forms.sort_by(|a, b| asked(a).total_cmp(&asked(b)));
    forms
        .into_iter()
        .map(|form| {
            let meta = |key: &str| {
                form.metadata
                    .as_ref()
                    .and_then(|m| m.get(key))
                    .and_then(serde_json::Value::as_str)
            };
            let title = form
                .fields
                .first()
                .map(crate::field_label)
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| form.title.clone());
            let session = meta("sessionTitle")
                .map(str::to_string)
                .or_else(|| {
                    state
                        .sessions
                        .get(&form.session_id)
                        .and_then(|summary| summary.title.clone())
                })
                .unwrap_or_else(|| "session".to_string());
            let who = match meta("agent") {
                Some(agent) => format!("{agent} in {session}"),
                None => session,
            };
            Row::new(form.id.clone(), title)
                .detail(who)
                .state(if crate::is_stale(form) {
                    RowState::Blocked
                } else if crate::is_posted(form) {
                    RowState::Pending
                } else {
                    RowState::Waiting
                })
                .usage(0.0, asked(form))
        })
        .collect()
}

/// Walk from `start` up to the root session of its task/session tree.
pub fn task_tree_root<'a>(state: &'a AppState, start: &'a str) -> &'a str {
    let mut root = start;
    let mut seen = HashSet::new();
    while seen.insert(root) {
        let Some(parent) = state
            .task_parent(root)
            .filter(|parent| !seen.contains(*parent))
        else {
            break;
        };
        root = parent;
    }
    root
}

/// Every session id belonging to the task/session tree rooted at `root`.
fn task_tree_owners(state: &AppState, root: &str) -> HashSet<String> {
    let mut owners: HashSet<String> = HashSet::from([root.to_owned()]);
    let mut queue: Vec<String> = vec![root.to_owned()];
    while let Some(owner) = queue.pop() {
        for summary in state.sessions.summaries() {
            let child_of_owner = summary.parent_id.as_deref() == Some(owner.as_str())
                || state.resumed_parent(&summary.id) == Some(owner.as_str());
            if child_of_owner && owners.insert(summary.id.clone()) {
                queue.push(summary.id.clone());
            }
        }
        for task in state.tasks.tasks() {
            if task.parent_id == owner
                && task.kind.as_deref() != Some("shell")
                && let Some(child_id) = &task.session_id
                && owners.insert(child_id.clone())
            {
                queue.push(child_id.clone());
            }
        }
    }
    owners
}

/// Resolve the underlying `TaskInfo` for one `/tasks` (`Overlay::Agents`) row id,
/// scoped to the active session's task tree.
pub fn agent_row_task<'a>(state: &'a AppState, row_id: &str) -> Option<&'a plasma_protocol::TaskInfo> {
    if let Some(task_id) = row_id.strip_prefix("task:") {
        return state.tasks.task(task_id);
    }
    let owners = state
        .active_session()
        .map(|active| task_tree_owners(state, task_tree_root(state, active)));
    state
        .tasks
        .tasks()
        .filter(|task| {
            task.kind.as_deref() != Some("shell")
                && task.session_id.as_deref() == Some(row_id)
                && owners
                    .as_ref()
                    .is_none_or(|set| set.contains(&task.parent_id))
        })
        .max_by(|a, b| {
            a.time
                .updated
                .total_cmp(&b.time.updated)
                .then_with(|| a.id.cmp(&b.id))
        })
}

fn agent_task_detail(
    task: Option<&plasma_protocol::TaskInfo>,
    summary: Option<&crate::session::SessionSummary>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(slug) = task
        .and_then(|t| t.slug.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("@{slug}"));
    } else if let Some(agent) = task
        .and_then(|t| t.agent.as_deref())
        .or_else(|| summary.and_then(|s| s.agent.as_deref()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(agent.to_owned());
    } else {
        parts.push("agent".to_owned());
    }
    if let Some(model) = task
        .and_then(|t| t.model.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let short = model.rsplit('/').next().unwrap_or(model);
        parts.push(short.to_owned());
    }
    if let Some(err) = task
        .and_then(|t| t.error.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let first = err.lines().next().unwrap_or(err).trim();
        parts.push(first.to_owned());
    }
    parts.join(" · ")
}

pub fn agent_rows(state: &AppState) -> Vec<Row> {
    let Some(active) = state.active_session() else {
        return Vec::new();
    };
    let root = task_tree_root(state, active);
    let owners = task_tree_owners(state, root);

    // Index newest TaskInfo per child session_id so SessionSummary rows preserve
    // Waiting / Pending / Failed / slug / model / error metadata.
    let mut newest_by_session: HashMap<&str, &plasma_protocol::TaskInfo> = HashMap::new();
    let mut shell_tasks: Vec<&plasma_protocol::TaskInfo> = Vec::new();
    for task in state
        .tasks
        .tasks()
        .filter(|task| owners.contains(&task.parent_id))
    {
        if task.kind.as_deref() == Some("shell") {
            shell_tasks.push(task);
            continue;
        }
        let Some(sid) = task.session_id.as_deref() else {
            continue;
        };
        let entry = newest_by_session.entry(sid).or_insert(task);
        if task
            .time
            .updated
            .total_cmp(&entry.time.updated)
            .then_with(|| task.id.cmp(&entry.id))
            .is_gt()
        {
            *entry = task;
        }
    }

    let mut rows: Vec<Row> = Vec::new();
    let mut seen_sessions: HashSet<String> = HashSet::new();

    for summary in state.sessions.summaries() {
        let Some(parent) = summary.parent_id.as_deref() else {
            continue;
        };
        if !owners.contains(parent) {
            continue;
        }
        seen_sessions.insert(summary.id.clone());
        let task = newest_by_session.get(summary.id.as_str()).copied();
        let row_state = match (summary.status, task.map(|t| t.status)) {
            (_, Some(TaskStatus::Waiting)) => RowState::Waiting,
            (_, Some(TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Blocked)) => {
                RowState::Pending
            }
            (crate::session::SessionStatus::Running, _) => RowState::Running,
            (crate::session::SessionStatus::Idle, Some(status)) => task_state(status),
            (crate::session::SessionStatus::Idle, None) => RowState::Idle,
        };
        let title = task
            .map(|t| t.title.as_str())
            .filter(|t| !t.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| summary.title.clone())
            .unwrap_or_else(|| summary.id.clone());
        let updated = task.map_or(summary.updated, |t| summary.updated.max(t.time.updated));
        let mut row = Row::new(summary.id.clone(), title)
            .detail(agent_task_detail(task, Some(summary)))
            .state(row_state)
            .usage(summary.cost, updated);
        row.resumed = task.is_some_and(|t| t.kind.as_deref() == Some("resumed"));
        rows.push(row);
    }

    for (sid, task) in newest_by_session {
        if seen_sessions.contains(sid) {
            continue;
        }
        let usage = state.tasks.usage(sid);
        let mut row = Row::new(sid.to_owned(), task.title.clone())
            .detail(agent_task_detail(Some(task), None))
            .state(task_state(task.status))
            .usage(usage.map_or(0.0, |usage| usage.cost), task.time.updated);
        row.resumed = task.kind.as_deref() == Some("resumed");
        rows.push(row);
    }

    for task in shell_tasks {
        let detail = match (&task.error, &task.log) {
            (Some(err), _) if !err.trim().is_empty() => format!("shell · {}", err.trim()),
            (_, Some(log)) if !log.trim().is_empty() => format!("shell · {}", log.trim()),
            _ => "shell".to_owned(),
        };
        rows.push(
            Row::new(format!("task:{}", task.id), format!("$ {}", task.title))
                .detail(detail)
                .state(task_state(task.status))
                .usage(0.0, task.time.updated),
        );
    }

    rows.sort_by(|left, right| {
        right
            .updated
            .unwrap_or_default()
            .total_cmp(&left.updated.unwrap_or_default())
            .then_with(|| left.id.cmp(&right.id))
    });
    rows
}

/// The server commands the client manifest does not name, then the
/// discoverable built-ins.
pub fn command_rows(state: &AppState) -> Vec<Row> {
    let mut rows: Vec<Row> = state
        .catalog
        .commands
        .items
        .iter()
        .filter(|command| commands::find(&command.name).is_none())
        .map(|command| {
            let mut row = Row::new(command.name.clone(), format!("/{}", command.name));
            if let Some(description) = &command.description {
                row = row.detail(description.clone());
            }
            row
        })
        .collect();
    rows.extend(
        commands::discoverable()
            .map(|spec| Row::new(spec.name, format!("/{}", spec.name)).detail(spec.description)),
    );
    rows
}

/// The chord bound to a keybind id: the runtime's live label, else the
/// manifest default. `None` when the id is unbound.
pub fn chord_label(state: &AppState, keybind: &str, default: &str) -> Option<String> {
    match state.keybinds.get(keybind) {
        Some(label) if label.is_empty() => None,
        Some(label) => Some(label.clone()),
        None => Some(default.to_string()),
    }
}

/// The help sheet: one section per command group, generated from the
/// manifest with each command's live chord, then the server's own commands,
/// then the fixed keys.
pub fn help_rows(state: &AppState) -> Vec<Row> {
    let mut rows = Vec::new();
    for group in Group::ALL {
        rows.push(header(group.label()));
        for spec in commands::discoverable().filter(|spec| spec.group == group) {
            let usage = if spec.args.is_empty() {
                format!("/{}", spec.name)
            } else {
                format!("/{} {}", spec.name, spec.args)
            };
            let mut detail = spec.description.to_string();
            if let (Some(keybind), Some(chord)) = (spec.keybind, spec.chord)
                && let Some(label) = chord_label(state, keybind, chord)
            {
                detail = format!("{label} · {detail}");
            }
            rows.push(
                Row::new(spec.name, usage)
                    .detail(detail)
                    .state(RowState::Ready)
                    .kind(RowKind::Command),
            );
        }
    }
    let server: Vec<Row> = command_rows(state)
        .into_iter()
        .filter(|row| commands::find(&row.id).is_none())
        .map(|row| row.state(RowState::Ready).kind(RowKind::Command))
        .collect();
    if !server.is_empty() {
        rows.push(header("server commands"));
        rows.extend(server);
    }
    rows.push(header("keys"));
    rows.extend(KEYS.iter().filter_map(|(keybind, chord, description)| {
        let label = match keybind {
            Some(keybind) => chord_label(state, keybind, chord)?,
            None => (*chord).to_string(),
        };
        Some(
            Row::new(format!("key:{}", keybind.unwrap_or(chord)), label)
                .detail(*description)
                .state(RowState::Ready),
        )
    }));
    rows
}

fn header(label: &str) -> Row {
    Row::new(format!("group:{label}"), label)
        .state(RowState::Ready)
        .kind(RowKind::Header)
}

/// The fixed keys of the help sheet: the keybind id that rebinds a key, if
/// any, its default chord and what it does.
pub const KEYS: &[(Option<&str>, &str, &str)] = &[
    (None, "enter", "submit prompt or open focused task"),
    (None, "alt+enter · ctrl+j", "insert newline"),
    (None, "!", "toggle shell mode"),
    (None, "f1 · ?", "show help"),
    (Some("command.palette.show"), "ctrl+p", "command palette"),
    (None, "up · down", "move cursor or selection"),
    (None, "alt+up · alt+down", "prompt history"),
    (None, "left · right", "move cursor (shift selects)"),
    (None, "home · end", "line start or end"),
    (None, "ctrl+c", "clear draft"),
    (
        Some("session.interrupt"),
        "esc",
        "interrupt turn or close overlay",
    ),
    (None, "ctrl+l", "redraw transcript"),
    (
        Some("session.toggle.thinking"),
        "ctrl+x t",
        "toggle reasoning",
    ),
    (Some("session.retry"), "ctrl+r", "retry rejected prompt"),
    (None, "ctrl+u", "clear draft"),
    (Some("session.page.up"), "pageup", "scroll up"),
    (Some("session.page.down"), "pagedown", "scroll down"),
    (None, "tab", "next field"),
    (None, "space · left · right", "toggle or step option"),
    (None, "esc", "dismiss popup, dialog or child"),
];

/// Every installed skill with its scope.
pub fn skill_rows(state: &AppState) -> Vec<Row> {
    state
        .catalog
        .skills
        .items
        .iter()
        .filter(|skill| skill.user_invocable)
        .map(|skill| {
            let scope = match (&skill.scope, &skill.plugin) {
                (Some(scope), Some(plugin)) if scope == "plugin" => format!("plugin {plugin}"),
                (Some(scope), _) => scope.clone(),
                (None, _) => "skill".to_string(),
            };
            let detail = match (&skill.args, &skill.description) {
                (Some(args), Some(description)) if !description.is_empty() => {
                    format!("{scope} · {args} · {description}")
                }
                (Some(args), _) => format!("{scope} · {args}"),
                (None, Some(description)) if !description.is_empty() => {
                    format!("{scope} · {description}")
                }
                (None, _) => format!("{scope} · {}", skill.path),
            };
            Row::new(skill.name.clone(), skill.name.clone())
                .detail(detail)
                .state(RowState::Ready)
        })
        .collect()
}

/// Every configured MCP server and its connection state.
pub fn mcp_rows(state: &AppState) -> Vec<Row> {
    if state.catalog.mcp.items.is_empty() {
        return vec![
            Row::new("@add", "add a server").detail("a: a URL or a command"),
            Row::new("@import", "import").detail("i: from Codex or opencode"),
        ];
    }
    state
        .catalog
        .mcp
        .items
        .iter()
        .map(|server| {
            let (row_state, label) = match server.status.status.as_str() {
                "connected" => (RowState::Completed, "connected"),
                "pending" => (RowState::Running, "starting"),
                "failed" => (RowState::Failed, "failed"),
                "needs_auth" => (RowState::Waiting, "needs auth"),
                "disabled" => (RowState::Idle, "disabled"),
                _ => (RowState::Unknown, "unknown"),
            };
            let mut parts = vec![label.to_string()];
            if let Some(transport) = &server.transport {
                parts.push(transport.clone());
            }
            if server.status.status == "connected" {
                let tools = server.tools.unwrap_or(0);
                let mut text = format!("{tools} tool{}", if tools == 1 { "" } else { "s" });
                if !server.tool_names.is_empty() {
                    let shown: Vec<&str> = server
                        .tool_names
                        .iter()
                        .take(3)
                        .map(String::as_str)
                        .collect();
                    let more = usize::try_from(tools)
                        .unwrap_or(0)
                        .saturating_sub(shown.len());
                    text.push_str(&format!(" ({}", shown.join(", ")));
                    if more > 0 {
                        text.push_str(&format!(", +{more}"));
                    }
                    text.push(')');
                }
                parts.push(text);
                if let Some(tokens) = server.tokens {
                    parts.push(format!("~{tokens} tokens"));
                }
            }
            if let Some(error) = &server.status.error {
                parts.push(error.clone());
            }
            Row::new(server.name.clone(), server.name.clone())
                .detail(parts.join(" · "))
                .state(row_state)
        })
        .collect()
}

/// One row per field of the open form, then the confirmation. An empty field
/// shows its hint and is `Pending`; the confirmation is `Failed` with the
/// server's reason after a refusal.
pub fn form_rows(state: &AppState) -> Vec<Row> {
    let Some(form) = &state.manage.form else {
        return Vec::new();
    };
    let mut rows: Vec<Row> = form
        .visible()
        .into_iter()
        .map(|i| {
            let f = &form.fields[i];
            let shown = form.show(f);
            if shown.is_empty() {
                Row::new(f.key.clone(), f.label.clone())
                    .detail(f.hint)
                    .state(RowState::Pending)
            } else if f.choices.is_empty() {
                Row::new(f.key.clone(), f.label.clone())
                    .detail(shown)
                    .state(RowState::Idle)
            } else {
                Row::new(f.key.clone(), f.label.clone())
                    .detail(shown)
                    .state(RowState::Ready)
            }
        })
        .collect();
    let (detail, st) = match (&form.error, form.busy) {
        (Some(e), _) => (e.clone(), RowState::Failed),
        (None, true) => ("saving".to_owned(), RowState::Running),
        (None, false) => ("enter".to_owned(), RowState::Ready),
    };
    rows.push(Row::new("confirm", form.summary()).detail(detail).state(st));
    rows
}

/// One row per server another harness configures; `Completed` when marked.
pub fn import_rows(state: &AppState) -> Vec<Row> {
    state
        .manage
        .cands
        .iter()
        .map(|c| {
            let st = if c.skip {
                RowState::Blocked
            } else if state.manage.picks.contains(&c.id) {
                RowState::Completed
            } else {
                RowState::Idle
            };
            let row = Row::new(c.id.clone(), format!("{} {}", c.source, c.name)).state(st);
            match &c.note {
                Some(n) => row.detail(n.clone()),
                None => row,
            }
        })
        .collect()
}

/// Providers to log in to, with how many connections each has.
pub fn integration_rows(state: &AppState) -> Vec<Row> {
    state
        .catalog
        .integrations
        .items
        .iter()
        .map(|integration| {
            let connections = integration.connections.len();
            let methods: Vec<&str> = integration
                .methods
                .iter()
                .map(|method| match method.kind.as_str() {
                    "oauth" => "oauth",
                    "command" => "login command",
                    "key" => "api key",
                    "custom" => "base url and key",
                    "env" => "environment",
                    other => other,
                })
                .collect();
            let detail = if connections == 0 {
                format!(
                    "{} · {} · not connected",
                    integration.name,
                    methods.join(", ")
                )
            } else {
                format!(
                    "{} · {} · {connections} connected",
                    integration.name,
                    methods.join(", ")
                )
            };
            Row::new(integration.id.clone(), integration.id.clone())
                .detail(detail)
                .state(if connections == 0 {
                    RowState::Ready
                } else {
                    RowState::Completed
                })
        })
        .collect()
}

pub fn effort_rows(state: &AppState) -> Vec<Row> {
    let Some(model) = crate::slash::current_model(state) else {
        return Vec::new();
    };
    crate::slash::efforts(state, &model)
        .into_iter()
        .map(|level| {
            let selected = model.variant.as_deref() == Some(level.as_str());
            Row::new(level.clone(), level).state(if selected {
                RowState::Running
            } else {
                RowState::Ready
            })
        })
        .collect()
}

/// Every client setting with its value, then what this session and the
/// server run with and the command keys, read-only.
pub fn settings_rows(state: &AppState) -> Vec<Row> {
    let mut rows: Vec<Row> = Setting::ALL
        .into_iter()
        .map(|setting| {
            let value = match setting {
                Setting::Screen => screen_label(state.screen),
                Setting::Thinking if state.settings.thinking.unwrap_or(true) => "shown",
                Setting::Thinking => "hidden",
                Setting::Theme => state.settings.theme_name(),
                Setting::Tools if state.settings.compact_tools() => "compact",
                Setting::Tools => "full",
            };
            Row::new(setting.id(), setting.label())
                .detail(value)
                .state(RowState::Ready)
        })
        .collect();
    rows.extend(skill_rows_for_settings(state));
    rows.push(header("compaction"));
    let at = state.location.config.compaction.and_then(|c| c.at);
    rows.push(
        Row::new("compact:at", "compact at")
            .detail(at.map_or_else(|| "default".to_string(), |p| format!("{p}%")))
            .state(RowState::Ready),
    );
    let modes = state.modes();
    let mut session: Vec<(&str, String)> = [
        ("model", "models"),
        ("effort", "effort"),
        ("goal", "goal"),
        ("agent", "agents"),
    ]
    .into_iter()
    .filter_map(|(label, name)| {
        let (_, mode) = modes.iter().find(|(command, _)| *command == name)?;
        Some((label, mode.text.clone()))
    })
    .collect();
    session.push((
        "reasoning here",
        if state.reasoning_shown() {
            "shown"
        } else {
            "hidden"
        }
        .to_string(),
    ));
    let footer = state.footer();
    session.extend(footer.directory.map(|directory| ("directory", directory)));
    session.extend(footer.branch.map(|branch| ("branch", branch)));
    let config = [(
        "configured model",
        state
            .location
            .config
            .model
            .clone()
            .unwrap_or_else(|| "none".to_string()),
    )];
    for (title, items) in [("session", session), ("config", config.into())] {
        rows.push(header(title));
        rows.extend(items.into_iter().map(|(label, value)| {
            Row::new(format!("info:{label}"), label)
                .detail(value)
                .state(RowState::Idle)
        }));
    }
    rows.push(header("keybinds"));
    rows.extend(commands::COMMANDS.iter().filter_map(|spec| {
        let (keybind, chord) = (spec.keybind?, spec.chord?);
        let label = chord_label(state, keybind, chord).unwrap_or_else(|| "unbound".to_string());
        Some(
            Row::new(format!("key:{keybind}"), label)
                .detail(format!("/{}", spec.name))
                .state(RowState::Idle),
        )
    }));
    rows
}

/// The `[skills]` toggles; enter or `←` `→` turns one on or off.
fn skill_rows_for_settings(state: &AppState) -> Vec<Row> {
    let Some(s) = state.skill_settings else {
        return Vec::new();
    };
    let onoff = |on: bool| if on { "on" } else { "off" };
    vec![
        header("skills"),
        Row::new("skill:enabled", "skills")
            .detail(onoff(s.enabled))
            .state(RowState::Ready),
        Row::new("skill:model", "model loads skills")
            .detail(onoff(s.model))
            .state(RowState::Ready),
    ]
}

/// A short, human activity age. `0` means unknown and renders as empty.
pub fn format_age(now: f64, updated: f64) -> String {
    let seconds = ((now - updated) / 1000.0).max(0.0);
    if updated <= 0.0 || !seconds.is_finite() {
        return String::new();
    }
    if seconds < 45.0 {
        return "now".to_string();
    }
    let minutes = (seconds / 60.0).round();
    if minutes < 60.0 {
        return format!("{}m ago", minutes as u64);
    }
    let hours = minutes / 60.0;
    if hours < 24.0 {
        return format!("{}h ago", hours as u64);
    }
    format!("{}d ago", (hours / 24.0) as u64)
}

fn matches(row: &Row, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    row.title.to_ascii_lowercase().contains(needle)
        || row
            .detail
            .as_ref()
            .is_some_and(|detail| detail.to_ascii_lowercase().contains(needle))
        || row.id.to_ascii_lowercase().contains(needle)
}

fn task_state(status: TaskStatus) -> RowState {
    match status {
        TaskStatus::Pending => RowState::Pending,
        TaskStatus::Blocked => RowState::Blocked,
        TaskStatus::Ready => RowState::Ready,
        TaskStatus::Running => RowState::Running,
        TaskStatus::Waiting => RowState::Waiting,
        TaskStatus::Completed => RowState::Completed,
        TaskStatus::Failed => RowState::Failed,
        TaskStatus::Cancelled => RowState::Cancelled,
        TaskStatus::TimedOut => RowState::TimedOut,
    }
}
