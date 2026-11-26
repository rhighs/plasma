//! The transcript renderer and the commit policy.
//!
//! Only finished blocks with no pending interactive affordance are committed to
//! native scrollback. The open turn, the newest tool run and every pending
//! request stay in the viewport. Committed rows are never repainted.
//!
//! Assistant prose and reasoning keep a one-column left margin; user prompts,
//! tool rows and subagent headers start at column zero. A subagent is one
//! compact block: its header, and once it finishes, a bounded preview of the
//! result it returned. The child's narration stays in the child session.
//!
//! Each tool call, the `+N more` row of a long run and each finished subagent
//! is a [`Fold`]: a click on its rows in the fullscreen view expands it in
//! place, and a second click collapses it. Other items keep their state.

use crate::diff;
use crate::internals::scrub;
use crate::layout::{blank, clip_line, duration, wrap_spans, wrap_text};
use crate::markdown::{Markdown, PROSE_WIDTH, UNWRAPPED};
use crate::sanitise::one_line;
use crate::sanitise::sanitise;
use crate::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_protocol::{TaskInfo, TaskStatus};
use plasma_tui_core::{
    AppState, Block, BlockId, BlockKind, HookEffect, HookNote, TaskState, ToolCall, ToolRunBlock,
    ToolStatus,
};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// One rendered block.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub id: BlockId,
    pub lines: Vec<Line<'static>>,
}

/// The split between scrollback and the live viewport after one pass.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// Blocks eligible to be written to scrollback, in order.
    pub commit: Vec<Rendered>,
    /// Blocks that stay live in the viewport, in order.
    pub tail: Vec<Rendered>,
}

impl Plan {
    /// The IDs of the blocks that were written.
    pub fn commit_ids(&self) -> Vec<BlockId> {
        self.commit
            .iter()
            .map(|rendered| rendered.id.clone())
            .collect()
    }
}

/// The rendered tail joined by one blank line between blocks.
pub fn tail_lines(plan: &Plan) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for rendered in &plan.tail {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.extend(rendered.lines.clone());
    }
    lines
}

/// The rendered commit rows, each followed by one blank line.
pub fn commit_lines(plan: &Plan) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for rendered in &plan.commit {
        lines.extend(rendered.lines.clone());
        lines.push(Line::default());
    }
    lines
}

/// One inline subagent block, borrowed from the task it projects.
#[derive(Debug, Clone)]
pub struct SubagentBlock<'a> {
    pub id: BlockId,
    pub task: &'a TaskInfo,
    pub name: String,
}

impl SubagentBlock<'_> {
    /// When the task was created: the spawning tool call started before it.
    pub fn spawned(&self) -> f64 {
        self.task.time.created
    }

    pub fn complete(&self) -> bool {
        finished(self.task.status)
    }

    fn postdates(&self, call: &ToolCall) -> bool {
        call.started
            .is_some_and(|started| started <= self.spawned())
    }
}

pub fn finished(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::TimedOut
    )
}

/// One child session row for the agents overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct ChildRow {
    pub session_id: String,
    pub title: String,
    pub agent: Option<String>,
    pub running: bool,
    pub cost: f64,
    pub updated: f64,
}

/// Every child of the active session, newest first.
///
/// A child is known either from a loaded session summary or from its parented
/// task. The task keeps a child visible in the agents overlay before its first
/// session read completes.
pub fn children(state: &AppState) -> Vec<ChildRow> {
    let Some(active) = state.active_session() else {
        return Vec::new();
    };
    let mut rows: std::collections::BTreeMap<String, ChildRow> = state
        .sessions
        .summaries()
        .into_iter()
        .filter(|summary| summary.parent_id.as_deref() == Some(active))
        .map(|summary| {
            (
                summary.id.clone(),
                ChildRow {
                    session_id: summary.id.clone(),
                    title: summary.title.clone().unwrap_or_else(|| summary.id.clone()),
                    agent: summary.agent.clone(),
                    running: summary.status == plasma_tui_core::SessionStatus::Running,
                    cost: summary.cost,
                    updated: summary.updated,
                },
            )
        })
        .collect();
    for task in state.tasks.tasks().filter(|task| task.parent_id == active) {
        let Some(session_id) = &task.session_id else {
            continue;
        };
        let usage = state.tasks.usage(session_id);
        let running = matches!(task.status, TaskStatus::Running | TaskStatus::Waiting);
        // The task settles with the child, while a summary only refreshes on
        // the next session read, so the task decides whether it still runs.
        rows.entry(session_id.clone())
            .and_modify(|row| row.running = running)
            .or_insert_with(|| ChildRow {
                session_id: session_id.clone(),
                title: task.title.clone(),
                agent: task.agent.clone(),
                running,
                cost: usage.map_or(0.0, |usage| usage.cost),
                updated: task.time.updated,
            });
    }
    let mut rows: Vec<ChildRow> = rows.into_values().collect();
    rows.sort_by(|left, right| {
        right
            .updated
            .total_cmp(&left.updated)
            .then_with(|| left.session_id.cmp(&right.session_id))
    });
    rows
}

/// The child session enter should open: a subagent waiting on a permission
/// or question, then the newest subagent block, then the newest child session.
pub fn newest_child(state: &AppState) -> Option<String> {
    let blocks = subagents(&state.tasks, state.active_session());
    blocks
        .iter()
        .rev()
        .find(|block| block.task.status == TaskStatus::Waiting)
        .or_else(|| {
            blocks
                .iter()
                .rev()
                .find(|block| block.task.session_id.is_some())
        })
        .and_then(|block| block.task.session_id.clone())
        .or_else(|| {
            children(state)
                .first()
                .map(|child| child.session_id.clone())
        })
}

/// Project the active session's tasks into inline subagent blocks. It takes
/// the task state rather than the whole `AppState`, so the blocks can stay
/// borrowed while the caller moves the scroll position.
pub fn subagents<'a>(tasks: &'a TaskState, active: Option<&str>) -> Vec<SubagentBlock<'a>> {
    let Some(active) = active else {
        return Vec::new();
    };
    let mut tasks: Vec<&TaskInfo> = tasks
        .tasks()
        .filter(|task| task.parent_id == active && task.kind.as_deref() != Some("shell"))
        .collect();
    tasks.sort_by(|left, right| {
        left.time
            .created
            .total_cmp(&right.time.created)
            .then_with(|| left.id.cmp(&right.id))
    });
    let names: Vec<_> = tasks
        .iter()
        .map(|task| crate::agents::task_name(task))
        .collect();
    let mut counts = std::collections::HashMap::new();
    for name in &names {
        *counts.entry(name.as_str()).or_insert(0) += 1;
    }
    tasks
        .into_iter()
        .zip(&names)
        .map(|(task, name)| SubagentBlock {
            id: BlockId::new(format!("subagent:{}", task.id), 0),
            task,
            name: if counts[name.as_str()] > 1 {
                crate::agents::with_short_id(name, task.session_id.as_deref().unwrap_or(&task.id))
            } else {
                name.clone()
            },
        })
        .collect()
}

/// Every complete reasoning block of the active session. After the toggle
/// shows reasoning, these are marked committed so they never land out of order
/// below newer output.
pub fn revealed_reasoning(state: &AppState) -> Vec<BlockId> {
    state
        .blocks()
        .into_iter()
        .filter(|block| block.complete && matches!(block.kind, BlockKind::Reasoning { .. }))
        .map(|block| block.id.clone())
        .collect()
}

/// The tools that start or continue a subagent.
pub const SPAWNING_TOOLS: &[&str] = &["agent", "subagent", "session_resume"];

/// One unit of the transcript in reading order.
#[derive(Debug, Clone)]
pub enum Item<'a> {
    Block(&'a Block),
    /// A tool run whose subagent calls are drawn by the subagent blocks that
    /// follow it; only its other calls render.
    Spawner(&'a Block, Vec<&'a str>),
    Subagent(&'a SubagentBlock<'a>),
}

impl Item<'_> {
    pub fn id(&self) -> &BlockId {
        match self {
            Item::Block(block) | Item::Spawner(block, _) => &block.id,
            Item::Subagent(block) => &block.id,
        }
    }

    pub fn complete(&self) -> bool {
        match self {
            Item::Block(block) | Item::Spawner(block, _) => block.complete,
            Item::Subagent(block) => block.complete(),
        }
    }
}

/// The session's blocks with each subagent placed right after the tool run
/// that spawned it, so a re-emit keeps the original order. The spawning run is
/// the newest spawning-tool run that started before the task. A subagent
/// without one, such as one spawned before the retained
/// window, stays in agent details rather than under an unrelated run or below
/// newer conversation.
///
/// Each subagent is one block: the spawning calls of a run that anchors a
/// subagent are left out, and a run of nothing else is left out whole.
pub fn sequence<'a>(blocks: &'a [Arc<Block>], subagents: &'a [SubagentBlock<'a>]) -> Vec<Item<'a>> {
    let mut anchored: Vec<Vec<&SubagentBlock>> = vec![Vec::new(); blocks.len()];
    for subagent in subagents {
        if let Some(index) = anchor(blocks, subagent) {
            anchored[index].push(subagent);
        }
    }
    let mut items = Vec::with_capacity(blocks.len() + subagents.len());
    for (block, children) in blocks.iter().zip(anchored) {
        match &block.kind {
            BlockKind::ToolRun(run) if !children.is_empty() => {
                let replaced: Vec<_> = run
                    .calls
                    .iter()
                    .filter(|call| {
                        spawning(call)
                            && blocked_resumes(call).is_empty()
                            && children.iter().any(|child| match &child.task.call_id {
                                Some(id) => id == &call.id && child.postdates(call),
                                None => call.name != "session_resume",
                            })
                    })
                    .map(|call| call.id.as_str())
                    .collect();
                if replaced.is_empty() {
                    items.push(Item::Block(block));
                } else if replaced.len() < run.calls.len() {
                    items.push(Item::Spawner(block, replaced));
                }
            }
            _ => items.push(Item::Block(block)),
        }
        items.extend(children.into_iter().map(Item::Subagent));
    }
    items
}

