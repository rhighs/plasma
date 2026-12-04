use crate::diff;
use crate::internals::scrub;
use crate::layout::{blank, clip_line, duration, wrap_spans, wrap_text};
use crate::markdown::{Markdown, PROSE_WIDTH, UNWRAPPED};
use crate::sanitise::one_line;
use crate::sanitise::sanitise;
use crate::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_protocol::{TaskInfo, TaskStatus};
use plasma_tui_core::{
    AppState, Block, BlockId, BlockKind, TaskState, ToolCall, ToolRunBlock, ToolStatus,
};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub id: BlockId,
    pub lines: Vec<Line<'static>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub commit: Vec<Rendered>,
    pub commit_runs: Vec<(BlockId, usize)>,
    pub stream_commit: Vec<Line<'static>>,
    pub stream_advances: Vec<(BlockId, usize)>,
    pub tail: Vec<Rendered>,
}

impl Plan {
    pub fn commit_ids(&self) -> Vec<BlockId> {
        self.commit
            .iter()
            .map(|rendered| rendered.id.clone())
            .collect()
    }
}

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

pub fn commit_lines(plan: &Plan) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for rendered in &plan.commit {
        lines.extend(rendered.lines.clone());
        lines.push(Line::default());
    }
    lines.extend(plan.stream_commit.clone());
    lines
}

#[derive(Debug, Clone)]
pub struct SubagentBlock<'a> {
    pub id: BlockId,
    pub task: &'a TaskInfo,
    pub name: String,
}

impl SubagentBlock<'_> {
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

#[derive(Debug, Clone, PartialEq)]
pub struct ChildRow {
    pub session_id: String,
    pub title: String,
    pub agent: Option<String>,
    pub running: bool,
    pub cost: f64,
    pub updated: f64,
}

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

pub fn active_child(state: &AppState) -> Option<String> {
    let blocks = subagents(&state.tasks, state.active_session());
    blocks
        .iter()
        .rev()
        .find(|block| block.task.status == TaskStatus::Waiting && block.task.session_id.is_some())
        .or_else(|| {
            blocks.iter().rev().find(|block| {
                block.task.status == TaskStatus::Running && block.task.session_id.is_some()
            })
        })
        .and_then(|block| block.task.session_id.clone())
}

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

pub fn revealed_reasoning(state: &AppState) -> Vec<BlockId> {
    state
        .blocks()
        .into_iter()
        .filter(|block| block.complete && matches!(block.kind, BlockKind::Reasoning { .. }))
        .map(|block| block.id.clone())
        .collect()
}

pub const SPAWNING_TOOLS: &[&str] = &["agent", "subagent", "session_resume"];