fn spawning(call: &ToolCall) -> bool {
    SPAWNING_TOOLS.contains(&call.name.as_str())
}

fn blocked_resumes(call: &ToolCall) -> Vec<(String, String)> {
    if call.name != "session_resume" || call.status != ToolStatus::Completed {
        return Vec::new();
    }
    let Some(entries) = call
        .output
        .as_deref()
        .and_then(|output| serde_json::from_str::<Vec<serde_json::Value>>(output).ok())
    else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter(|entry| entry["status"] == "blocked")
        .filter_map(|entry| {
            Some((
                entry["id"].as_str()?.into(),
                entry["reason"].as_str()?.into(),
            ))
        })
        .collect()
}

pub(crate) fn anchor(blocks: &[Arc<Block>], subagent: &SubagentBlock<'_>) -> Option<usize> {
    blocks.iter().rposition(|block| {
        let BlockKind::ToolRun(run) = &block.kind else {
            return false;
        };
        run.calls.iter().any(|call| {
            if let Some(id) = &subagent.task.call_id {
                return call.id == *id && spawning(call) && subagent.postdates(call);
            }
            call.name != "session_resume" && spawning(call) && subagent.postdates(call)
        })
    })
}

/// What a cached rendering was made from. A rendering is reused only for the
/// same width and the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheKey {
    /// A block at one message revision, held or complete.
    Block(u64, bool),
    /// A tool run at one revision drawn without its subagent calls.
    Spawner(u64, bool, u64),
    /// A finished subagent, by a fingerprint of what its rows show: it is
    /// projected from tasks and carries no revision of its own, and a
    /// finished task's text does not change.
    Subagent {
        status: TaskStatus,
        started: Option<u64>,
        completed: Option<u64>,
        title: u64,
        name: u64,
        result: u64,
        error: u64,
    },
    /// Output that moves with the clock, such as a live tool run.
    Live,
}

/// What a click on a transcript row expands or collapses.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fold {
    /// A tool run's hidden calls, or a subagent's whole result.
    Item(BlockId),
    /// One tool call's full command, output or diff, by call id.
    Call(String),
}

#[derive(Debug)]
struct Cached {
    width: u16,
    key: CacheKey,
    /// The fold generation a tool run or subagent was drawn at; zero for
    /// items no click changes.
    folds: u64,
    lines: Vec<Line<'static>>,
    /// The rows of `lines` each fold covers.
    targets: Vec<(Range<usize>, Fold)>,
}

/// The transcript renderer, its committed set and the wrapped rows of every
/// item it rendered.
pub struct Renderer {
    theme: Theme,
    markdown: Markdown,
    committed: BTreeSet<BlockId>,
    cache: HashMap<BlockId, Cached>,
    /// Starting row of each item from the last [`Self::measure`], for O(log N) lookup.
    offsets: Vec<usize>,
    wraps: u64,
    open_items: BTreeSet<BlockId>,
    open_calls: BTreeSet<String>,
    expand_all: bool,
    /// Bumped on every toggle, so only foldable items are drawn again.
    folds: u64,
    /// Whether a click reaches the transcript, so hints may offer one.
    clickable: bool,
    /// Clip MCP and shell headers; in fullscreen also summarize runs.
    compact: bool,
}

impl Renderer {
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            markdown: Markdown::new(),
            committed: BTreeSet::new(),
            cache: HashMap::new(),
            offsets: Vec::new(),
            wraps: 0,
            open_items: BTreeSet::new(),
            open_calls: BTreeSet::new(),
            expand_all: false,
            folds: 0,
            clickable: false,
            compact: false,
        }
    }

    /// Apply the `tool calls` display setting.
    pub fn set_compact(&mut self, compact: bool) {
        if self.compact != compact {
            self.compact = compact;
            self.folds = self.folds.wrapping_add(1);
            self.offsets.clear();
        }
    }

    /// Whether clicks reach the transcript (fullscreen captures the mouse,
    /// inline does not). Omission hints offer a click only when they do.
    pub fn set_clickable(&mut self, clickable: bool) {
        if self.clickable != clickable {
            self.clickable = clickable;
            self.cache.clear();
            self.offsets.clear();
        }
    }

    /// Expand a collapsed tool call, run or subagent, or collapse it again.
    /// Every other item keeps its state.
    pub fn toggle(&mut self, fold: Fold) {
        match fold {
            Fold::Item(id) => {
                if !self.open_items.remove(&id) {
                    self.open_items.insert(id);
                }
            }
            Fold::Call(id) => {
                if !self.open_calls.remove(&id) {
                    self.open_calls.insert(id);
                }
            }
        }
        self.folds = self.folds.wrapping_add(1);
        self.offsets.clear();
    }

    /// Show every tool call expanded, or fold them back to what each click
    /// chose.
    pub fn set_expand_all(&mut self, on: bool) {
        if self.expand_all != on {
            self.expand_all = on;
            self.folds = self.folds.wrapping_add(1);
            self.offsets.clear();
        }
    }

    pub fn expand_all(&self) -> bool {
        self.expand_all
    }

    /// How many items were rendered from source rather than reused. Tests use
    /// this to prove an unchanged item is not wrapped again.
    pub fn wraps(&self) -> u64 {
        self.wraps
    }

    pub fn theme(&self) -> Theme {
        self.theme
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.markdown.clear();
        self.cache.clear();
        self.offsets.clear();
    }

    /// Forget what was committed so history can be re-emitted at a new width.
    pub fn reset(&mut self) {
        self.committed.clear();
        self.markdown.clear();
        self.cache.clear();
        self.offsets.clear();
    }

    pub fn committed(&self) -> usize {
        self.committed.len()
    }

    /// The streaming markdown renderer, for markdown-specific tests.
    pub fn markdown_mut(&mut self) -> &mut Markdown {
        &mut self.markdown
    }

    /// Mark blocks as written. A committed block is never rendered again.
    pub fn mark_committed(&mut self, ids: &[BlockId]) {
        for id in ids {
            self.cache.remove(id);
        }
        self.offsets.clear();
        self.committed.extend(ids.iter().cloned());
    }

    /// Render every item for the fullscreen view and return the row count of
    /// the joined transcript, one blank row between items. Unchanged items
    /// reuse their wrapped rows; items no longer in the sequence are dropped.
    pub fn measure(&mut self, items: &[Item<'_>], now: f64, width: u16) -> usize {
        self.offsets.clear();
        self.offsets.reserve(items.len());
        let mut rows = 0usize;
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                rows = rows.saturating_add(1);
            }
            self.offsets.push(rows);
            rows = rows.saturating_add(self.lines(item, now, width).len());
        }
        if self.cache.len() > items.len() {
            let live: BTreeSet<&BlockId> = items.iter().map(Item::id).collect();
            self.cache.retain(|id, _| live.contains(id));
        }
        rows
    }

    /// The joined rows one item covers, from renderings [`Self::measure`] made.
    pub fn span(&self, items: &[Item<'_>], id: &BlockId) -> Option<Range<usize>> {
        if self.offsets.len() == items.len() {
            let index = items.iter().position(|item| item.id() == id)?;
            let row = self.offsets[index];
            let len = self.cache.get(id)?.lines.len();
            return Some(row..row + len);
        }
        let mut row = 0usize;
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                row += 1;
            }
            let len = self.cache.get(item.id())?.lines.len();
            if item.id() == id {
                return Some(row..row + len);
            }
            row += len;
        }
        None
    }

    /// The item showing joined `row` and the row inside it. The blank row
    /// after an item is row `len` of that item.
    pub fn locate(&self, items: &[Item<'_>], row: usize) -> Option<(BlockId, usize)> {
        if self.offsets.len() == items.len() && !items.is_empty() {
            let index = self
                .offsets
                .partition_point(|&start| start <= row)
                .saturating_sub(1);
            let item = &items[index];
            let start = self.offsets[index];
            let len = self.cache.get(item.id())?.lines.len();
            return (row <= start + len).then(|| (item.id().clone(), row.saturating_sub(start)));
        }
        let mut start = 0usize;
        for item in items {
            let len = self.cache.get(item.id())?.lines.len();
            if row <= start + len {
                return Some((item.id().clone(), row.saturating_sub(start)));
            }
            start += len + 1;
        }
        None
    }

    /// Open a tool run and its calls, so a search hit inside them is on screen.
    /// Every other item keeps its fold.
    pub fn reveal(&mut self, items: &[Item<'_>], id: &BlockId) {
        let Some(Item::Block(block) | Item::Spawner(block, _)) =
            items.iter().find(|item| item.id() == id)
        else {
            return;
        };
        let BlockKind::ToolRun(run) = &block.kind else {
            return;
        };
        self.open_items.insert(id.clone());
        self.open_calls
            .extend(run.calls.iter().map(|call| call.id.clone()));
        self.folds = self.folds.wrapping_add(1);
        self.offsets.clear();
    }

    /// The joined rows in `range`, from renderings [`Self::measure`] made.
    pub fn rows(&self, items: &[Item<'_>], range: Range<usize>) -> Vec<Line<'static>> {
        let mut out = Vec::with_capacity(range.len());
        self.visit(items, range, |row| {
            out.push(row.map_or_else(Line::default, |(cached, index)| cached.lines[index].clone()));
        });
        out
    }

    /// What a click on each row in `range` toggles, parallel to
    /// [`Self::rows`]: `None` for rows no click changes.
    pub fn targets(&self, items: &[Item<'_>], range: Range<usize>) -> Vec<Option<Fold>> {
        let mut out = Vec::with_capacity(range.len());
        self.visit(items, range, |row| {
            out.push(row.and_then(|(cached, index)| {
                cached
                    .targets
                    .iter()
                    .find(|(rows, _)| rows.contains(&index))
                    .map(|(_, fold)| fold.clone())
            }));
        });
        out
    }

    pub fn append_view(
        &self,
        items: &[Item<'_>],
        range: Range<usize>,
        lines: &mut Vec<Line<'static>>,
        targets: &mut Vec<Option<Fold>>,
    ) {
        self.visit(items, range, |row| {
            lines.push(
                row.map_or_else(Line::default, |(cached, index)| cached.lines[index].clone()),
            );
            targets.push(row.and_then(|(cached, index)| {
                cached
                    .targets
                    .iter()
                    .find(|(rows, _)| rows.contains(&index))
                    .map(|(_, fold)| fold.clone())
            }));
        });
    }

    /// Walk the joined rows in `range`: an item's row as its rendering and
    /// the row's index in it, or `None` for the blank row between items.
    fn visit(
        &self,
        items: &[Item<'_>],
        range: Range<usize>,
        mut row_at: impl FnMut(Option<(&Cached, usize)>),
    ) {
        if range.is_empty() || items.is_empty() {
            return;
        }
        let (start_idx, mut row) = if self.offsets.len() == items.len() {
            let idx = self
                .offsets
                .partition_point(|&start| start <= range.start)
                .saturating_sub(1);
            (idx, self.offsets[idx])
        } else {
            (0, 0)
        };
        for (offset, item) in items[start_idx..].iter().enumerate() {
            if row >= range.end {
                break;
            }
            if offset > 0 {
                if range.contains(&row) {
                    row_at(None);
                }
                row += 1;
            }
            let Some(cached) = self.cache.get(item.id()) else {
                continue;
            };
            let end = row + cached.lines.len();
            if end > range.start && row < range.end {
                let from = range.start.saturating_sub(row);
                let to = cached.lines.len().min(range.end - row);
                for line in from..to {
                    row_at(Some((cached, line)));
                }
            }
            row = end;
        }
    }

    /// The wrapped rows of one item, rendered from source only when the
    /// width, the item's version or the clock it shows changed.
    fn lines(&mut self, item: &Item<'_>, now: f64, width: u16) -> &[Line<'static>] {
        let key = match item {
            Item::Block(block) | Item::Spawner(block, _) => match &block.kind {
                BlockKind::ToolRun(run) if run.live => CacheKey::Live,
                _ => match item {
                    Item::Spawner(_, ids) => {
                        let mut hasher = DefaultHasher::new();
                        ids.hash(&mut hasher);
                        CacheKey::Spawner(block.version, block.complete, hasher.finish())
                    }
                    _ => CacheKey::Block(block.version, block.complete),
                },
            },
            Item::Subagent(block) if block.complete() => CacheKey::Subagent {
                status: block.task.status,
                started: block.task.time.started.map(f64::to_bits),
                completed: block.task.time.completed.map(f64::to_bits),
                title: text_hash(&block.task.title),
                name: text_hash(&block.name),
                result: block.task.result.as_deref().map_or(0, text_hash),
                error: block.task.error.as_deref().map_or(0, text_hash),
            },
            Item::Subagent(_) => CacheKey::Live,
        };
        let foldable = match item {
            Item::Block(block) => {
                matches!(
                    block.kind,
                    BlockKind::ToolRun(_)
                        | BlockKind::TaskNote { .. }
                        | BlockKind::Hook(_)
                        | BlockKind::Injection { .. }
                        | BlockKind::Skill { .. }
                )
            }
            Item::Spawner(..) | Item::Subagent(_) => true,
        };
        let folds = if foldable { self.folds } else { 0 };
        let hit = key != CacheKey::Live
            && self.cache.get(item.id()).is_some_and(|cached| {
                cached.width == width && cached.key == key && cached.folds == folds
            });
        if !hit {
            self.wraps = self.wraps.saturating_add(1);
            let inner = width.saturating_sub(GUTTER);
            let (lines, targets) = match item {
                Item::Block(block) | Item::Spawner(block, _) => match &block.kind {
                    BlockKind::ToolRun(run) => {
                        if let Item::Spawner(_, ids) = item {
                            let rest = ToolRunBlock {
                                calls: run
                                    .calls
                                    .iter()
                                    .filter(|call| !ids.contains(&call.id.as_str()))
                                    .cloned()
                                    .collect(),
                                ..run.clone()
                            };
                            self.render_tool_run(&block.id, &rest, now, inner)
                        } else {
                            self.render_tool_run(&block.id, run, now, inner)
                        }
                    }
                    BlockKind::TaskNote { .. } => self.render_task_note(block, inner),
                    BlockKind::Hook(note) => self.render_hook(&block.id, note, inner),
                    BlockKind::Injection { .. } => self.render_injection(block, inner),
                    BlockKind::Skill { .. } => self.render_skill(block, inner),
                    _ => (self.render_block(block, now, inner), Vec::new()),
                },
                Item::Subagent(block) => self.render_subagent(block, now, inner),
            };
            let lines = indent(lines, GUTTER);
            self.cache.insert(
                item.id().clone(),
                Cached {
                    width,
                    key,
                    folds,
                    lines,
                    targets,
                },
            );
        }
        self.cache
            .get(item.id())
            .map_or(&[], |cached| cached.lines.as_slice())
    }

    /// Render one pass and split it into scrollback rows and viewport rows.
    ///
    /// `requests_pending` blocks every commit: a pending permission or form must
    /// stay beside the conversation it interrupts.
    pub fn plan(
        &mut self,
        blocks: &[Arc<Block>],
        subagents: &[SubagentBlock],
        requests_pending: bool,
        now: f64,
        width: u16,
    ) -> Plan {
        let items = sequence(blocks, subagents);
        let newest_run = items.iter().rposition(|item| {
            matches!(item, Item::Block(block) | Item::Spawner(block, _) if matches!(block.kind, BlockKind::ToolRun(_)))
        }).filter(|index| {
            !items[index + 1..].iter().any(|item| {
                matches!(item, Item::Subagent(_))
                    || matches!(item, Item::Block(block) if block.complete && matches!(block.kind, BlockKind::Text { .. } | BlockKind::User { .. }))
            })
        });
        let newest_text = blocks
            .iter()
            .rev()
            .find(|block| !matches!(block.kind, BlockKind::TaskNote { .. }))
            .filter(|block| matches!(block.kind, BlockKind::Text { .. }))
            .map(|block| &block.id);
        let mut plan = Plan::default();
        let mut blocked = requests_pending;

        for (index, item) in items.iter().enumerate() {
            if self.committed.contains(item.id()) {
                continue;
            }
            if let Item::Subagent(child) = item {
                let after_spawn = anchor(blocks, child).unwrap_or(0);
                let later_blocks = &blocks[after_spawn.saturating_add(1)..];
                if !child.complete()
                    && later_blocks.iter().any(|block| {
                        block.complete
                            && matches!(block.kind, BlockKind::Text { .. } | BlockKind::User { .. })
                    })
                {
                    plan.tail.push(Rendered {
                        id: item.id().clone(),
                        lines: self.lines(item, now, width).to_vec(),
                    });
                    continue;
                }
                if later_blocks
                    .iter()
                    .any(|block| self.committed.contains(&block.id))
                {
                    if child.task.kind.as_deref() == Some("resumed") {
                        let row = Rendered {
                            id: item.id().clone(),
                            lines: self
                                .lines(item, now, width)
                                .iter()
                                .take(1)
                                .cloned()
                                .collect(),
                        };
                        if blocked || !child.complete() {
                            plan.tail.push(row);
                        } else {
                            plan.commit.push(row);
                        }
                    } else {
                        self.committed.insert(item.id().clone());
                    }
                    continue;
                }
            }
            let rendered = Rendered {
                id: item.id().clone(),
                lines: self.lines(item, now, width).to_vec(),
            };
            let eligible = !blocked
                && item.complete()
                && newest_run != Some(index)
                && newest_text != Some(item.id());
            if eligible {
                plan.commit.push(rendered);
            } else {
                blocked = true;
                plan.tail.push(rendered);
            }
        }
        plan
    }

    /// Render one block or subagent from its source.
    pub fn render_item(&mut self, item: Item<'_>, now: f64, width: u16) -> Vec<Line<'static>> {
        self.lines(&item, now, width).to_vec()
    }

    /// Render reasoning with the same streaming markdown layout as prose.
    pub fn reasoning_lines(
        &mut self,
        id: &BlockId,
        text: &str,
        complete: bool,
        width: u16,
    ) -> Vec<Line<'static>> {
        tinted(
            self.markdown
                .render(id, text, complete, width, self.theme, true),
            self.theme.reasoning_style(),
        )
    }

    fn render_block(&mut self, block: &Block, now: f64, width: u16) -> Vec<Line<'static>> {
        match &block.kind {
            BlockKind::User { text } => self.render_user(text, width),
            BlockKind::Text { text, .. } => indent(
                self.markdown.render(
                    &block.id,
                    text,
                    block.complete,
                    width.saturating_sub(INDENT),
                    self.theme,
                    true,
                ),
                INDENT,
            ),
            BlockKind::Reasoning { text, .. } => indent(
                self.reasoning_lines(
                    &block.id,
                    text,
                    block.complete,
                    width.saturating_sub(INDENT).min(PROSE_WIDTH),
                ),
                INDENT,
            ),
            BlockKind::System { text } => indent(
                tinted(
                    self.markdown.render(
                        &block.id,
                        text,
                        block.complete,
                        width.saturating_sub(INDENT),
                        self.theme,
                        true,
                    ),
                    self.theme.style(TextRole::Faint),
                ),
                INDENT,
            ),
            BlockKind::ToolRun(run) => self.render_tool_run(&block.id, run, now, width).0,
            BlockKind::Notice { text } => indent(
                wrap_text(
                    text,
                    width.saturating_sub(INDENT),
                    self.theme.style(TextRole::Faint),
                ),
                INDENT,
            ),
            BlockKind::Failed { text } => {
                let style = self.theme.style(TextRole::FeedbackError);
                wrap_text(
                    &format!("{} {}", self.theme.cross(), sanitise(text)),
                    width.saturating_sub(INDENT).min(PROSE_WIDTH),
                    style,
                )
                .into_iter()
                .flat_map(|line| indent(vec![line], INDENT))
                .collect()
            }
            BlockKind::Rejected { text, reason, .. } => {
                let mut lines = self.render_user(text, width);
                let style = self.theme.style(TextRole::FeedbackError);
                let mark = format!("{} ", self.theme.cross());
                let lead = u16::try_from(crate::layout::measure(&mark)).unwrap_or(2);
                let wrapped = wrap_text(
                    &sanitise(reason),
                    width.min(PROSE_WIDTH).saturating_sub(lead).max(1),
                    style,
                );
                for (index, mut line) in wrapped.into_iter().enumerate() {
                    let prefix = if index == 0 {
                        Span::styled(mark.clone(), style)
                    } else {
                        Span::raw(" ".repeat(usize::from(lead)))
                    };
                    line.spans.insert(0, prefix);
                    lines.push(line);
                }
                lines
            }
            BlockKind::Compaction { status, summary } => {
                let label = match status {
                    plasma_protocol::CompactionState::Running => "compaction running",
                    plasma_protocol::CompactionState::Completed => "compaction done",
                    plasma_protocol::CompactionState::Failed => "compaction failed",
                };
                let mut lines = vec![Line::from(Span::styled(
                    label,
                    self.theme.style(TextRole::Faint),
                ))];
                if let Some(summary) = summary {
                    lines.extend(indent(
                        wrap_text(
                            summary,
                            width.saturating_sub(INDENT).min(PROSE_WIDTH),
                            self.theme.style(TextRole::Dim),
                        ),
                        INDENT,
                    ));
                }
                lines
            }
            BlockKind::Hook(note) => self.render_hook(&block.id, note, width).0,
            BlockKind::Injection { .. } => self.render_injection(block, width).0,
            BlockKind::Skill { .. } => self.render_skill(block, width).0,
            BlockKind::TaskNote { .. } => self.render_task_note(block, width).0,
            BlockKind::McpFailed { server, reason } => wrap_spans(
                &[
                    Span::styled(
                        format!("{} ", self.theme.bullet()),
                        self.theme.style(TextRole::Faint),
                    ),
                    Span::styled(
                        format!("mcp {}: ", sanitise(server)),
                        self.theme.style(TextRole::Faint),
                    ),
                    Span::styled(
                        one_line(&format!("failed to start: {reason}")),
                        self.theme.style(TextRole::Failed),
                    ),
                ],
                width,
            ),
            BlockKind::Other { kind } => vec![Line::from(Span::styled(
                sanitise(kind),
                self.theme.style(TextRole::Faint),
            ))],
        }
    }

    /// A background task's completion: one row, its result below once opened.
    fn render_task_note(
        &self,
        block: &Block,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let BlockKind::TaskNote { text, status, body } = &block.kind else {
            return (Vec::new(), Vec::new());
        };
        let theme = self.theme;
        let (_, tone) = task_label(*status);
        let glyph = match status {
            TaskStatus::Completed => theme.check(),
            TaskStatus::Failed | TaskStatus::TimedOut | TaskStatus::Cancelled => theme.cross(),
            _ => theme.arrow(),
        };
        let mut head = vec![Span::styled(format!("{glyph} "), theme.style(tone))];
        head.push(Span::styled(
            scrub(&one_line(text)).replace('\u{b7}', theme.separator()),
            theme.style(TextRole::Dim),
        ));
        let mut lines = vec![clip_line(Line::from(head), width, theme)];
        if self.expand_all || self.open_items.contains(&block.id) {
            let mut rows = wrap_text(
                body,
                width.saturating_sub(INDENT),
                theme.style(TextRole::Faint),
            );
            cap_rows(&mut rows, EXPANDED_LINES, theme);
            lines.extend(indent(rows, INDENT));
        }
        let targets = vec![(0..lines.len(), Fold::Item(block.id.clone()))];
        (lines, targets)
    }

    /// An injection strip: one row in the injection hue, and what was injected
    /// or changed below it once opened.
    fn render_strip(
        &self,
        id: &BlockId,
        head: Vec<Span<'static>>,
        body: Vec<Line<'static>>,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let theme = self.theme;
        let bar = Span::styled(
            format!("{} ", theme.vertical()),
            theme.style(TextRole::Injection),
        );
        let mut spans = vec![bar.clone()];
        spans.extend(head);
        let mut lines = vec![clip_line(Line::from(spans), width, theme)];
        if body.is_empty() {
            return (lines, Vec::new());
        }
        if self.expand_all || self.open_items.contains(id) {
            lines.extend(body.into_iter().map(|line| {
                let mut spans = vec![bar.clone(), Span::raw(" ".repeat(usize::from(INDENT)))];
                spans.extend(line.spans);
                Line::from(spans)
            }));
        }
        let targets = vec![(0..lines.len(), Fold::Item(id.clone()))];
        (lines, targets)
    }

    /// An ACLP server's decision, as a strip naming it `aclp(<server>)`; what it
    /// injected or changed is bounded so a long context never swamps the
    /// conversation.
    fn render_hook(
        &self,
        id: &BlockId,
        note: &HookNote,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let theme = self.theme;
        let inner = width.saturating_sub(INDENT + 2);
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let (tone, head) = match &note.effect {
            HookEffect::Deny { reason } => (
                TextRole::Failed,
                format!("denied {}: {reason}", note.method),
            ),
            HookEffect::Allow => (TextRole::Dim, format!("allowed {}", note.method)),
            HookEffect::Rewrite { tool, .. } => (
                TextRole::Dim,
                format!(
                    "rewrote {} arguments",
                    tool.as_deref().unwrap_or("the tool")
                ),
            ),
            HookEffect::Context { lines, bytes, .. } => (
                TextRole::Injection,
                format!(
                    "injected {} line{} ({bytes} bytes) at {}",
                    lines.len(),
                    plural(lines.len()),
                    note.method
                ),
            ),
            HookEffect::Failed { reason, count } => (
                TextRole::Faint,
                format!(
                    "{count} failed deliver{} at {}: {reason}",
                    if *count == 1 { "y" } else { "ies" },
                    note.method
                ),
            ),
        };
        let mut body: Vec<Line<'static>> = Vec::new();
        let note_row =
            |text: &str| Line::from(Span::styled(text.to_owned(), theme.style(TextRole::Faint)));
        match &note.effect {
            HookEffect::Context { lines, .. } if lines.is_empty() => {
                body.push(note_row("the server returned no context"));
            }
            HookEffect::Context { lines, .. } => {
                for text in lines {
                    body.extend(wrap_text(text, inner, theme.style(TextRole::Dim)));
                }
            }
            HookEffect::Rewrite { before, after, .. } => {
                if let Some(before) = before {
                    body.extend(wrap_text(
                        &format!("- {before}"),
                        inner,
                        theme.style(TextRole::DiffRemoved),
                    ));
                }
                body.extend(wrap_text(
                    &format!("+ {after}"),
                    inner,
                    theme.style(TextRole::DiffAdded),
                ));
            }
            HookEffect::Deny { reason } => {
                body.extend(wrap_text(reason, inner, theme.style(TextRole::Failed)));
            }
            HookEffect::Failed { reason, .. } => {
                body.extend(wrap_text(reason, inner, theme.style(TextRole::Dim)));
            }
            HookEffect::Allow => body.push(note_row("the request continued unchanged")),
        }
        if cap_rows(&mut body, HOOK_BODY_ROWS, theme)
            && let Some(mut last) = body.pop()
        {
            last.spans.push(Span::styled(
                "; /aclp recent prints the latest 12 loaded decisions whole",
                theme.style(TextRole::Faint),
            ));
            body.extend(wrap_spans(&last.spans, inner));
        }
        if matches!(
            &note.effect,
            HookEffect::Context {
                truncated: true,
                ..
            }
        ) {
            body.extend(wrap_text(
                &format!(
                    "{} the kernel cut the rest (16 KiB, 64 items); never sent to the model",
                    theme.ellipsis()
                ),
                inner,
                theme.style(TextRole::Faint),
            ));
        }
        let head = vec![
            Span::styled(
                format!("{} ", theme.flow()),
                theme.style(TextRole::Injection),
            ),
            Span::styled(
                format!("aclp({}) ", sanitise(&note.actor)),
                theme
                    .style(TextRole::Injection)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(one_line(&head), theme.style(tone)),
        ];
        self.render_strip(id, head, body, width)
    }

    /// Text plasma added on its own, as a strip; the text itself once opened.
    fn render_injection(
        &self,
        block: &Block,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let BlockKind::Injection { text, body } = &block.kind else {
            return (Vec::new(), Vec::new());
        };
        let theme = self.theme;
        let head = vec![
            Span::styled(
                format!("{} ", theme.flow()),
                theme.style(TextRole::Injection),
            ),
            Span::styled(
                "plasma ",
                theme
                    .style(TextRole::Injection)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("injected: {}", scrub(&one_line(text))),
                theme.style(TextRole::Injection),
            ),
        ];
        let mut rows = wrap_text(
            if body.trim().is_empty() { text } else { body },
            width.saturating_sub(INDENT + 2),
            theme.style(TextRole::Dim),
        );
        cap_rows(&mut rows, EXPANDED_LINES, theme);
        self.render_strip(&block.id, head, rows, width)
    }

    /// A skill's expansion as a `→ skill(name)` strip; its text once opened.
    fn render_skill(
        &self,
        block: &Block,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let BlockKind::Skill { name, body } = &block.kind else {
            return (Vec::new(), Vec::new());
        };
        let theme = self.theme;
        let n = body.lines().count();
        let head = vec![
            Span::styled(
                format!("{} ", theme.flow()),
                theme.style(TextRole::Injection),
            ),
            Span::styled(
                format!("skill({}) ", sanitise(name)),
                theme
                    .style(TextRole::Injection)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{n} line{}", if n == 1 { "" } else { "s" }),
                theme.style(TextRole::Faint),
            ),
        ];
        let mut rows = wrap_text(
            body,
            width.saturating_sub(INDENT + 2),
            theme.style(TextRole::Dim),
        );
        cap_rows(&mut rows, EXPANDED_LINES, theme);
        self.render_strip(&block.id, head, rows, width)
    }

    fn render_user(&mut self, text: &str, width: u16) -> Vec<Line<'static>> {
        let mark = format!("{} ", self.theme.user_mark());
        let available = width
            .min(PROSE_WIDTH)
            .saturating_sub(u16::try_from(crate::layout::measure(&mark)).unwrap_or(2));
        let mut lines = wrap_text(text, available, self.theme.user_style());
        if let Some(first) = lines.first_mut() {
            let mut spans = vec![Span::styled(mark, self.theme.style(TextRole::Faint))];
            spans.append(&mut first.spans);
            *first = Line::from(spans);
        }
        lines
    }

    /// A tool run's rows and the rows each call, or the run's own fold,
    /// covers.
    fn render_tool_run(
        &mut self,
        id: &BlockId,
        run: &ToolRunBlock,
        now: f64,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let (mut lines, targets) = self.render_call_rows(id, run, now, width);
        for (session, reason) in run.calls.iter().flat_map(blocked_resumes) {
            lines.extend(indent(
                wrap_text(
                    &format!("Blocked {}: {}", one_line(&session), one_line(&reason)),
                    width.saturating_sub(INDENT),
                    self.theme.style(TextRole::Blocked),
                ),
                INDENT,
            ));
        }
        (lines, targets)
    }

    fn render_call_rows(
        &self,
        id: &BlockId,
        run: &ToolRunBlock,
        now: f64,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let theme = self.theme;
        let open = self.expand_all || self.open_items.contains(id);
        let fold = || Fold::Item(id.clone());
        let kinds: Vec<&str> = run.calls.iter().map(|call| tool_kind(&call.name)).collect();
        let homogeneous = kinds.windows(2).all(|pair| pair[0] == pair[1]);
        let quiet = run
            .calls
            .iter()
            .all(|call| call.files.is_empty() && call.status != ToolStatus::Error);
        let grouped = self.compact && self.clickable && run.calls.len() > 1;
        if grouped && !open {
            return self.render_summary(id, run, now, width);
        }
        // A long run of one quiet kind reads best as a count: `✓ 12 reads`.
        if !open && !run.live && run.calls.len() > CALL_ROWS && homogeneous && quiet {
            let mut spans = vec![
                Span::styled(format!("{} ", theme.check()), theme.style(TextRole::Done)),
                Span::styled(
                    one_line(&plural(
                        kinds.first().copied().unwrap_or("call"),
                        run.calls.len(),
                    )),
                    theme.style(TextRole::Primary),
                ),
            ];
            if let Some(elapsed) = run.duration().filter(|elapsed| *elapsed >= SHOWN_DURATION) {
                spans.push(Span::styled(
                    format!(" {} {}", theme.separator(), duration(elapsed)),
                    theme.style(TextRole::Faint),
                ));
            }
            return (
                vec![clip_line(Line::from(spans), width, theme)],
                vec![(0..1, fold())],
            );
        }
        let shown = if open { run.calls.len() } else { CALL_ROWS };
        let header = grouped && open;
        let mut lines = Vec::new();
        let mut targets = Vec::new();
        if header {
            lines.extend(summary_line(run, width, theme));
            targets.push((0..lines.len(), fold()));
        }
        for (index, call) in run.calls.iter().enumerate() {
            if index >= shown && !running(call) {
                continue;
            }
            if !lines.is_empty() {
                lines.push(Line::default());
            }
            let start = lines.len();
            let expanded = self.expand_all || self.open_calls.contains(&call.id);
            lines.extend(self.render_call(call, expanded, now, width, header));
            targets.push((start..lines.len(), Fold::Call(call.id.clone())));
        }
        let separator = theme.separator();
        let footer = if header || run.calls.len() <= CALL_ROWS {
            None
        } else if open {
            Some(format!(
                "  {} {separator} click to collapse",
                plural("call", run.calls.len())
            ))
        } else {
            let hidden = run.calls[CALL_ROWS..].iter().filter(|call| !running(call));
            let count = hidden.clone().count();
            (count > 0).then(|| {
                let more = format!(
                    "  +{count} more {separator} {}",
                    one_line(&kinds_text(hidden))
                );
                if self.clickable {
                    format!("{more} {separator} {}", diff::EXPAND_HINT)
                } else {
                    more
                }
            })
        };
        if let Some(footer) = footer {
            targets.push((lines.len()..lines.len() + 1, fold()));
            lines.push(clip_line(
                Line::from(Span::styled(footer, theme.style(TextRole::Faint))),
                width,
                theme,
            ));
        }
        (lines, targets)
    }

    /// A run folded to what it did, `✓ ran 2 commands, read 3 files · 4.1s`;
    /// while it runs, the calls still going show under that line.
    fn render_summary(
        &self,
        id: &BlockId,
        run: &ToolRunBlock,
        now: f64,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let theme = self.theme;
        let mut lines: Vec<Line<'static>> = summary_line(run, width, theme).into_iter().collect();
        let mut targets = vec![(0..lines.len(), Fold::Item(id.clone()))];
        for call in run.calls.iter().filter(|c| running(c)) {
            let start = lines.len();
            lines.extend(self.render_call(call, false, now, width, true));
            targets.push((start..lines.len(), Fold::Call(call.id.clone())));
        }
        (lines, targets)
    }

    fn render_call(
        &self,
        call: &ToolCall,
        expanded: bool,
        now: f64,
        width: u16,
        nested: bool,
    ) -> Vec<Line<'static>> {
        let inset = if nested {
            INDENT.min(width.saturating_sub(HANG + 1))
        } else {
            0
        };
        let width = width - inset;
        let pending = running(call);
        // The kernel gives commands entered in shell mode `shell_` IDs.
        let compact = self.compact
            && !expanded
            && !nested
            && !pending
            && (call.name.starts_with("mcp__")
                || (is_shell(&call.name) && !call.id.starts_with("shell_")));
        let exit = call_exit(call);
        let mut lines = call_line(
            call,
            exit.as_deref(),
            compact,
            expanded,
            now,
            width,
            self.theme,
        );
        if !pending {
            if !compact
                || call.status == ToolStatus::Error
                || call.error.is_some()
                || exit.is_some()
            {
                lines.extend(call_body(
                    call,
                    expanded,
                    compact,
                    self.clickable,
                    width,
                    self.theme,
                ));
            }
            if expanded {
                lines.extend(call_notes(call, width, self.theme));
            }
        }
        if inset == 0 {
            lines
        } else {
            indent(lines, inset)
        }
    }

    /// A subagent's rows; a click anywhere on them shows or hides the whole
    /// result.
    fn render_subagent(
        &mut self,
        block: &SubagentBlock<'_>,
        now: f64,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let lines = self.subagent_lines(block, now, width);
        let targets = if block.complete() {
            vec![(0..lines.len(), Fold::Item(block.id.clone()))]
        } else {
            Vec::new()
        };
        (lines, targets)
    }

    fn subagent_lines(
        &mut self,
        block: &SubagentBlock<'_>,
        now: f64,
        width: u16,
    ) -> Vec<Line<'static>> {
        let theme = self.theme;
        let task = block.task;
        let resumed = task.kind.as_deref() == Some("resumed");
        let (label, tone) = match task.status {
            TaskStatus::Running if resumed => ("running", TextRole::ResumedRunning),
            TaskStatus::Blocked if resumed => ("blocked", TextRole::Blocked),
            TaskStatus::Pending | TaskStatus::Ready if resumed => ("queued", TextRole::Queued),
            _ => task_label(task.status),
        };
        let end = task
            .time
            .completed
            .or_else(|| (!block.complete()).then_some(now));
        // The same state marks as a tool row: one cell wide on every terminal,
        // where a role emoji's width is not.
        let glyph = match task.status {
            TaskStatus::Running => crate::agents::spinner(now, theme),
            TaskStatus::Completed => theme.check(),
            TaskStatus::Failed | TaskStatus::TimedOut | TaskStatus::Cancelled => theme.cross(),
            _ => theme.arrow(),
        };
        let separator = format!(" {} ", theme.separator());
        let mut header = vec![
            Span::styled(format!("{glyph} "), theme.style(tone)),
            Span::styled(
                one_line(&block.name),
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            ),
        ];
        if resumed {
            header.push(Span::styled(
                separator.clone(),
                theme.style(TextRole::Faint),
            ));
            header.push(Span::styled("resumed", theme.style(TextRole::Dim)));
        }
        if !task.title.trim().is_empty() && block.name != task.title.trim() {
            header.push(Span::styled(
                separator.clone(),
                theme.style(TextRole::Faint),
            ));
            header.push(Span::styled(
                one_line(&task.title),
                theme.style(TextRole::Dim),
            ));
        }
        if resumed || task.status != TaskStatus::Completed {
            header.push(Span::styled(separator, theme.style(TextRole::Faint)));
            header.push(Span::styled(label, theme.style(tone)));
        }
        if resumed && let Some(error) = &task.error {
            header.push(Span::styled(
                format!(" {} {}", theme.separator(), one_line(error)),
                theme.style(TextRole::Dim),
            ));
        }
        if let Some(elapsed) = elapsed_between(task.time.started, end) {
            header.push(Span::styled(
                format!(" {} {}", theme.separator(), duration(elapsed)),
                theme.style(TextRole::Faint),
            ));
        }
        let open = self.expand_all || self.open_items.contains(&block.id);
        if block.complete() && self.clickable && !open {
            header.push(Span::styled(
                format!(" {} click to expand", theme.separator()),
                theme.style(TextRole::Faint),
            ));
        }
        let mut lines = vec![clip_line(Line::from(header), width, theme)];
        if !block.complete() || (self.clickable && !open) {
            return lines;
        }
        let elbow = format!("  {} ", theme.elbow());
        let result = task
            .result
            .as_deref()
            .map(str::trim)
            .filter(|result| !result.is_empty());
        // The header already names a failed or cancelled run.
        let Some(result) = result else {
            if task.status == TaskStatus::Completed && !resumed {
                lines.push(Line::from(vec![
                    Span::styled(elbow, theme.style(TextRole::Faint)),
                    Span::styled("returned to parent", theme.style(TextRole::Faint)),
                ]));
            }
            return lines;
        };
        let lead = u16::try_from(crate::layout::measure(&elbow)).unwrap_or(4);
        let rendered: Vec<_> = tinted(
            self.markdown
                .render_full_width(&block.id, result, width.saturating_sub(lead), theme),
            theme.style(TextRole::Dim),
        )
        .into_iter()
        .filter(|line| open || !blank(line))
        .collect();
        let shown = if open { rendered.len() } else { 3 };
        let omitted = rendered.len().saturating_sub(shown);
        for (index, line) in rendered.into_iter().take(shown).enumerate() {
            let head = if index == 0 {
                elbow.clone()
            } else {
                " ".repeat(usize::from(lead))
            };
            let mut spans = vec![Span::styled(head, theme.style(TextRole::Faint))];
            spans.extend(line.spans);
            lines.push(Line::from(spans));
        }
        if omitted > 0 {
            lines.push(diff::omitted(omitted, self.clickable, width, theme));
        }
        lines
    }
}

/// Columns every transcript row keeps from the terminal edge.
const GUTTER: u16 = 1;
/// Columns prose keeps inside the gutter, so it lines up with the text after a
/// two-cell mark such as the prompt's or a tool row's.
const INDENT: u16 = 2;

/// Rows of injected text or rewritten arguments an ACLP line shows.
const HOOK_BODY_ROWS: usize = 6;
/// Rows a call's key argument, such as a long command, may wrap over.
const CALL_LINES: usize = 3;
/// Calls a run lists one per row before the rest fold into `+N more`.
const CALL_ROWS: usize = 5;
/// Output lines a call row previews.
const OUTPUT_LINES: usize = 3;
/// Diff rows a write, edit or patch previews.
const DIFF_LINES: usize = 8;
/// Output lines and diff rows an expanded call shows; the rest are counted.
const EXPANDED_LINES: usize = 200;
/// Shorter durations are noise and are left out of a settled row.
const SHOWN_DURATION: f64 = 100.0;

/// Keep the first `limit` rows and count the rest on one faint row; true when
/// it cut any.
fn cap_rows(rows: &mut Vec<Line<'static>>, limit: usize, theme: Theme) -> bool {
    let Some(more) = rows.len().checked_sub(limit).filter(|n| *n > 0) else {
        return false;
    };
    rows.truncate(limit);
    rows.push(Line::from(Span::styled(
        format!("{} +{more} more rows", theme.ellipsis()),
        theme.style(TextRole::Faint),
    )));
    true
}

fn indent(lines: Vec<Line<'static>>, columns: u16) -> Vec<Line<'static>> {
    lines
        .into_iter()
        .map(|line| {
            if blank(&line) {
                return line;
            }
            let mut spans = vec![Span::raw(" ".repeat(usize::from(columns)))];
            spans.extend(line.spans);
            Line::from(spans).style(line.style)
        })
        .collect()
}

/// Recolour rendered markdown in one quieter tone, keeping bold, italic and
/// the inline-code background.
fn tinted(lines: Vec<Line<'static>>, style: ratatui::style::Style) -> Vec<Line<'static>> {
    lines
        .into_iter()
        .map(|line| {
            let spans = line
                .spans
                .into_iter()
                .map(|span| {
                    let patched = span.style.patch(style);
                    Span::styled(span.content, patched)
                })
                .collect::<Vec<_>>();
            Line::from(spans).style(line.style)
        })
        .collect()
}

fn call_exit(call: &ToolCall) -> Option<String> {
    // A signal or a timeout has no exit code; the text of an old event does.
    call.facts
        .exit
        .map(|code| code.to_string())
        .or_else(|| {
            let typed = call.facts.signal.is_some() || call.facts.timed_out == Some(true);
            call.output
                .as_deref()
                .filter(|_| !typed)
                .and_then(|output| exit_code(output).1)
                .map(str::to_owned)
        })
        .filter(|code| code != "0")
}

/// One call row: state glyph and tool name. Pending rows add only elapsed
/// time; settled rows can also show arguments and result details.
fn call_line(
    call: &ToolCall,
    exit: Option<&str>,
    compact: bool,
    expanded: bool,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let pending = running(call);
    let (glyph, tone) = match call.status {
        ToolStatus::Error => (theme.cross(), TextRole::Failed),
        ToolStatus::Completed if exit.is_some() => (theme.cross(), TextRole::Failed),
        ToolStatus::Completed => (theme.check(), TextRole::Done),
        ToolStatus::Running | ToolStatus::Streaming => (theme.arrow(), TextRole::Running),
    };
    let mut spans = vec![
        Span::styled(format!("{glyph} "), theme.style(tone)),
        Span::styled(
            one_line(&if pending {
                pending_tool_label(&call.name, theme)
            } else {
                tool_label(&call.name, theme)
            }),
            theme
                .style(if pending {
                    TextRole::Running
                } else {
                    TextRole::Primary
                })
                .add_modifier(Modifier::BOLD),
        ),
    ];
    let detail_start = spans.len();
    if pending {
        if let Some(elapsed) = elapsed_between(call.started, Some(now)) {
            spans.push(Span::styled(
                format!(" {} {}", theme.separator(), duration(elapsed)),
                theme.style(TextRole::Faint),
            ));
        }
    } else if let Some(detail) = &call.detail {
        // A command is code: it sits on the code surface with a crisp `$` prompt.
        spans.push(Span::raw(" "));
        if is_shell(&call.name) {
            spans.push(Span::styled(
                "$ ",
                theme
                    .style(TextRole::CommandPrompt)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        spans.push(Span::styled(
            if expanded {
                one_line(&first_line(detail))
            } else {
                scrub(&one_line(&first_line(detail)))
            },
            theme.style(if is_shell(&call.name) {
                TextRole::InlineCode
            } else {
                TextRole::Dim
            }),
        ));
    }
    let mut body = std::mem::take(&mut spans);
    let (added, removed) = call.files.iter().fold((0, 0), |(added, removed), file| {
        (added + file.additions, removed + file.deletions)
    });
    if !pending && (added > 0 || removed > 0) {
        spans.push(Span::styled(
            format!(" +{added}"),
            theme.style(TextRole::DiffAdded),
        ));
        spans.push(Span::styled(
            format!(" {}{removed}", theme.minus()),
            theme.style(TextRole::DiffRemoved),
        ));
    }
    if !pending
        && let Some(elapsed) =
            elapsed_between(call.started, call.completed).filter(|ms| *ms >= SHOWN_DURATION)
    {
        spans.push(Span::styled(
            format!(" {} {}", theme.separator(), duration(elapsed)),
            theme.style(TextRole::Faint),
        ));
    }
    let result_start = spans.len();
    if !pending && let Some(code) = exit {
        spans.push(Span::styled(
            format!(" {} exit {code}", theme.separator()),
            theme.style(TextRole::Failed),
        ));
    }
    if !pending {
        for (tag, role) in fact_tags(call) {
            spans.push(Span::styled(
                format!(" {} {tag}", theme.separator()),
                theme.style(role),
            ));
        }
    }
    if compact {
        // Keep the result readable even when the argument takes the rest of the row.
        let detail = body.split_off(detail_start);
        body.extend(spans.drain(result_start..));
        body.extend(spans);
        body.extend(detail);
        return vec![clip_line(Line::from(body), width, theme)];
    }
    let glyph = body.remove(0);
    let mut rows = wrap_spans(&body, width.saturating_sub(2));
    if !pending && !expanded && rows.len() > CALL_LINES {
        rows.truncate(CALL_LINES);
        if let Some(last) = rows.last_mut() {
            let room = width.saturating_sub(3);
            *last = clip_line(std::mem::take(last), room, theme);
            last.spans
                .push(Span::styled(theme.ellipsis(), theme.style(TextRole::Faint)));
        }
    }
    let count = rows.len();
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            let lead = if index == 0 {
                glyph.clone()
            } else {
                Span::raw("  ")
            };
            let mut out = vec![lead];
            out.extend(row.spans);
            if index + 1 == count {
                out.extend(spans.iter().cloned());
            }
            clip_line(Line::from(out), width, theme)
        })
        .collect()
}

/// What the tool itself reported about how a call ended, as words so no tier
/// needs colour to read them. Only a reported fact makes a tag: a result that
/// merely reads like "no matches" does not.
fn fact_tags(call: &ToolCall) -> Vec<(String, TextRole)> {
    let facts = &call.facts;
    let mut tags = Vec::new();
    if facts.timed_out == Some(true) {
        tags.push(("timed out".to_string(), TextRole::Failed));
    }
    if let Some(signal) = facts.signal {
        tags.push((format!("signal {signal}"), TextRole::Failed));
    }
    if facts.cancelled == Some(true) {
        tags.push(("cancelled".to_string(), TextRole::Dim));
    }
    if facts.no_matches == Some(true) && call.status == ToolStatus::Completed {
        tags.push(("no matches".to_string(), TextRole::Dim));
    }
    if facts.truncated == Some(true) {
        tags.push(("truncated".to_string(), TextRole::Warning));
    }
    if facts.task_id.is_some() && facts.exit.is_none() && is_shell(&call.name) {
        tags.push(("started in background".to_string(), TextRole::Waiting));
    }
    tags
}

fn is_shell(name: &str) -> bool {
    matches!(name, "shell" | "bash")
}

/// The lines an expanded call ends with: where the tool cut its own output,
/// which the rows above cannot show, and an exit code the row leaves out.
fn call_notes(call: &ToolCall, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let facts = &call.facts;
    let mut notes = Vec::new();
    if facts.truncated == Some(true) {
        let omitted = match (facts.omitted_lines, facts.omitted_bytes) {
            (Some(lines), _) => format!(" ({lines} lines omitted)"),
            (None, Some(bytes)) => format!(" ({bytes} bytes omitted)"),
            (None, None) => String::new(),
        };
        notes.push((
            format!("  output truncated by the tool{omitted}"),
            TextRole::Warning,
        ));
    }
    if is_shell(&call.name) && facts.exit == Some(0) {
        notes.push(("  exit 0".to_string(), TextRole::Faint));
    }
    notes
        .into_iter()
        .map(|(text, role)| {
            clip_line(
                Line::from(Span::styled(text, theme.style(role))),
                width,
                theme,
            )
        })
        .collect()
}

/// What a call row folds under it: the compact diff of a file change, the
/// first lines of command output, or nothing for reads. Expanded, it is the
/// whole error, every diff with its context and the output of any tool, each
/// up to [`EXPANDED_LINES`]. `clickable` lets an omission hint offer a click.
fn call_body(
    call: &ToolCall,
    expanded: bool,
    compact: bool,
    clickable: bool,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let hint = clickable && !expanded;
    let mut lines = Vec::new();
    if let Some(error) = &call.error {
        if !expanded {
            return vec![clip_line(
                Line::from(Span::styled(
                    format!("  {}", scrub(&one_line(&first_line(error)))),
                    theme.style(TextRole::Failed),
                )),
                width,
                theme,
            )];
        }
        lines.extend(indent(
            wrap_text(
                error.trim_end(),
                width.saturating_sub(INDENT),
                theme.style(TextRole::Failed),
            ),
            INDENT,
        ));
    }
    if !call.files.is_empty() {
        let named =
            call.files.len() > 1 || call.detail.as_deref() != Some(call.files[0].file.as_str());
        for file in &call.files {
            if named {
                lines.push(clip_line(
                    Line::from(vec![
                        Span::styled(
                            format!("  {}", one_line(&file.file)),
                            theme.style(TextRole::Dim),
                        ),
                        Span::styled(
                            format!(" +{}", file.additions),
                            theme.style(TextRole::DiffAdded),
                        ),
                        Span::styled(
                            format!(" {}{}", theme.minus(), file.deletions),
                            theme.style(TextRole::DiffRemoved),
                        ),
                    ]),
                    width,
                    theme,
                ));
            }
            let write = call.name == "write";
            if write && expanded && file.status.as_deref() == Some("added") {
                lines.push(clip_line(
                    Line::from(Span::styled("  new file", theme.style(TextRole::Dim))),
                    width,
                    theme,
                ));
            }
            if let Some(patch) = &file.patch {
                let limit = if expanded { EXPANDED_LINES } else { DIFF_LINES };
                lines.extend(diff::render(patch, !expanded, limit, hint, width, theme));
            } else if let Some(size) = file.omitted.filter(|_| expanded) {
                lines.push(clip_line(
                    Line::from(Span::styled(
                        format!("  {} KB, too large to show", size.div_ceil(1024)),
                        theme.style(TextRole::Dim),
                    )),
                    width,
                    theme,
                ));
            }
        }
        return lines;
    }
    if !expanded
        && call.status == ToolStatus::Completed
        && call.executed
        && call.error.is_none()
        && call.name == "mcp__endurance__ticket_get"
        && let Some(card) = crate::cards::ticket(
            call.endurance_ticket.as_ref(),
            call.output.as_deref(),
            width.saturating_sub(INDENT),
            theme,
        )
    {
        return indent(card, INDENT);
    }
    let launched =
        is_shell(&call.name) && call.facts.task_id.is_some() && call.facts.exit.is_none();
    if !expanded && (launched || !shows_output(&call.name) || !blocked_resumes(call).is_empty()) {
        return lines;
    }
    // The shell tool tells the model "(no output)" and the exit code; the row
    // alone says both.
    let Some(output) = call
        .output
        .as_deref()
        .map(|output| exit_code(output).0)
        .filter(|output| !output.trim().is_empty() && output.trim() != "(no output)")
    else {
        return lines;
    };
    let text = sanitise(output);
    let logical: Vec<&str> = text
        .trim_end()
        .lines()
        .filter(|line| expanded || !line.trim().is_empty())
        .collect();
    let style = theme.style(if call.status == ToolStatus::Error {
        TextRole::Failed
    } else {
        TextRole::Dim
    });
    let limit = if expanded {
        EXPANDED_LINES
    } else if compact {
        1
    } else {
        OUTPUT_LINES
    };
    let start = lines.len();
    for line in logical.iter().take(limit) {
        if expanded {
            lines.extend(indent(
                wrap_text(line, width.saturating_sub(HANG), style),
                HANG,
            ));
        } else {
            lines.push(clip_line(
                Line::from(Span::styled(
                    format!(
                        "{}{}",
                        " ".repeat(usize::from(HANG)),
                        crate::layout::expand_tabs(line)
                    ),
                    style,
                )),
                width,
                theme,
            ));
        }
    }
    if !compact && logical.len() > limit {
        let hidden = logical.len() - limit;
        let mut text = format!(
            "{}{} {hidden} more line{}",
            " ".repeat(usize::from(HANG)),
            theme.ellipsis(),
            if hidden == 1 { "" } else { "s" }
        );
        if hint {
            text.push_str(&format!(" {} {}", theme.separator(), diff::EXPAND_HINT));
        }
        lines.push(clip_line(
            Line::from(Span::styled(text, theme.style(TextRole::Faint))),
            width,
            theme,
        ));
    }
    // The first output row hangs under the command, as a result of it.
    if let Some(first) = lines.get_mut(start) {
        if let Some(lead) = first.spans.first_mut() {
            if let Some(rest) = lead.content.get(usize::from(HANG)..) {
                lead.content = rest.to_string().into();
            } else {
                lead.content = String::new().into();
            }
            if lead.content.is_empty() {
                first.spans.remove(0);
            }
        }
        first.spans.insert(
            0,
            Span::styled(
                format!("  {} ", theme.elbow()),
                theme.style(TextRole::Faint),
            ),
        );
    }
    lines
}

fn text_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Columns a command's output hangs under its row: the elbow and its gap.
const HANG: u16 = 4;

/// A shell result split into its output and the code on its last
/// `Exit code: N` line, which the row shows instead.
fn exit_code(output: &str) -> (&str, Option<&str>) {
    let trimmed = output.trim_end();
    let (body, last) = trimmed.rsplit_once('\n').unwrap_or(("", trimmed));
    match last.strip_prefix("Exit code: ") {
        Some(code) => (body, Some(code.trim())),
        None => (output, None),
    }
}

/// Reads, writes and question answers are summarised by their row; their
/// raw output only shows once the call is expanded.
fn shows_output(name: &str) -> bool {
    !matches!(
        name,
        "read" | "write" | "edit" | "patch" | "agent" | "subagent" | "task" | "question" | "skill"
    )
}

pub(crate) fn elapsed_between(start: Option<f64>, end: Option<f64>) -> Option<f64> {
    let elapsed = end? - start?;
    (elapsed.is_finite() && elapsed >= 0.0).then_some(elapsed)
}

pub(crate) fn pending_tool_label(name: &str, theme: Theme) -> String {
    if name.starts_with("mcp__") {
        tool_label(name, theme)
    } else {
        name.to_string()
    }
}

/// The name a settled call row shows: `bash` → `shell`.
fn tool_label(name: &str, theme: Theme) -> String {
    if let Some(rest) = name.strip_prefix("mcp__") {
        return rest.split_once("__").map_or_else(
            || rest.to_string(),
            |(server, tool)| format!("{server} {} {tool}", theme.arrow()),
        );
    }
    match name {
        "bash" | "shell" => "shell".to_string(),
        "webfetch" | "web_fetch" | "fetch" => "fetch".to_string(),
        "websearch" | "web_search" => "web search".to_string(),
        "agent" | "subagent" | "task" => "agent".to_string(),
        "question" => "asked".to_string(),
        other => other.to_string(),
    }
}

fn tool_kind(name: &str) -> &str {
    match name {
        "read" => "read",
        "write" | "edit" | "patch" => "write",
        "grep" | "glob" | "search" | "websearch" | "web_search" => "search",
        "bash" | "shell" => "command",
        "webfetch" | "web_fetch" | "fetch" => "fetch",
        "agent" | "subagent" | "task" => "agent",
        "list" => "list",
        other => other,
    }
}

fn plural(kind: &str, count: usize) -> String {
    format!("{count} {}", kind_word(kind, count))
}

fn kind_word(kind: &str, count: usize) -> String {
    match (kind, count) {
        ("search", 1) => "search".to_string(),
        ("search", _) => "searches".to_string(),
        ("command", 1) => "command".to_string(),
        ("command", _) => "commands".to_string(),
        ("fetch", 1) => "fetch".to_string(),
        ("fetch", _) => "fetches".to_string(),
        (kind, 1) => kind.to_string(),
        (kind, _) => format!("{kind}s"),
    }
}
fn running(call: &ToolCall) -> bool {
    matches!(call.status, ToolStatus::Running | ToolStatus::Streaming)
}

/// What the finished calls of a run did, `✓ ran 2 commands, read 3 files · 4.1s`.
fn summary_line(run: &ToolRunBlock, width: u16, theme: Theme) -> Option<Line<'static>> {
    let done: Vec<ToolCall> = run.calls.iter().filter(|c| !running(c)).cloned().collect();
    if done.is_empty() {
        return None;
    }
    let failed = done
        .iter()
        .filter(|c| c.status == ToolStatus::Error)
        .count();
    let (glyph, tone) = if failed > 0 {
        (theme.cross(), TextRole::Failed)
    } else {
        (theme.check(), TextRole::Done)
    };
    let mut spans = vec![
        Span::styled(format!("{glyph} "), theme.style(tone)),
        Span::styled(one_line(&did_text(&done)), theme.style(TextRole::Primary)),
    ];
    let (added, removed) = done
        .iter()
        .flat_map(|call| &call.files)
        .fold((0, 0), |(a, r), f| (a + f.additions, r + f.deletions));
    if added > 0 || removed > 0 {
        spans.push(Span::styled(
            format!(" +{added}"),
            theme.style(TextRole::DiffAdded),
        ));
        spans.push(Span::styled(
            format!(" {}{removed}", theme.minus()),
            theme.style(TextRole::DiffRemoved),
        ));
    }
    let separator = theme.separator();
    if failed > 0 {
        spans.push(Span::styled(
            format!(" {separator} {failed} failed"),
            theme.style(TextRole::Failed),
        ));
    }
    if let Some(elapsed) = run.duration().filter(|e| *e >= SHOWN_DURATION && !run.live) {
        spans.push(Span::styled(
            format!(" {separator} {}", duration(elapsed)),
            theme.style(TextRole::Faint),
        ));
    }
    Some(clip_line(Line::from(spans), width, theme))
}

/// What a set of calls did, in the order each kind first ran:
/// `ran 2 commands, read 3 files, called endurance 4 times`.
fn did_text(calls: &[ToolCall]) -> String {
    let mut done: Vec<(String, usize)> = Vec::new();
    for call in calls {
        let key = match call.name.strip_prefix("mcp__") {
            Some(rest) => format!("mcp:{}", rest.split("__").next().unwrap_or(rest)),
            None => tool_kind(&call.name).to_string(),
        };
        match done.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, n)) => *n += 1,
            None => done.push((key, 1)),
        }
    }
    let s = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    done.into_iter()
        .map(|(key, n)| match key.as_str() {
            "command" => format!("ran {}", s(n, "command", "commands")),
            "read" => format!("read {}", s(n, "file", "files")),
            "write" => format!("edited {}", s(n, "file", "files")),
            "search" => format!("ran {}", s(n, "search", "searches")),
            "fetch" => format!("fetched {}", s(n, "page", "pages")),
            "agent" => format!("started {}", s(n, "agent", "agents")),
            other => {
                let name = other.strip_prefix("mcp:").unwrap_or(other);
                match n {
                    1 => format!("called {name}"),
                    _ => format!("called {name} {n} times"),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `3 reads, 1 search` for a set of calls.
fn kinds_text<'a>(calls: impl Iterator<Item = &'a ToolCall>) -> String {
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for call in calls {
        let kind = tool_kind(&call.name);
        match kinds.iter_mut().find(|(seen, _)| *seen == kind) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => kinds.push((kind, 1)),
        }
    }
    kinds
        .into_iter()
        .map(|(kind, count)| plural(kind, count))
        .collect::<Vec<_>>()
        .join(", ")
}

fn task_label(status: TaskStatus) -> (&'static str, TextRole) {
    match status {
        TaskStatus::Pending | TaskStatus::Blocked | TaskStatus::Ready => {
            ("queued", TextRole::Queued)
        }
        TaskStatus::Running => ("running", TextRole::Running),
        TaskStatus::Waiting => ("waiting", TextRole::Waiting),
        TaskStatus::Completed => ("done", TextRole::Done),
        TaskStatus::Failed | TaskStatus::TimedOut => ("failed", TextRole::Failed),
        TaskStatus::Cancelled => ("cancelled", TextRole::Queued),
    }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// The explicit omission line a reader sees at the top of a re-emitted page.
pub fn omitted_line(text: &str, width: u16, theme: Theme) -> Line<'static> {
    clip_line(
        Line::from(vec![
            Span::raw(" ".repeat(usize::from(GUTTER))),
            Span::styled(sanitise(text), theme.style(TextRole::Faint)),
        ]),
        width,
        theme,
    )
}

/// Whether a rendered block is only blank rows.
pub fn is_empty(rendered: &Rendered) -> bool {
    rendered.lines.iter().all(blank)
}

/// The active session's transcript as plain ASCII text, one logical line per
/// row of the default view, items separated by a blank line. Prompts start
/// with `> `.
pub fn plain_text(state: &AppState, compact: bool, now: f64) -> Vec<String> {
    let mut renderer = Renderer::new(Theme::new(ColorTier::Mono, GlyphTier::Ascii));
    renderer.set_compact(compact);
    let blocks = state.blocks();
    let subagents = subagents(&state.tasks, state.active_session());
    let mut out: Vec<String> = Vec::new();
    for item in sequence(&blocks, &subagents) {
        if !out.is_empty() {
            out.push(String::new());
        }
        out.extend(
            renderer
                .render_item(item, now, UNWRAPPED)
                .iter()
                .map(|line| {
                    let text = line.to_string();
                    let text = text.strip_prefix(' ').unwrap_or(&text);
                    text.trim_end().to_owned()
                }),
        );
    }
    out
}