#[derive(Debug, Clone)]
pub enum Item<'a> {
    Block(&'a Block),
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

pub fn sequence<'a>(blocks: &'a [Arc<Block>], subagents: &'a [SubagentBlock<'a>]) -> Vec<Item<'a>> {
    if subagents.is_empty() {
        return blocks.iter().map(|block| Item::Block(block)).collect();
    }
    let mut anchored: Vec<(usize, &SubagentBlock<'a>)> = Vec::with_capacity(subagents.len());
    for subagent in subagents {
        if let Some(index) = anchor(blocks, subagent) {
            anchored.push((index, subagent));
        }
    }
    anchored.sort_by_key(|(index, _)| *index);
    let mut items = Vec::with_capacity(blocks.len() + anchored.len());
    let mut cursor = 0usize;
    for (block_index, block) in blocks.iter().enumerate() {
        let start = cursor;
        while cursor < anchored.len() && anchored[cursor].0 == block_index {
            cursor += 1;
        }
        let children = &anchored[start..cursor];
        match &block.kind {
            BlockKind::ToolRun(run) if !children.is_empty() => {
                let replaced: Vec<_> = run
                    .calls
                    .iter()
                    .filter(|call| {
                        spawning(call)
                            && blocked_resumes(call).is_empty()
                            && children.iter().any(|(_, child)| match &child.task.call_id {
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
        items.extend(children.iter().map(|(_, child)| Item::Subagent(child)));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheKey {
    Block(u64, bool),
    Spawner(u64, bool, u64),
    Subagent {
        status: TaskStatus,
        started: Option<u64>,
        completed: Option<u64>,
        title: u64,
        name: u64,
        result: u64,
        error: u64,
    },
    Live,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fold {
    Item(BlockId),
    Call(String),
}

#[derive(Debug)]
struct Cached {
    width: u16,
    key: CacheKey,
    folds: u64,
    highlighted: bool,
    lines: Vec<Line<'static>>,
    targets: Vec<(Range<usize>, Fold)>,
}

pub(crate) enum HistoryAnchor {
    Banner(usize),
    Block(BlockId, usize),
}

fn history_chars(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .flat_map(|span| span.content.chars())
        .filter(|c| !c.is_whitespace())
        .count()
        .max(1)
}

#[derive(Debug, Clone)]
struct MeasuredItem {
    id: BlockId,
    key: CacheKey,
    folds: u64,
    lines_len: usize,
}

pub struct Renderer {
    theme: Theme,
    markdown: Markdown,
    committed: BTreeSet<BlockId>,
    cache: HashMap<BlockId, Cached>,
    offsets: Vec<usize>,
    measured: Vec<MeasuredItem>,
    measured_width: u16,
    reading_anchor: Option<(usize, HistoryAnchor)>,
    wraps: u64,
    open_items: BTreeSet<BlockId>,
    open_calls: BTreeSet<String>,
    expand_all: bool,
    folds: u64,
    compact: bool,
    streamed_text_bytes: HashMap<BlockId, usize>,
    committed_calls: HashMap<BlockId, usize>,
}

impl Renderer {
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            markdown: Markdown::new(),
            committed: BTreeSet::new(),
            cache: HashMap::new(),
            offsets: Vec::new(),
            measured: Vec::new(),
            measured_width: 0,
            reading_anchor: None,
            wraps: 0,
            open_items: BTreeSet::new(),
            open_calls: BTreeSet::new(),
            expand_all: false,
            folds: 0,
            compact: false,
            streamed_text_bytes: HashMap::new(),
            committed_calls: HashMap::new(),
        }
    }

    pub fn highlighter(&self) -> &crate::highlight::Highlighter {
        self.markdown.highlighter()
    }

    pub fn frozen_markdown_blocks(&self) -> usize {
        self.markdown.frozen_len()
    }

    pub fn set_compact(&mut self, compact: bool) {
        if self.compact != compact {
            self.compact = compact;
            self.folds = self.folds.wrapping_add(1);
            self.offsets.clear();
        }
    }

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
        self.measured.clear();
    }

    pub fn reset(&mut self) {
        self.committed.clear();
        self.committed_calls.clear();
        self.streamed_text_bytes.clear();
        self.markdown.clear();
        self.cache.clear();
        self.offsets.clear();
        self.measured.clear();
    }

    pub fn committed(&self) -> usize {
        self.committed.len()
    }

    pub fn mark_committed(&mut self, ids: &[BlockId]) {
        for id in ids {
            self.cache.remove(id);
            self.markdown.forget(id);
            self.streamed_text_bytes.remove(id);
        }
        self.offsets.clear();
        self.measured.clear();
        self.committed.extend(ids.iter().cloned());
    }

    pub fn mark_committed_runs(&mut self, runs: &[(BlockId, usize)]) {
        for (id, count) in runs {
            self.committed_calls
                .entry(id.clone())
                .and_modify(|seen| *seen = (*seen).max(*count))
                .or_insert(*count);
        }
    }

    pub fn mark_streamed(&mut self, advances: &[(BlockId, usize)]) {
        for (id, bytes) in advances {
            self.streamed_text_bytes.insert(id.clone(), *bytes);
        }
    }

    pub fn measure(&mut self, items: &[Item<'_>], now: f64, width: u16) -> usize {
        let same_width = self.measured_width == width;
        if !same_width {
            self.measured.clear();
            self.measured_width = width;
        }
        self.offsets.clear();
        self.offsets.reserve(items.len());
        let mut rows = 0usize;
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                rows = rows.saturating_add(1);
            }
            self.offsets.push(rows);
            let key = item_cache_key(item);
            let folds = item_folds(item, self.folds);
            let len = if same_width
                && key != CacheKey::Live
                && let Some(entry) = self.measured.get(index)
                && entry.key == key
                && entry.folds == folds
                && entry.id == *item.id()
            {
                entry.lines_len
            } else {
                let len = self
                    .lines_with_key(item, (key, folds), now, width, false, true)
                    .len();
                let updated = MeasuredItem {
                    id: item.id().clone(),
                    key,
                    folds,
                    lines_len: len,
                };
                if let Some(slot) = self.measured.get_mut(index) {
                    *slot = updated;
                } else {
                    self.measured.push(updated);
                }
                len
            };
            rows = rows.saturating_add(len);
        }
        self.measured.truncate(items.len());
        if self.cache.len() > items.len() || self.markdown.frozen_len() > items.len() {
            let live: BTreeSet<&BlockId> = items.iter().map(Item::id).collect();
            self.cache.retain(|id, _| live.contains(id));
            self.markdown.retain(|id| live.contains(id));
        }
        rows
    }

    pub(crate) fn reflow_anchor(
        &mut self,
        width: u16,
        first: Option<usize>,
        total: usize,
    ) -> Option<HistoryAnchor> {
        if self
            .reading_anchor
            .as_ref()
            .is_some_and(|(row, _)| Some(*row) != first)
            || self.offsets.is_empty()
        {
            self.reading_anchor = None;
        }
        let first = first?;
        if self.measured_width == width {
            return None;
        }
        if let Some((_, anchor)) = self.reading_anchor.take() {
            return Some(anchor);
        }
        let body = self.offsets.last()? + self.measured.last()?.lines_len;
        let head = total.checked_sub(body)?;
        let Some(row) = first.checked_sub(head) else {
            return Some(HistoryAnchor::Banner(first));
        };
        let index = self
            .offsets
            .partition_point(|start| *start <= row)
            .checked_sub(1)?;
        let id = &self.measured[index].id;
        let cached = self.cache.get(id)?;
        let prefix = cached.lines.get(..row - self.offsets[index])?;
        Some(HistoryAnchor::Block(
            id.clone(),
            prefix.iter().map(history_chars).sum(),
        ))
    }

    pub(crate) fn anchor_row(&mut self, anchor: HistoryAnchor, head: usize) -> Option<usize> {
        let row = match &anchor {
            HistoryAnchor::Banner(row) => Some((*row).min(head.saturating_sub(1))),
            HistoryAnchor::Block(id, chars) => {
                let index = self.measured.iter().position(|item| item.id == *id)?;
                let lines = &self.cache.get(id)?.lines;
                let mut remaining = *chars;
                let row = lines
                    .iter()
                    .position(|line| {
                        let len = history_chars(line);
                        if remaining < len {
                            return true;
                        }
                        remaining -= len;
                        false
                    })
                    .unwrap_or(lines.len());
                Some(head + self.offsets[index] + row)
            }
        }?;
        self.reading_anchor = Some((row, anchor));
        Some(row)
    }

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

    pub fn rows(&self, items: &[Item<'_>], range: Range<usize>) -> Vec<Line<'static>> {
        let mut out = Vec::with_capacity(range.len());
        self.visit(items, range, |row| {
            out.push(row.map_or_else(Line::default, |(cached, index)| cached.lines[index].clone()));
        });
        out
    }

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
        &mut self,
        items: &[Item<'_>],
        range: Range<usize>,
        now: f64,
        width: u16,
        lines: &mut Vec<Line<'static>>,
        targets: &mut Vec<Option<Fold>>,
    ) {
        if !range.is_empty() && !items.is_empty() {
            let (start_idx, mut row) = if self.offsets.len() == items.len() {
                let idx = self
                    .offsets
                    .partition_point(|&start| start <= range.start)
                    .saturating_sub(1);
                (idx, self.offsets[idx])
            } else {
                (0, 0)
            };
            let mut to_highlight = Vec::new();
            for (offset, item) in items[start_idx..].iter().enumerate() {
                if row >= range.end {
                    break;
                }
                if offset > 0 {
                    row += 1;
                }
                let Some(cached) = self.cache.get(item.id()) else {
                    continue;
                };
                let end = row + cached.lines.len();
                if end > range.start && row < range.end && !cached.highlighted {
                    to_highlight.push(start_idx + offset);
                }
                row = end;
            }
            for idx in to_highlight {
                let len = self.lines_with(&items[idx], now, width, true, false).len();
                if self.measured_width == width
                    && let Some(entry) = self.measured.get_mut(idx)
                {
                    entry.lines_len = len;
                }
            }
        }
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

    fn lines(&mut self, item: &Item<'_>, now: f64, width: u16) -> &[Line<'static>] {
        self.lines_with(item, now, width, true, true)
    }

    fn lines_with(
        &mut self,
        item: &Item<'_>,
        now: f64,
        width: u16,
        visible: bool,
        count_wrap: bool,
    ) -> &[Line<'static>] {
        let stamp = (item_cache_key(item), item_folds(item, self.folds));
        self.lines_with_key(item, stamp, now, width, visible, count_wrap)
    }

    fn lines_with_key(
        &mut self,
        item: &Item<'_>,
        (key, folds): (CacheKey, u64),
        now: f64,
        width: u16,
        visible: bool,
        count_wrap: bool,
    ) -> &[Line<'static>] {
        let hit = key != CacheKey::Live
            && self.cache.get(item.id()).is_some_and(|cached| {
                cached.width == width
                    && cached.key == key
                    && cached.folds == folds
                    && (!visible || cached.highlighted || !item_has_fence(item))
            });
        if !hit {
            if count_wrap {
                self.wraps = self.wraps.saturating_add(1);
            }
            let needs_hl = item_has_fence(item);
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
                    BlockKind::Injection { .. } => self.render_injection(block, inner),
                    BlockKind::Skill { .. } => self.render_skill(block, inner),
                    _ => (self.render_block(block, now, inner, visible), Vec::new()),
                },
                Item::Subagent(block) => self.render_subagent(block, now, inner, visible),
            };
            let lines = indent(lines, GUTTER);
            self.cache.insert(
                item.id().clone(),
                Cached {
                    width,
                    key,
                    folds,
                    highlighted: !needs_hl || visible,
                    lines,
                    targets,
                },
            );
        }
        self.cache
            .get(item.id())
            .map_or(&[], |cached| cached.lines.as_slice())
    }

    pub fn plan_inline(
        &mut self,
        blocks: &[Arc<Block>],
        subagents: &[SubagentBlock],
        requests_pending: bool,
        now: f64,
        width: u16,
        tail_budget: usize,
    ) -> Plan {
        self.plan_with(
            blocks,
            subagents,
            requests_pending,
            now,
            width,
            Some(tail_budget),
        )
    }

    pub fn plan(
        &mut self,
        blocks: &[Arc<Block>],
        subagents: &[SubagentBlock],
        requests_pending: bool,
        now: f64,
        width: u16,
    ) -> Plan {
        self.plan_with(blocks, subagents, requests_pending, now, width, None)
    }

    fn plan_with(
        &mut self,
        blocks: &[Arc<Block>],
        subagents: &[SubagentBlock],
        requests_pending: bool,
        now: f64,
        width: u16,
        inline_tail_budget: Option<usize>,
    ) -> Plan {
        let items = sequence(blocks, subagents);
        let newest_run = items.iter().rposition(|item| {
            matches!(item, Item::Block(block) | Item::Spawner(block, _) if matches!(block.kind, BlockKind::ToolRun(_)))
        }).filter(|index| {
            !items[index + 1..].iter().any(|item| {
                matches!(item, Item::Subagent(_))
                    || matches!(item, Item::Block(block) if block.complete && matches!(block.kind, BlockKind::Text { .. } | BlockKind::User { .. }))
                    || (inline_tail_budget.is_some()
                        && matches!(item, Item::Block(block) if matches!(&block.kind, BlockKind::Text { text, .. } if !text.is_empty())))
            })
        });
        let newest_text = if inline_tail_budget.is_some() {
            None
        } else {
            blocks
                .iter()
                .rev()
                .find(|block| !matches!(block.kind, BlockKind::TaskNote { .. }))
                .filter(|block| matches!(block.kind, BlockKind::Text { .. }))
                .map(|block| &block.id)
        };
        let mut plan = Plan::default();
        let mut blocked = requests_pending;

        for (index, item) in items.iter().enumerate() {
            if self.committed.contains(item.id()) {
                if let Item::Block(block) | Item::Spawner(block, _) = item
                    && let BlockKind::ToolRun(run) = &block.kind
                    && let Some(&prev) = self.committed_calls.get(&block.id)
                    && prev < run.calls.len()
                {
                    let extra_calls: Vec<ToolCall> = match item {
                        Item::Spawner(_, ids) => run.calls[prev..]
                            .iter()
                            .filter(|call| !ids.contains(&call.id.as_str()))
                            .cloned()
                            .collect(),
                        _ => run.calls[prev..].to_vec(),
                    };
                    if extra_calls.is_empty() {
                        continue;
                    }
                    let tail_id = BlockId::new(
                        format!("{}:tail", block.id.message_id),
                        block.id.part_index.saturating_add(prev),
                    );
                    let live = extra_calls.iter().any(|call| {
                        matches!(call.status, ToolStatus::Streaming | ToolStatus::Running)
                    });
                    let settled = extra_calls.iter().all(|call| {
                        matches!(call.status, ToolStatus::Completed | ToolStatus::Error)
                    });
                    let tail_run = ToolRunBlock {
                        started: extra_calls
                            .iter()
                            .filter_map(|call| call.started)
                            .min_by(f64::total_cmp),
                        completed: if settled {
                            extra_calls
                                .iter()
                                .filter_map(|call| call.completed)
                                .max_by(f64::total_cmp)
                        } else {
                            None
                        },
                        calls: extra_calls,
                        live,
                        complete: settled && !live,
                    };
                    let inner = width.saturating_sub(GUTTER);
                    let tail_lines = indent(
                        self.render_tool_run(&tail_id, &tail_run, now, inner).0,
                        GUTTER,
                    );
                    let rendered = Rendered {
                        id: tail_id,
                        lines: tail_lines,
                    };
                    let eligible = !blocked && block.complete && newest_run != Some(index);
                    if eligible {
                        plan.commit_runs.push((block.id.clone(), run.calls.len()));
                        plan.commit.push(rendered);
                    } else {
                        blocked = true;
                        plan.tail.push(rendered);
                    }
                }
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
            if let Some(budget) = inline_tail_budget
                && let Item::Block(block) = item
                && let BlockKind::Text { text, .. } = &block.kind
            {
                self.plan_inline_text(
                    &mut plan,
                    block,
                    text,
                    width,
                    (!blocked).then_some(budget.max(1)),
                );
                blocked |= !block.complete;
                continue;
            }
            let lines = self.lines(item, now, width).to_vec();
            let rendered = Rendered {
                id: item.id().clone(),
                lines,
            };
            let eligible = !blocked
                && item.complete()
                && newest_run != Some(index)
                && newest_text != Some(item.id());
            if eligible {
                if let Item::Block(block) | Item::Spawner(block, _) = item
                    && let BlockKind::ToolRun(run) = &block.kind
                {
                    plan.commit_runs.push((block.id.clone(), run.calls.len()));
                }
                plan.commit.push(rendered);
            } else {
                blocked = true;
                plan.tail.push(rendered);
            }
        }
        plan
    }

    fn plan_inline_text(
        &mut self,
        plan: &mut Plan,
        block: &Block,
        text: &str,
        width: u16,
        budget: Option<usize>,
    ) {
        let clean;
        let source = if crate::sanitise::is_clean(text) {
            text
        } else {
            clean = crate::sanitise::sanitise(text);
            &clean
        };
        let start = self
            .streamed_text_bytes
            .get(&block.id)
            .copied()
            .unwrap_or(0);
        let mut rest = source.get(start..).unwrap_or_default();
        if budget.is_some() && block.complete {
            plan.commit.push(Rendered {
                id: block.id.clone(),
                lines: self.history_text(&block.id, rest, width),
            });
            return;
        }
        if budget.is_some() {
            let stable = crate::markdown::committed_boundary(rest);
            if stable > 0 {
                plan.stream_commit
                    .extend(self.history_text(&block.id, &rest[..stable], width));
                plan.stream_commit.push(Line::default());
                rest = &rest[stable..];
            }
        }
        let inner = width.saturating_sub(GUTTER + INDENT);
        let mut tail =
            self.markdown
                .render(&block.id, rest, block.complete, inner, self.theme, true);
        if let Some(budget) = budget
            && tail.len() > budget
            && literal_prose(rest)
        {
            let mut end = 0;
            for row in &tail[..tail.len() - budget.min(2)] {
                let remaining = rest[end..].trim_start_matches(char::is_whitespace);
                let Some(next) = remaining.strip_prefix(&row.to_string()) else {
                    break;
                };
                end = rest.len() - next.len();
            }
            let suffix = rest[end..].trim_start_matches(char::is_whitespace);
            if end > 0 && literal_prose(&rest[..end]) && literal_prose(suffix) {
                plan.stream_commit
                    .extend(self.history_text(&block.id, &rest[..end], width));
                rest = suffix;
                tail = self
                    .markdown
                    .render(&block.id, rest, false, inner, self.theme, true);
            }
        }
        let end = source.len() - rest.len();
        if end > start {
            plan.stream_advances.push((block.id.clone(), end));
        }
        if !rest.is_empty() {
            plan.tail.push(Rendered {
                id: block.id.clone(),
                lines: indent(tail, GUTTER + INDENT),
            });
        }
    }

    fn history_text(&mut self, id: &BlockId, text: &str, width: u16) -> Vec<Line<'static>> {
        if text.is_empty() {
            return Vec::new();
        }
        let inner = width.saturating_sub(GUTTER + INDENT);
        let inner = if literal_prose(text) {
            UNWRAPPED
        } else {
            inner
        };
        indent(
            self.markdown
                .render(id, text, true, inner, self.theme, true),
            GUTTER + INDENT,
        )
    }

    pub fn render_inline_history(
        &mut self,
        item: Item<'_>,
        now: f64,
        width: u16,
    ) -> Vec<Line<'static>> {
        if let Item::Block(block) = &item
            && let BlockKind::Text { text, .. } = &block.kind
        {
            self.history_text(&block.id, text, width)
        } else {
            self.render_item(item, now, width)
        }
    }

    pub fn render_item(&mut self, item: Item<'_>, now: f64, width: u16) -> Vec<Line<'static>> {
        self.lines(&item, now, width).to_vec()
    }

    pub fn reasoning_lines(
        &mut self,
        id: &BlockId,
        text: &str,
        complete: bool,
        width: u16,
    ) -> Vec<Line<'static>> {
        self.reasoning_lines_with(id, text, complete, width, true)
    }

    fn reasoning_lines_with(
        &mut self,
        id: &BlockId,
        text: &str,
        complete: bool,
        width: u16,
        visible: bool,
    ) -> Vec<Line<'static>> {
        tinted(
            self.markdown
                .render(id, text, complete, width, self.theme, visible),
            self.theme.reasoning_style(),
        )
    }

    fn render_block(
        &mut self,
        block: &Block,
        now: f64,
        width: u16,
        visible: bool,
    ) -> Vec<Line<'static>> {
        match &block.kind {
            BlockKind::User { text } => self.render_user(text, width),
            BlockKind::Text { text, .. } => indent(
                self.markdown.render(
                    &block.id,
                    text,
                    block.complete,
                    width.saturating_sub(INDENT),
                    self.theme,
                    visible,
                ),
                INDENT,
            ),
            BlockKind::Reasoning { text, .. } => indent(
                self.reasoning_lines_with(
                    &block.id,
                    text,
                    block.complete,
                    width.saturating_sub(INDENT).min(PROSE_WIDTH),
                    visible,
                ),
                INDENT,
            ),
            BlockKind::System { text } => indent(
                tinted(
                    self.markdown.render(
                        &block.id,
                        &self.theme.chrome_text(text),
                        block.complete,
                        width.saturating_sub(INDENT),
                        self.theme,
                        visible,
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
                let mark = format!("{} ", self.theme.cross());
                let lead = u16::try_from(crate::layout::measure(&mark)).unwrap_or(2);
                let available = width.min(PROSE_WIDTH).saturating_sub(lead).max(1);
                let hang = " ".repeat(usize::from(lead));
                wrap_text(&sanitise(text), available, style)
                    .into_iter()
                    .enumerate()
                    .map(|(index, mut line)| {
                        let prefix = if index == 0 {
                            Span::styled(mark.clone(), style)
                        } else {
                            Span::raw(hang.clone())
                        };
                        line.spans.insert(0, prefix);
                        line
                    })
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
                let running = *status == plasma_protocol::CompactionState::Running;
                let label = match status {
                    plasma_protocol::CompactionState::Running => "compaction running",
                    plasma_protocol::CompactionState::Completed => "compaction done",
                    plasma_protocol::CompactionState::Failed => "compaction failed",
                };
                let mut row = vec![Span::styled(
                    format!(
                        "{} ",
                        if running {
                            self.theme.spinner(now)
                        } else {
                            self.theme.bullet()
                        }
                    ),
                    self.theme.style(if running {
                        TextRole::Running
                    } else {
                        TextRole::Faint
                    }),
                )];
                if running {
                    row.extend(crate::agents::shimmer(label, now, self.theme));
                } else {
                    row.push(Span::styled(label, self.theme.style(TextRole::Faint)));
                }
                let mut lines = vec![clip_line(Line::from(row), width, self.theme)];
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
            BlockKind::Injection { .. } => self.render_injection(block, width).0,
            BlockKind::Skill { .. } => self.render_skill(block, width).0,
            BlockKind::TaskNote { .. } => self.render_task_note(block, width).0,
            BlockKind::McpFailed { server, reason } => {
                let mark = format!("{} ", self.theme.bullet());
                let lead = u16::try_from(crate::layout::measure(&mark)).unwrap_or(2);
                let hang = " ".repeat(usize::from(lead));
                let rows = wrap_spans(
                    &[
                        Span::styled(
                            format!("mcp {}: ", clean_line(server)),
                            self.theme.style(TextRole::Faint),
                        ),
                        Span::styled(
                            clean_line(&format!("failed to start: {reason}")),
                            self.theme.style(TextRole::Failed),
                        ),
                    ],
                    width.saturating_sub(lead).max(1),
                );
                rows.into_iter()
                    .enumerate()
                    .map(|(index, mut line)| {
                        let prefix = if index == 0 {
                            Span::styled(mark.clone(), self.theme.style(TextRole::Faint))
                        } else {
                            Span::raw(hang.clone())
                        };
                        line.spans.insert(0, prefix);
                        line
                    })
                    .collect()
            }
            BlockKind::Other { kind } => indent(
                vec![clip_line(
                    Line::from(Span::styled(
                        clean_line(kind),
                        self.theme.style(TextRole::Faint),
                    )),
                    width.saturating_sub(INDENT).max(1),
                    self.theme,
                )],
                INDENT,
            ),
        }
    }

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
            scrub(&clean_line(text)).replace('\u{b7}', theme.separator()),
            theme.style(TextRole::Dim),
        ));
        let mut lines = vec![clip_line(Line::from(head), width, theme)];
        if body.trim().is_empty() {
            return (lines, Vec::new());
        }
        if self.expand_all || self.open_items.contains(&block.id) {
            let mut rows = wrap_text(
                body,
                width.saturating_sub(INDENT),
                theme.style(TextRole::Faint),
            );
            cap_rows(&mut rows, EXPANDED_LINES, theme);
            lines.extend(
                indent(rows, INDENT)
                    .into_iter()
                    .map(|line| clip_line(line, width, theme)),
            );
        }
        let targets = vec![(0..lines.len(), Fold::Item(block.id.clone()))];
        (lines, targets)
    }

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
        if body.is_empty() || body.iter().all(blank) {
            return (lines, Vec::new());
        }
        if self.expand_all || self.open_items.contains(id) {
            lines.extend(body.into_iter().map(|line| {
                let mut spans = vec![bar.clone(), Span::raw(" ".repeat(usize::from(INDENT)))];
                spans.extend(line.spans);
                clip_line(Line::from(spans), width, theme)
            }));
        }
        let targets = vec![(0..lines.len(), Fold::Item(id.clone()))];
        (lines, targets)
    }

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
                format!("injected: {}", theme.chrome_text(&scrub(&clean_line(text)))),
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
                format!("skill({}) ", clean_line(name)),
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
        let lead = crate::layout::measure(&mark);
        let available = width
            .min(PROSE_WIDTH)
            .saturating_sub(u16::try_from(lead).unwrap_or(2))
            .max(1);
        let hang = " ".repeat(lead);
        wrap_text(text, available, self.theme.user_style())
            .into_iter()
            .enumerate()
            .map(|(index, mut line)| {
                let prefix = if index == 0 {
                    Span::styled(mark.clone(), self.theme.style(TextRole::Faint))
                } else {
                    Span::raw(hang.clone())
                };
                line.spans.insert(0, prefix);
                line
            })
            .collect()
    }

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
        let quiet = run.calls.iter().all(is_quiet);
        let grouped = self.compact && !run.calls.is_empty() && !run.calls.iter().any(is_user_shell);
        if grouped && !open {
            return self.render_summary(id, run, now, width);
        }
        if !open && !run.live && run.calls.len() > CALL_ROWS && homogeneous && quiet {
            let mut spans = vec![
                Span::styled(format!("{} ", theme.check()), theme.style(TextRole::Done)),
                Span::styled(
                    clean_line(&plural(
                        kinds.first().copied().unwrap_or("call"),
                        run.calls.len(),
                    )),
                    theme.style(TextRole::Primary),
                ),
            ];
            if let Some(elapsed) = run.duration().filter(|elapsed| *elapsed >= SHOWN_DURATION) {
                spans.push(Span::styled(
                    format!("  {}", duration(elapsed)),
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
            lines.extend(summary_line(run, true, width, theme));
            targets.push((0..lines.len(), fold()));
        }
        let always_show = |call: &ToolCall| running(call) || !is_quiet(call);
        let mut prev_multiline = false;
        for (index, call) in run.calls.iter().enumerate() {
            if index >= shown && !always_show(call) {
                continue;
            }
            let expanded = self.expand_all || self.open_calls.contains(&call.id);
            let call_lines = self.render_call(call, expanded, now, width, header);
            let is_multiline = call_lines.len() > 1;
            let after_group_header = header && index == 0;
            if !lines.is_empty() && !after_group_header && (prev_multiline || is_multiline) {
                lines.push(Line::default());
            }
            let start = lines.len();
            lines.extend(call_lines);
            targets.push((start..lines.len(), Fold::Call(call.id.clone())));
            prev_multiline = is_multiline;
        }
        let footer = if header || run.calls.len() <= CALL_ROWS || open {
            None
        } else {
            let hidden = run.calls[CALL_ROWS..]
                .iter()
                .filter(|call| !always_show(call));
            let count = hidden.clone().count();
            (count > 0).then(|| format!("  +{count} more  {}", clean_line(&kinds_text(hidden))))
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

    fn render_summary(
        &self,
        id: &BlockId,
        run: &ToolRunBlock,
        now: f64,
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let theme = self.theme;
        let mut lines: Vec<Line<'static>> =
            summary_line(run, false, width, theme).into_iter().collect();
        let has_summary = !lines.is_empty();
        let mut targets = if has_summary {
            vec![(0..lines.len(), Fold::Item(id.clone()))]
        } else {
            Vec::new()
        };
        for call in run.calls.iter().filter(|c| running(c)) {
            let start = lines.len();
            let expanded = self.expand_all || self.open_calls.contains(&call.id);
            lines.extend(self.render_call(call, expanded, now, width, has_summary));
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
        let compact =
            self.compact && !expanded && !pending && call.files.is_empty() && !is_user_shell(call);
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
                lines.extend(call_body(call, expanded, compact, width, self.theme));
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

    fn render_subagent(
        &mut self,
        block: &SubagentBlock<'_>,
        now: f64,
        width: u16,
        visible: bool,
    ) -> (Vec<Line<'static>>, Vec<(Range<usize>, Fold)>) {
        let lines = self.subagent_lines(block, now, width, visible);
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
        visible: bool,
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
        let glyph = match task.status {
            TaskStatus::Running => theme.spinner(now),
            TaskStatus::Completed => theme.check(),
            TaskStatus::Failed | TaskStatus::TimedOut | TaskStatus::Cancelled => theme.cross(),
            _ => theme.arrow(),
        };
        let separator = "  ";
        let mut header = vec![Span::styled(format!("{glyph} "), theme.style(tone))];
        let sub_name = clean_line(&block.name);
        if task.status == TaskStatus::Running {
            header.extend(crate::agents::shimmer(&sub_name, now, theme));
        } else {
            header.push(Span::styled(
                sub_name,
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            ));
        }
        if resumed {
            header.push(Span::styled(separator, theme.style(TextRole::Faint)));
            header.push(Span::styled("resumed", theme.style(TextRole::Dim)));
        }
        if !task.title.trim().is_empty() && block.name != task.title.trim() {
            header.push(Span::styled(separator, theme.style(TextRole::Faint)));
            header.push(Span::styled(
                clean_line(&task.title),
                theme.style(TextRole::Dim),
            ));
        }
        if resumed || task.status != TaskStatus::Completed {
            header.push(Span::styled(separator, theme.style(TextRole::Faint)));
            header.push(Span::styled(label, theme.style(tone)));
        }
        if resumed && let Some(error) = &task.error {
            header.push(Span::styled(
                format!("  {}", clean_line(error)),
                theme.style(TextRole::Dim),
            ));
        }
        if let Some(elapsed) = elapsed_between(task.time.started, end) {
            header.push(Span::styled(
                format!("  {}", duration(elapsed)),
                theme.style(TextRole::Faint),
            ));
        }
        let open = self.expand_all || self.open_items.contains(&block.id);
        let mut lines = vec![clip_line(Line::from(header), width, theme)];
        if !block.complete() {
            return lines;
        }
        let elbow = format!("  {} ", theme.elbow());
        let result = task
            .result
            .as_deref()
            .map(str::trim)
            .filter(|result| !result.is_empty());
        let error = task
            .error
            .as_deref()
            .map(str::trim)
            .filter(|err| !err.is_empty());
        let Some(result) = result else {
            if let Some(error) = error
                && !resumed
            {
                let lead = u16::try_from(crate::layout::measure(&elbow)).unwrap_or(4);
                let style = if matches!(task.status, TaskStatus::Failed | TaskStatus::TimedOut) {
                    theme.style(TextRole::Failed)
                } else {
                    theme.style(TextRole::Dim)
                };
                let wrapped = crate::layout::wrap_text(
                    &crate::sanitise::sanitise(error),
                    width.saturating_sub(lead).max(1),
                    style,
                );
                let limit = if open { wrapped.len() } else { 2 };
                let omitted = wrapped.len().saturating_sub(limit);
                for (idx, mut line) in wrapped.into_iter().take(limit).enumerate() {
                    let prefix = if idx == 0 {
                        Span::styled(elbow.clone(), theme.style(TextRole::Faint))
                    } else {
                        Span::raw(" ".repeat(usize::from(lead)))
                    };
                    line.spans.insert(0, prefix);
                    lines.push(clip_line(line, width, theme));
                }
                if omitted > 0 {
                    let pad = lead.saturating_sub(INDENT);
                    lines.extend(indent(
                        vec![diff::omitted(omitted, width.saturating_sub(pad), theme)],
                        pad,
                    ));
                }
            } else if task.status == TaskStatus::Completed && !resumed {
                lines.push(clip_line(
                    Line::from(vec![
                        Span::styled(elbow, theme.style(TextRole::Faint)),
                        Span::styled("returned to parent", theme.style(TextRole::Faint)),
                    ]),
                    width,
                    theme,
                ));
            }
            return lines;
        };
        let lead = u16::try_from(crate::layout::measure(&elbow)).unwrap_or(4);
        let rendered: Vec<_> = tinted(
            self.markdown.render_full_width(
                &block.id,
                result,
                width.saturating_sub(lead),
                theme,
                visible,
            ),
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
            lines.push(clip_line(Line::from(spans), width, theme));
        }
        if omitted > 0 {
            let pad = lead.saturating_sub(INDENT);
            lines.extend(indent(
                vec![diff::omitted(omitted, width.saturating_sub(pad), theme)],
                pad,
            ));
        }
        lines
    }
}

const GUTTER: u16 = 1;
const INDENT: u16 = 2;

const CALL_LINES: usize = 3;
const CALL_ROWS: usize = 5;
const OUTPUT_LINES: usize = 3;
const DIFF_LINES: usize = 8;
const EXPANDED_LINES: usize = 200;
const SHOWN_DURATION: f64 = 100.0;

fn cap_rows(rows: &mut Vec<Line<'static>>, limit: usize, theme: Theme) -> bool {
    let Some(more) = rows.len().checked_sub(limit).filter(|n| *n > 0) else {
        return false;
    };
    rows.truncate(limit);
    rows.push(Line::from(Span::styled(
        format!("+{more} more row{}", if more == 1 { "" } else { "s" }),
        theme.style(TextRole::Faint),
    )));
    true
}

fn literal_prose(text: &str) -> bool {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    Parser::new_ext(text, Options::all())
        .into_offset_iter()
        .all(|(event, range)| match event {
            Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) | Event::SoftBreak => true,
            Event::Text(content) => content.as_ref() == &text[range],
            _ => false,
        })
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
    let queued = pending && call.queued;
    let shell = is_shell(&call.name);
    let (glyph, tone) = match call.status {
        ToolStatus::Error => (theme.cross(), TextRole::Failed),
        ToolStatus::Completed if exit.is_some() => (theme.cross(), TextRole::Failed),
        ToolStatus::Completed => (theme.check(), TextRole::Done),
        ToolStatus::Running | ToolStatus::Streaming if queued => {
            (theme.dotted(), TextRole::Waiting)
        }
        ToolStatus::Running | ToolStatus::Streaming => (theme.spinner(now), TextRole::Running),
    };
    let mut spans = vec![Span::styled(format!("{glyph} "), theme.style(tone))];
    if queued {
        spans.push(Span::styled(
            clean_line(&pending_tool_label(&call.name, theme)),
            theme.style(TextRole::Waiting),
        ));
    } else if pending {
        let label = clean_line(&pending_tool_label(&call.name, theme));
        spans.extend(crate::agents::shimmer(&label, now, theme));
    } else {
        spans.push(Span::styled(
            clean_line(&tool_label(&call.name, theme)),
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        ));
    }
    let detail_start = spans.len();
    let mut extra_cmd_lines: Vec<String> = Vec::new();
    if let Some(detail) = call
        .detail
        .as_ref()
        .filter(|_| !(call.name.starts_with("mcp__") && (pending || expanded)))
    {
        spans.push(Span::raw(" "));
        if shell && !plasma_tui_core::transcript::is_shell_wait_detail(detail) {
            spans.push(Span::styled(
                "$ ",
                theme
                    .style(TextRole::CommandPrompt)
                    .add_modifier(Modifier::BOLD),
            ));
            let clean_cmd = |line: &str| {
                let s = crate::layout::expand_tabs(&sanitise(line));
                if expanded { s } else { scrub(&s) }
            };
            if compact {
                spans.push(Span::styled(
                    clean_cmd(&first_line(detail)),
                    theme.style(TextRole::Code),
                ));
            } else {
                let mut logical = detail.trim_end_matches(['\n', '\r']).lines();
                let head = logical.next().unwrap_or("");
                spans.push(Span::styled(clean_cmd(head), theme.style(TextRole::Code)));
                extra_cmd_lines = logical.map(clean_cmd).collect();
            }
        } else {
            let line = if expanded {
                clean_line(&first_line(detail))
            } else {
                scrub(&clean_line(&first_line(detail)))
            };
            spans.push(Span::styled(
                theme.chrome_text(&line).into_owned(),
                theme.style(TextRole::Dim),
            ));
        }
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
    if pending {
        if let Some(elapsed) = elapsed_between(call.started, Some(now)) {
            spans.push(Span::styled(
                format!("  {}", duration(elapsed)),
                theme.style(TextRole::Faint),
            ));
        }
    } else if let Some(elapsed) =
        elapsed_between(call.started, call.completed).filter(|ms| *ms >= SHOWN_DURATION)
    {
        spans.push(Span::styled(
            format!("  {}", duration(elapsed)),
            theme.style(TextRole::Faint),
        ));
    }
    let result_start = spans.len();
    if queued {
        let tag = match call
            .queue_reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
        {
            Some(reason) => format!(
                "queued {} {}",
                theme.separator(),
                theme.chrome_text(&scrub(&clean_line(reason)))
            ),
            None => "queued for resources".to_string(),
        };
        spans.push(Span::styled(
            format!("  {tag}"),
            theme.style(TextRole::Waiting),
        ));
    }
    if !pending && let Some(code) = exit {
        spans.push(Span::styled(
            format!("  exit {}", clean_line(code)),
            theme.style(TextRole::Failed),
        ));
    }
    if !pending {
        for (tag, role) in fact_tags(call) {
            spans.push(Span::styled(format!("  {tag}"), theme.style(role)));
        }
    }
    if compact {
        let detail = body.split_off(detail_start);
        let facts: Vec<_> = spans.drain(result_start..).collect();
        let trailing = spans;
        body.extend(facts);
        body.extend(detail);
        if !trailing.is_empty() {
            let candidate: Vec<_> = body.iter().chain(&trailing).cloned().collect();
            if crate::layout::measured(&Line::from(candidate)) <= usize::from(width) {
                body.extend(trailing);
            }
        }
        return vec![clip_line(Line::from(body), width, theme)];
    }
    let glyph = body.remove(0);
    let wrap_width = width.saturating_sub(2).max(1);
    let mut rows = wrap_spans(&body, wrap_width);
    for extra in extra_cmd_lines {
        let mut wrapped = wrap_spans(
            &[Span::styled(extra, theme.style(TextRole::Code))],
            wrap_width,
        );
        if wrapped.is_empty() {
            wrapped.push(Line::default());
        }
        rows.extend(wrapped);
    }
    let row_cap = if shell { EXPANDED_LINES } else { CALL_LINES };
    if !expanded && rows.len() > row_cap {
        rows.truncate(row_cap);
        if let Some(last) = rows.last_mut() {
            let marker = theme.overflow();
            let marker_w = crate::layout::measure(marker);
            let limit = usize::from(wrap_width);
            if crate::layout::measured(last) + marker_w > limit {
                let mut padded = std::mem::take(&mut last.spans);
                padded.push(Span::raw(" ".repeat(marker_w)));
                *last = clip_line(Line::from(padded), wrap_width, theme);
            } else {
                last.spans.push(Span::styled(
                    marker.to_string(),
                    theme.style(TextRole::Faint),
                ));
            }
        }
    }
    let count = rows.len();
    let mut rendered: Vec<Line<'static>> = Vec::with_capacity(count + 1);
    for (index, row) in rows.into_iter().enumerate() {
        let lead = if index == 0 {
            glyph.clone()
        } else {
            Span::raw("  ")
        };
        let mut out = vec![lead];
        out.extend(row.spans);
        if index + 1 == count && !spans.is_empty() {
            let line_w: usize = out
                .iter()
                .map(|s| crate::layout::measure(s.content.as_ref()))
                .sum();
            let suffix_w: usize = spans
                .iter()
                .map(|s| crate::layout::measure(s.content.as_ref()))
                .sum();
            if line_w + suffix_w <= usize::from(width) {
                out.extend(spans.iter().cloned());
                rendered.push(clip_line(Line::from(out), width, theme));
            } else {
                rendered.push(clip_line(Line::from(out), width, theme));
                let mut meta = vec![Span::raw("  ")];
                for (i, mut span) in spans.iter().cloned().enumerate() {
                    if i == 0 {
                        span.content = span.content.trim_start().to_string().into();
                    }
                    if !span.content.is_empty() {
                        meta.push(span);
                    }
                }
                rendered.push(clip_line(Line::from(meta), width, theme));
            }
        } else {
            rendered.push(clip_line(Line::from(out), width, theme));
        }
    }
    rendered
}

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
        let label = if facts.queued == Some(true) {
            "queued in background"
        } else {
            "started in background"
        };
        tags.push((label.to_string(), TextRole::Waiting));
    }
    tags
}

fn is_shell(name: &str) -> bool {
    matches!(name, "shell" | "bash")
}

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

fn call_body(
    call: &ToolCall,
    expanded: bool,
    compact: bool,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if let Some(error) = &call.error {
        if !expanded {
            return vec![clip_line(
                Line::from(Span::styled(
                    format!("  {}", scrub(&clean_line(&first_line(error)))),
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
                            format!("  {}", clean_line(&file.file)),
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
                lines.extend(diff::render(patch, !expanded, limit, width, theme));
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
    if expanded
        && call.name.starts_with("mcp__")
        && let Some(detail) = &call.detail
    {
        let pretty = serde_json::from_str::<serde_json::Value>(detail)
            .ok()
            .and_then(|value| serde_json::to_string_pretty(&value).ok())
            .unwrap_or_else(|| detail.clone());
        lines.extend(indent(
            wrap_text(
                &sanitise(&pretty),
                width.saturating_sub(INDENT),
                theme.style(TextRole::Dim),
            ),
            INDENT,
        ));
    }
    let launched =
        is_shell(&call.name) && call.facts.task_id.is_some() && call.facts.exit.is_none();
    if !expanded
        && (launched
            || (!shows_output(&call.name) && call.status != ToolStatus::Error)
            || !blocked_resumes(call).is_empty())
    {
        return lines;
    }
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
        let text = format!(
            "{}+{hidden} more line{}",
            " ".repeat(usize::from(HANG)),
            if hidden == 1 { "" } else { "s" }
        );
        lines.push(clip_line(
            Line::from(Span::styled(text, theme.style(TextRole::Faint))),
            width,
            theme,
        ));
    }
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

const HANG: u16 = 4;

fn exit_code(output: &str) -> (&str, Option<&str>) {
    let trimmed = output.trim_end();
    let (body, last) = trimmed.rsplit_once('\n').unwrap_or(("", trimmed));
    match last.strip_prefix("Exit code: ") {
        Some(code) => (body, Some(code.trim())),
        None => (output, None),
    }
}

fn shows_output(name: &str) -> bool {
    !matches!(
        name,
        "read"
            | "write"
            | "edit"
            | "patch"
            | "agent"
            | "subagent"
            | "task"
            | "question"
            | "skill"
            | "todo"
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

fn is_failed(call: &ToolCall) -> bool {
    call.status == ToolStatus::Error || call.error.is_some() || call_exit(call).is_some()
}

fn is_user_shell(call: &ToolCall) -> bool {
    is_shell(&call.name) && call.id.starts_with("shell_")
}

fn item_cache_key(item: &Item<'_>) -> CacheKey {
    match item {
        Item::Block(block) | Item::Spawner(block, _) => match &block.kind {
            BlockKind::ToolRun(run) if run.live => CacheKey::Live,
            BlockKind::Compaction {
                status: plasma_protocol::CompactionState::Running,
                ..
            } => CacheKey::Live,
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
    }
}

fn item_folds(item: &Item<'_>, current: u64) -> u64 {
    let foldable = match item {
        Item::Block(block) => {
            matches!(
                block.kind,
                BlockKind::ToolRun(_)
                    | BlockKind::TaskNote { .. }
                    | BlockKind::Injection { .. }
                    | BlockKind::Skill { .. }
            )
        }
        Item::Spawner(..) | Item::Subagent(_) => true,
    };
    if foldable { current } else { 0 }
}

fn item_has_fence(item: &Item<'_>) -> bool {
    let has = |text: &str| text.contains("```") || text.contains("~~~");
    match item {
        Item::Block(block) | Item::Spawner(block, _) => match &block.kind {
            BlockKind::Text { text, .. }
            | BlockKind::Reasoning { text, .. }
            | BlockKind::System { text } => has(text),
            _ => false,
        },
        Item::Subagent(block) => block.task.result.as_deref().is_some_and(has),
    }
}

fn is_quiet(call: &ToolCall) -> bool {
    call.files.is_empty() && !is_failed(call) && !is_user_shell(call)
}

fn summary_line(run: &ToolRunBlock, open: bool, width: u16, theme: Theme) -> Option<Line<'static>> {
    let done: Vec<ToolCall> = run.calls.iter().filter(|c| !running(c)).cloned().collect();
    if done.is_empty() {
        return None;
    }
    let failed = done.iter().filter(|c| is_failed(c)).count();
    let (glyph, tone) = if failed > 0 {
        (theme.cross(), TextRole::Failed)
    } else {
        (theme.check(), TextRole::Done)
    };
    let prefix = Span::styled(format!("{glyph} "), theme.style(tone));
    let did = Span::styled(clean_line(&did_text(&done)), theme.style(TextRole::Primary));

    let (added, removed) = done
        .iter()
        .flat_map(|call| &call.files)
        .fold((0, 0), |(a, r), f| (a + f.additions, r + f.deletions));
    let diff_spans = (added > 0 || removed > 0).then(|| {
        [
            Span::styled(format!(" +{added}"), theme.style(TextRole::DiffAdded)),
            Span::styled(
                format!(" {}{removed}", theme.minus()),
                theme.style(TextRole::DiffRemoved),
            ),
        ]
    });
    let failed_span = (failed > 0)
        .then(|| Span::styled(format!("  {failed} failed"), theme.style(TextRole::Failed)));
    let elapsed_span = run
        .duration()
        .filter(|e| *e >= SHOWN_DURATION && !run.live)
        .map(|elapsed| {
            Span::styled(
                format!("  {}", duration(elapsed)),
                theme.style(TextRole::Faint),
            )
        });
    let chevron = Span::styled(
        format!("  {}", theme.chevron(open)),
        theme.style(TextRole::Faint),
    );

    let mut full = vec![prefix.clone(), did.clone()];
    if let Some(ref diff) = diff_spans {
        full.extend(diff.iter().cloned());
    }
    if let Some(ref failed) = failed_span {
        full.push(failed.clone());
    }
    if let Some(ref elapsed) = elapsed_span {
        full.push(elapsed.clone());
    }
    full.push(chevron.clone());
    let limit = usize::from(width.max(1));
    let full_line = Line::from(full);
    if crate::layout::measured(&full_line) <= limit {
        return Some(full_line);
    }

    let span_w = |span: &Span<'static>| crate::layout::measure(span.content.as_ref());
    let chevron_w = span_w(&chevron);
    if limit <= chevron_w {
        let bare = Span::styled(theme.chevron(open), theme.style(TextRole::Faint));
        return Some(clip_line(Line::from(vec![bare]), width, theme));
    }

    let head_limit = limit.saturating_sub(chevron_w);
    let prefix_w = span_w(&prefix);
    let diff_w = diff_spans
        .as_ref()
        .map_or(0, |diff| span_w(&diff[0]) + span_w(&diff[1]));
    let failed_w = failed_span.as_ref().map_or(0, span_w);
    let elapsed_w = elapsed_span.as_ref().map_or(0, span_w);

    let min_head = prefix_w + crate::layout::grapheme_width(theme.overflow());
    let mut show_failed = failed_span.is_some();
    let mut show_diff = diff_spans.is_some();
    let mut show_elapsed = elapsed_span.is_some();
    let suffix_w = |sf: bool, sd: bool, se: bool| {
        (if sf { failed_w } else { 0 })
            + (if sd { diff_w } else { 0 })
            + (if se { elapsed_w } else { 0 })
    };
    if min_head + suffix_w(show_failed, show_diff, show_elapsed) > head_limit {
        show_elapsed = false;
    }
    if min_head + suffix_w(show_failed, show_diff, show_elapsed) > head_limit {
        show_diff = false;
    }
    if min_head + suffix_w(show_failed, show_diff, show_elapsed) > head_limit {
        show_failed = false;
    }

    let used_suffix_w = suffix_w(show_failed, show_diff, show_elapsed);
    let did_room = head_limit.saturating_sub(used_suffix_w).max(1);
    let mut clipped = clip_line(
        Line::from(vec![prefix, did]),
        u16::try_from(did_room).unwrap_or(u16::MAX),
        theme,
    );
    if show_diff && let Some(diff) = diff_spans {
        clipped.spans.extend(diff);
    }
    if show_failed && let Some(failed) = failed_span {
        clipped.spans.push(failed);
    }
    if show_elapsed && let Some(elapsed) = elapsed_span {
        clipped.spans.push(elapsed);
    }
    clipped.spans.push(chevron);
    Some(clip_line(clipped, width, theme))
}

fn did_text(calls: &[ToolCall]) -> String {
    let mut done: Vec<(String, usize)> = Vec::new();
    for call in calls {
        let key = match call.name.strip_prefix("mcp__") {
            Some(rest) => format!("mcp:{}", rest.split("__").next().unwrap_or(rest)),
            None if call.name == "skill" => match call.detail.as_deref().map(str::trim) {
                Some(name) if !name.is_empty() => format!("skill:{name}"),
                _ => "skill".to_string(),
            },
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
                if let Some(skill) = other.strip_prefix("skill:") {
                    format!("called skill({skill})")
                } else {
                    let name = other.strip_prefix("mcp:").unwrap_or(other);
                    match n {
                        1 => format!("called {name}"),
                        _ => format!("called {name} {n} times"),
                    }
                }
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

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

fn clean_line(input: &str) -> String {
    one_line(input).replace('\t', " ")
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_string()
}

pub fn omitted_line(text: &str, width: u16, theme: Theme) -> Line<'static> {
    clip_line(
        Line::from(vec![
            Span::raw(" ".repeat(usize::from(GUTTER))),
            Span::styled(
                sanitise(text).replace('\t', " "),
                theme.style(TextRole::Faint),
            ),
        ]),
        width,
        theme,
    )
}

pub fn is_empty(rendered: &Rendered) -> bool {
    rendered.lines.iter().all(blank)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_call(id: &str, name: &str, status: ToolStatus) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            part_index: 0,
            status,
            executed: true,
            queued: false,
            queue_reason: None,
            started: Some(1_000.0),
            completed: Some(1_200.0),
            detail: Some("cmd".into()),
            files: Vec::new(),
            output: None,
            error: None,
            facts: Default::default(),
        }
    }

    #[test]
    fn summary_line_counts_non_zero_exit_and_error_calls_as_failed() {
        let mut exited = sample_call("c1", "shell", ToolStatus::Completed);
        exited.facts.exit = Some(2);
        let mut legacy_exited = sample_call("c2", "shell", ToolStatus::Completed);
        legacy_exited.output = Some("boom\nExit code: 7".into());
        let errored = sample_call("c3", "read", ToolStatus::Error);
        let ok = sample_call("c4", "read", ToolStatus::Completed);

        assert!(is_failed(&exited));
        assert!(is_failed(&legacy_exited));
        assert!(is_failed(&errored));
        assert!(!is_failed(&ok));
        assert!(!is_quiet(&exited));
        assert!(!is_quiet(&legacy_exited));
        assert!(!is_quiet(&errored));
        assert!(is_quiet(&ok));

        let mut user_shell = sample_call("shell_1", "shell", ToolStatus::Completed);
        user_shell.facts.exit = Some(0);
        assert!(!is_failed(&user_shell));
        assert!(!is_quiet(&user_shell));

        let run = ToolRunBlock {
            calls: vec![exited, legacy_exited, errored, ok],
            live: false,
            complete: true,
            started: Some(1_000.0),
            completed: Some(1_200.0),
        };
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let line = summary_line(&run, false, 120, theme);
        let text = line
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .unwrap_or_default();
        assert!(text.starts_with(theme.cross()), "{text:?}");
        assert!(text.contains("3 failed"), "{text:?}");
        assert!(text.ends_with(theme.chevron(false)), "{text:?}");
    }

    #[test]
    fn summary_line_preserves_chevron_and_suffixes_at_narrow_width() -> Result<(), &'static str> {
        let mut c1 = sample_call("c1", "shell", ToolStatus::Completed);
        c1.facts.exit = Some(2);
        let mut c2 = sample_call("c2", "read", ToolStatus::Completed);
        c2.output = Some("boom\nExit code: 7".into());
        let c3 = sample_call("c3", "mcp__docs__get", ToolStatus::Error);
        let c4 = sample_call("c4", "grep", ToolStatus::Completed);

        let run = ToolRunBlock {
            calls: vec![c1, c2, c3, c4],
            live: false,
            complete: true,
            started: Some(1_000.0),
            completed: Some(2_200.0),
        };

        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(ColorTier::TrueColor, glyphs);
            for open in [false, true] {
                let line = summary_line(&run, open, 39, theme).ok_or("expected summary line")?;
                assert!(crate::layout::measured(&line) <= 39, "{line:?}");
                let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
                assert!(text.starts_with(&format!("{} ", theme.cross())), "{text:?}");
                assert!(text.contains("3 failed"), "{text:?}");
                assert!(text.contains("1.2s"), "{text:?}");
                assert!(text.contains(theme.overflow()), "{text:?}");
                assert!(
                    text.ends_with(&format!("  {}", theme.chevron(open))),
                    "{text:?}"
                );

                let narrow =
                    summary_line(&run, open, 10, theme).ok_or("expected width-10 summary")?;
                assert!(crate::layout::measured(&narrow) <= 10, "{narrow:?}");
                let narrow_text: String = narrow.spans.iter().map(|s| s.content.as_ref()).collect();
                assert!(
                    narrow_text.ends_with(&format!("  {}", theme.chevron(open))),
                    "{narrow_text:?}"
                );

                let tiny = summary_line(&run, open, 3, theme).ok_or("expected width-3 summary")?;
                assert!(crate::layout::measured(&tiny) <= 3, "{tiny:?}");
            }

            let mut r1 = sample_call("r1", "shell", ToolStatus::Completed);
            r1.completed = Some(1_100.0);
            let mut r2 = sample_call("r2", "read", ToolStatus::Completed);
            r2.completed = Some(1_200.0);
            let mut r3 = sample_call("r3", "mcp__docs__get", ToolStatus::Completed);
            r3.completed = Some(1_300.0);
            let mut r4 = sample_call("r4", "shell", ToolStatus::Running);
            r4.started = Some(1_400.0);
            let live_block = plasma_tui_core::Block {
                id: plasma_tui_core::BlockId::new("tr_live", 0),
                kind: plasma_tui_core::BlockKind::ToolRun(ToolRunBlock {
                    calls: vec![r1, r2, r3, r4],
                    live: true,
                    complete: false,
                    started: Some(1_000.0),
                    completed: None,
                }),
                complete: false,
                version: 1,
            };
            let mut renderer = Renderer::new(theme);
            renderer.set_compact(true);
            let now = 1_795_000_000_000.0;
            let lines = renderer.render_item(crate::transcript::Item::Block(&live_block), now, 40);
            assert_eq!(lines.len(), 2, "{lines:?}");
            let row0: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
            let row1: String = lines[1].spans.iter().map(|s| s.content.as_ref()).collect();
            assert!(crate::layout::measured(&lines[0]) <= 40, "{row0:?}");
            assert!(crate::layout::measured(&lines[1]) <= 40, "{row1:?}");
            assert!(
                row0.ends_with(&format!("  {}", theme.chevron(false))),
                "{row0:?}"
            );
            assert!(
                row1.starts_with(&format!("   {} ", theme.spinner(now))),
                "{row1:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn error_call_without_error_message_shows_output_on_non_output_tool() {
        let mut call = sample_call("c_read_err", "read", ToolStatus::Error);
        call.detail = Some("missing.txt".into());
        call.output = Some("READ_OUTPUT_ERROR_DETAIL".into());
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let lines = call_body(&call, false, true, 80, theme);
        let text: String = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("READ_OUTPUT_ERROR_DETAIL"), "{text:?}");
    }
}
