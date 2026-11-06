//! The transcript renderer and the commit policy.
//!
//! Only finished blocks with no pending interactive affordance are committed to
//! native scrollback. The open turn, the newest tool run and every pending
//! request stay in the viewport. Committed rows are never repainted; the run
//! detail overlay reads the block's source instead.
//!
//! Assistant prose and reasoning keep a one-column left margin; user prompts,
//! tool rows and subagent headers start at column zero. A subagent is one
//! compact block: its header, and once it finishes, a bounded preview of the
//! result it returned. The child's narration stays in the child session.

use crate::diff;
use crate::layout::{blank, clip_line, duration, wrap_spans, wrap_text};
use crate::markdown::Markdown;
use crate::sanitise::one_line;
use crate::sanitise::sanitise;
use crate::theme::{Role, TextRole, Theme};
use plasma_protocol::{TaskInfo, TaskStatus};
use plasma_tui_core::{
    AppState, AssistantPart, Block, BlockId, BlockKind, MessageKind, ToolCall, ToolInput, ToolPart,
    ToolRunBlock, ToolStatus,
};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::{BTreeSet, HashMap};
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

/// One inline subagent block.
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentBlock {
    pub id: BlockId,
    pub session_id: Option<String>,
    pub agent: Option<String>,
    pub title: String,
    pub status: TaskStatus,
    /// When the task was created: the spawning tool call started before it.
    pub spawned: f64,
    pub started: f64,
    pub completed: Option<f64>,
    /// The answer the child returned to the parent.
    pub result: Option<String>,
    pub complete: bool,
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
    for task in state
        .workflow
        .tasks()
        .filter(|task| task.parent_id == active)
    {
        let Some(session_id) = &task.session_id else {
            continue;
        };
        let usage = state.workflow.usage(session_id);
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
    let blocks = subagents(state);
    blocks
        .iter()
        .rev()
        .find(|block| block.status == TaskStatus::Waiting)
        .or_else(|| blocks.iter().rev().find(|block| block.session_id.is_some()))
        .and_then(|block| block.session_id.clone())
        .or_else(|| {
            children(state)
                .first()
                .map(|child| child.session_id.clone())
        })
}

/// Project the active session's tasks into inline subagent blocks.
pub fn subagents(state: &AppState) -> Vec<SubagentBlock> {
    let Some(active) = state.active_session() else {
        return Vec::new();
    };
    let mut tasks: Vec<&TaskInfo> = state
        .workflow
        .tasks()
        .filter(|task| task.parent_id == active)
        .collect();
    tasks.sort_by(|left, right| {
        left.time
            .created
            .total_cmp(&right.time.created)
            .then_with(|| left.id.cmp(&right.id))
    });
    tasks
        .into_iter()
        .map(|task| SubagentBlock {
            id: BlockId::new(format!("subagent:{}", task.id), 0),
            session_id: task.session_id.clone(),
            agent: task.agent.clone(),
            title: task.title.clone(),
            status: task.status,
            spawned: task.time.created,
            started: task.time.started.unwrap_or(task.time.created),
            completed: task.time.completed,
            result: task.result.clone(),
            complete: matches!(
                task.status,
                TaskStatus::Completed
                    | TaskStatus::Failed
                    | TaskStatus::Cancelled
                    | TaskStatus::TimedOut
            ),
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
const SPAWNING_TOOLS: &[&str] = &["agent", "subagent", "session_resume"];

/// One unit of the transcript in reading order.
#[derive(Debug, Clone, Copy)]
pub enum Item<'a> {
    Block(&'a Block),
    /// A tool run whose subagent calls are drawn by the subagent blocks that
    /// follow it; only its other calls render.
    Spawner(&'a Block),
    Subagent(&'a SubagentBlock),
}

impl Item<'_> {
    pub fn id(&self) -> &BlockId {
        match self {
            Item::Block(block) | Item::Spawner(block) => &block.id,
            Item::Subagent(block) => &block.id,
        }
    }

    pub fn complete(&self) -> bool {
        match self {
            Item::Block(block) | Item::Spawner(block) => block.complete,
            Item::Subagent(block) => block.complete,
        }
    }
}

/// The session's blocks with each subagent placed right after the tool run
/// that spawned it, so a re-emit keeps the original order. The spawning run is
/// the newest `subagent` or `session_resume` run that started before the task;
/// failing that, the newest tool run that did. A subagent with neither, such
/// as one spawned before the retained window, follows the last block.
///
/// Each subagent is one block: the spawning calls of a run that anchors a
/// subagent are left out, and a run of nothing else is left out whole.
pub fn sequence<'a>(blocks: &'a [Arc<Block>], subagents: &'a [SubagentBlock]) -> Vec<Item<'a>> {
    let mut anchored: Vec<Vec<&SubagentBlock>> = vec![Vec::new(); blocks.len()];
    let mut trailing = Vec::new();
    for subagent in subagents {
        match anchor(blocks, subagent) {
            Some(index) => anchored[index].push(subagent),
            None => trailing.push(subagent),
        }
    }
    let mut items = Vec::with_capacity(blocks.len() + subagents.len());
    for (block, children) in blocks.iter().zip(anchored) {
        let spawns = match &block.kind {
            BlockKind::ToolRun(run) if !children.is_empty() => {
                let spawning = run.calls.iter().filter(|call| spawning(call)).count();
                Some((spawning, run.calls.len()))
            }
            _ => None,
        };
        match spawns {
            Some((spawning, total)) if spawning == total => {}
            Some((spawning, _)) if spawning > 0 => items.push(Item::Spawner(block)),
            _ => items.push(Item::Block(block)),
        }
        items.extend(
            children
                .into_iter()
                .filter(|child| child.complete)
                .map(Item::Subagent),
        );
    }
    items.extend(
        trailing
            .into_iter()
            .filter(|child| child.complete)
            .map(Item::Subagent),
    );
    items
}

fn spawning(call: &ToolCall) -> bool {
    SPAWNING_TOOLS.contains(&call.name.as_str())
}

fn anchor(blocks: &[Arc<Block>], subagent: &SubagentBlock) -> Option<usize> {
    let started_before = |block: &Block, spawning: bool| {
        let BlockKind::ToolRun(run) = &block.kind else {
            return false;
        };
        run.calls.iter().any(|call| {
            (!spawning || SPAWNING_TOOLS.contains(&call.name.as_str()))
                && call
                    .started
                    .is_some_and(|started| started <= subagent.spawned)
        })
    };
    blocks
        .iter()
        .rposition(|block| started_before(block, true))
        .or_else(|| {
            blocks
                .iter()
                .rposition(|block| started_before(block, false))
        })
}

/// What a cached rendering was made from. A rendering is reused only for the
/// same width and the same key.
#[derive(Debug, Clone, PartialEq)]
enum CacheKey {
    /// A block at one message revision.
    Block(u64),
    /// A tool run at one revision drawn without its subagent calls.
    Spawner(u64),
    /// A finished subagent, by a fingerprint of what its rows show: it is
    /// projected from tasks and carries no revision of its own, and a
    /// finished task's text does not change.
    Subagent {
        status: TaskStatus,
        started: u64,
        completed: Option<u64>,
        title: usize,
        agent: usize,
        result: usize,
    },
    /// Output that moves with the clock, such as a live tool run.
    Live,
}

#[derive(Debug)]
struct Cached {
    width: u16,
    key: CacheKey,
    lines: Vec<Line<'static>>,
}

/// The transcript renderer, its committed set and the wrapped rows of every
/// item it rendered.
pub struct Renderer {
    theme: Theme,
    markdown: Markdown,
    committed: BTreeSet<BlockId>,
    cache: HashMap<BlockId, Cached>,
    /// The wrapped rows of each streaming reasoning block up to its last
    /// newline: an append never changes them.
    reasoning: HashMap<BlockId, FrozenText>,
    wraps: u64,
}

/// Wrapped rows for the stable prefix of a streaming text.
struct FrozenText {
    width: u16,
    /// The source up to and including its last newline.
    source: String,
    /// The rows of every logical line before that newline.
    lines: Vec<Line<'static>>,
}

impl Renderer {
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            markdown: Markdown::new(),
            committed: BTreeSet::new(),
            cache: HashMap::new(),
            reasoning: HashMap::new(),
            wraps: 0,
        }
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
        self.reasoning.clear();
    }

    /// Forget what was committed so history can be re-emitted at a new width.
    pub fn reset(&mut self) {
        self.committed.clear();
        self.markdown.clear();
        self.cache.clear();
    }

    pub fn committed(&self) -> usize {
        self.committed.len()
    }

    /// The diagram layouts to ask the server for.
    pub fn take_diagrams(&mut self) -> Vec<(String, u16)> {
        self.markdown.diagrams_mut().take_wanted()
    }

    /// Record a laid-out diagram and draw again whatever showed its fence.
    pub fn insert_diagram(
        &mut self,
        source: String,
        width: u16,
        diagram: Option<plasma_protocol::MermaidDiagram>,
    ) {
        self.markdown.insert_diagram(source, width, diagram);
        self.cache.clear();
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
        self.committed.extend(ids.iter().cloned());
    }

    /// Render every item for the fullscreen view and return the row count of
    /// the joined transcript, one blank row between items. Unchanged items
    /// reuse their wrapped rows; items no longer in the sequence are dropped.
    pub fn measure(&mut self, items: &[Item<'_>], now: f64, width: u16) -> usize {
        let mut rows = items.len().saturating_sub(1);
        for item in items {
            rows = rows.saturating_add(self.lines(*item, now, width).len());
        }
        if self.cache.len() > items.len() {
            let live: BTreeSet<&BlockId> = items.iter().map(Item::id).collect();
            self.cache.retain(|id, _| live.contains(id));
        }
        rows
    }

    /// The joined rows in `range`, from renderings [`Self::measure`] made.
    pub fn rows(&self, items: &[Item<'_>], range: std::ops::Range<usize>) -> Vec<Line<'static>> {
        let mut out = Vec::with_capacity(range.len());
        let mut row = 0usize;
        for (index, item) in items.iter().enumerate() {
            if row >= range.end {
                break;
            }
            if index > 0 {
                if range.contains(&row) {
                    out.push(Line::default());
                }
                row += 1;
            }
            let lines = self
                .cache
                .get(item.id())
                .map_or(&[][..], |cached| cached.lines.as_slice());
            let end = row + lines.len();
            if end > range.start && row < range.end {
                let from = range.start.saturating_sub(row);
                let to = lines.len().min(range.end - row);
                out.extend(lines[from..to].iter().cloned());
            }
            row = end;
        }
        out
    }

    /// The wrapped rows of one item, rendered from source only when the
    /// width, the item's version or the clock it shows changed.
    fn lines(&mut self, item: Item<'_>, now: f64, width: u16) -> &[Line<'static>] {
        let key = match item {
            Item::Block(block) | Item::Spawner(block) => match &block.kind {
                BlockKind::ToolRun(run) if run.live => CacheKey::Live,
                _ if matches!(item, Item::Spawner(_)) => CacheKey::Spawner(block.version),
                _ => CacheKey::Block(block.version),
            },
            Item::Subagent(block) if block.complete => CacheKey::Subagent {
                status: block.status,
                started: block.started.to_bits(),
                completed: block.completed.map(f64::to_bits),
                title: block.title.len(),
                agent: block.agent.as_ref().map_or(0, String::len),
                result: block.result.as_ref().map_or(0, String::len),
            },
            Item::Subagent(_) => CacheKey::Live,
        };
        let hit = key != CacheKey::Live
            && self
                .cache
                .get(item.id())
                .is_some_and(|cached| cached.width == width && cached.key == key);
        if !hit {
            self.wraps = self.wraps.saturating_add(1);
            let inner = width.saturating_sub(GUTTER);
            let lines = match item {
                Item::Block(block) => self.render_block(block, now, inner),
                Item::Spawner(block) => match &block.kind {
                    BlockKind::ToolRun(run) => {
                        let rest = ToolRunBlock {
                            calls: run
                                .calls
                                .iter()
                                .filter(|call| !spawning(call))
                                .cloned()
                                .collect(),
                            ..run.clone()
                        };
                        self.render_tool_run(&rest, now, inner)
                    }
                    _ => self.render_block(block, now, inner),
                },
                Item::Subagent(block) => self.render_subagent(block, now, inner),
            };
            let lines = indent(lines, GUTTER);
            self.cache
                .insert(item.id().clone(), Cached { width, key, lines });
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
            matches!(item, Item::Block(block) | Item::Spawner(block) if matches!(block.kind, BlockKind::ToolRun(_)))
        });
        let mut plan = Plan::default();
        let mut blocked = requests_pending;

        for (index, item) in items.iter().enumerate() {
            if self.committed.contains(item.id()) {
                continue;
            }
            let rendered = Rendered {
                id: item.id().clone(),
                lines: self.render_item(*item, now, width),
            };
            // A block written to scrollback is never drawn again, so it waits
            // for the diagrams it shows.
            let eligible = !blocked
                && item.complete()
                && newest_run != Some(index)
                && !self.markdown.diagrams_mut().waiting();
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
        self.lines(item, now, width).to_vec()
    }

    /// Render one block from the source, ignoring the committed set. Used by the
    /// run detail overlay, which must never depend on scrollback.
    pub fn render_source(&mut self, block: &Block, now: f64, width: u16) -> Vec<Line<'static>> {
        self.render_block(block, now, width)
    }

    /// Wrap reasoning. While it streams, the logical lines before its last
    /// newline are wrapped once and kept; each delta wraps only the line
    /// still being written. The result equals wrapping the whole text.
    pub fn reasoning_lines(
        &mut self,
        id: &BlockId,
        text: &str,
        complete: bool,
        width: u16,
    ) -> Vec<Line<'static>> {
        let style = self.theme.reasoning_style();
        if complete {
            self.reasoning.remove(id);
            return wrap_text(text, width, style);
        }
        let Some(last) = text.rfind('\n') else {
            self.reasoning.remove(id);
            return wrap_text(text, width, style);
        };
        let reusable = self
            .reasoning
            .get(id)
            .is_some_and(|frozen| frozen.width == width && text.starts_with(&frozen.source));
        if !reusable {
            self.reasoning.insert(
                id.clone(),
                FrozenText {
                    width,
                    source: String::new(),
                    lines: Vec::new(),
                },
            );
        }
        let Some(frozen) = self.reasoning.get_mut(id) else {
            return wrap_text(text, width, style);
        };
        if frozen.source.len() <= last {
            frozen
                .lines
                .extend(wrap_text(&text[frozen.source.len()..last], width, style));
            frozen.source = text[..=last].to_string();
        }
        let mut lines = frozen.lines.clone();
        lines.extend(wrap_text(&text[last + 1..], width, style));
        lines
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
            BlockKind::ToolRun(run) => self.render_tool_run(run, now, width),
            BlockKind::Notice { text } => indent(
                wrap_text(
                    text,
                    width.saturating_sub(INDENT).min(PROSE_WIDTH),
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
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} ", self.theme.cross()),
                        self.theme.style(TextRole::FeedbackError),
                    ),
                    Span::styled(sanitise(reason), self.theme.style(TextRole::FeedbackError)),
                    Span::styled(" · retry", self.theme.style(TextRole::Faint)),
                ]));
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
            BlockKind::Other { kind } => vec![Line::from(Span::styled(
                sanitise(kind),
                self.theme.style(TextRole::Faint),
            ))],
        }
    }

    fn render_user(&mut self, text: &str, width: u16) -> Vec<Line<'static>> {
        let mark = format!("{} ", self.theme.user_mark());
        let available =
            width.saturating_sub(u16::try_from(crate::layout::measure(&mark)).unwrap_or(2));
        let mut lines = wrap_text(text, available, self.theme.user_style());
        if let Some(first) = lines.first_mut() {
            let mut spans = vec![Span::styled(mark, self.theme.style(TextRole::Faint))];
            spans.append(&mut first.spans);
            *first = Line::from(spans);
        }
        lines
    }

    fn render_tool_run(&mut self, run: &ToolRunBlock, now: f64, width: u16) -> Vec<Line<'static>> {
        let theme = self.theme;
        let width = width.min(ROW_WIDTH);
        let kinds: Vec<&str> = run.calls.iter().map(|call| tool_kind(&call.name)).collect();
        let homogeneous = kinds.windows(2).all(|pair| pair[0] == pair[1]);
        let quiet = run
            .calls
            .iter()
            .all(|call| call.files.is_empty() && call.status != ToolStatus::Error);
        // A long run of one quiet kind reads best as a count: `✓ 12 reads`.
        if !run.live && run.calls.len() > CALL_ROWS && homogeneous && quiet {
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
            return vec![clip_line(Line::from(spans), width, theme)];
        }
        let mut lines = Vec::new();
        for (index, call) in run.calls.iter().take(CALL_ROWS).enumerate() {
            if index > 0 {
                lines.push(Line::default());
            }
            lines.extend(call_line(call, now, width, theme));
            lines.extend(call_body(call, width, theme));
        }
        if run.calls.len() > CALL_ROWS {
            let hidden = &run.calls[CALL_ROWS..];
            lines.push(clip_line(
                Line::from(Span::styled(
                    format!(
                        "  +{} more {} {} {} {} to expand",
                        hidden.len(),
                        theme.separator(),
                        one_line(&kinds_text(hidden)),
                        theme.separator(),
                        diff::EXPAND_KEY
                    ),
                    theme.style(TextRole::Faint),
                )),
                width,
                theme,
            ));
        }
        lines
    }

    fn render_subagent(
        &mut self,
        block: &SubagentBlock,
        now: f64,
        width: u16,
    ) -> Vec<Line<'static>> {
        let theme = self.theme;
        let width = width.min(ROW_WIDTH);
        let (label, tone) = task_label(block.status);
        let elapsed = match block.completed {
            Some(completed) => completed - block.started,
            None => now - block.started,
        };
        // The same state marks as a tool row: one cell wide on every terminal,
        // where a role emoji's width is not.
        let glyph = match block.status {
            TaskStatus::Completed => theme.check(),
            TaskStatus::Failed | TaskStatus::TimedOut | TaskStatus::Cancelled => theme.cross(),
            _ => theme.arrow(),
        };
        let separator = format!(" {} ", theme.separator());
        let mut header = vec![
            Span::styled(format!("{glyph} "), theme.style(tone)),
            Span::styled(
                sanitise(block.agent.as_deref().unwrap_or("agent")),
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            ),
            Span::styled(separator.clone(), theme.style(TextRole::Faint)),
            Span::styled(one_line(&block.title), theme.style(TextRole::Dim)),
        ];
        if block.status != TaskStatus::Completed {
            header.push(Span::styled(separator, theme.style(TextRole::Faint)));
            header.push(Span::styled(label, theme.style(tone)));
        }
        header.push(Span::styled(
            format!(" {} {}", theme.separator(), duration(elapsed)),
            theme.style(TextRole::Faint),
        ));
        let mut lines = vec![clip_line(Line::from(header), width, theme)];
        if !block.complete {
            return lines;
        }
        let elbow = format!("  {} ", theme.elbow());
        let result = block
            .result
            .as_deref()
            .map(str::trim)
            .filter(|result| !result.is_empty());
        // The header already names a failed or cancelled run.
        let Some(result) = result else {
            if block.status == TaskStatus::Completed {
                lines.push(Line::from(vec![
                    Span::styled(elbow, theme.style(TextRole::Faint)),
                    Span::styled("returned to parent", theme.style(TextRole::Faint)),
                ]));
            }
            return lines;
        };
        let lead = u16::try_from(crate::layout::measure(&elbow)).unwrap_or(4);
        let rendered: Vec<Line<'static>> = tinted(
            self.markdown.render(
                &block.id,
                result,
                true,
                width.saturating_sub(lead).min(PROSE_WIDTH),
                theme,
                true,
            ),
            theme.style(TextRole::Dim),
        )
        .into_iter()
        .filter(|line| !blank(line))
        .collect();
        let total = rendered.len();
        for (index, line) in rendered.into_iter().take(RESULT_LINES).enumerate() {
            let head = if index == 0 {
                elbow.clone()
            } else {
                " ".repeat(usize::from(lead))
            };
            let mut spans = vec![Span::styled(head, theme.style(TextRole::Faint))];
            spans.extend(line.spans);
            lines.push(Line::from(spans));
        }
        if total > RESULT_LINES {
            lines.push(diff::omitted(total - RESULT_LINES, width, theme));
        }
        lines
    }
}

/// Columns every transcript row keeps from the terminal edge.
const GUTTER: u16 = 1;
/// Columns prose keeps inside the gutter, so it lines up with the text after a
/// two-cell mark such as the prompt's or a tool row's.
const INDENT: u16 = 2;
/// Prose and previews wrap here, like an editor ruler.
const PROSE_WIDTH: u16 = 80;
/// Tool and subagent rows end where prose ends.
const ROW_WIDTH: u16 = PROSE_WIDTH + INDENT;
/// Rows a call's key argument, such as a long command, may wrap over.
const CALL_LINES: usize = 3;
/// Calls a run lists one per row before the rest fold into `+N more`.
const CALL_ROWS: usize = 5;
/// Output lines a call row previews.
const OUTPUT_LINES: usize = 3;
/// Diff rows a write, edit or patch previews.
const DIFF_LINES: usize = 8;
/// Result lines a finished subagent previews.
const RESULT_LINES: usize = 3;
/// Shorter durations are noise and are left out of a settled row.
const SHOWN_DURATION: f64 = 100.0;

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

/// One call row: state glyph, tool name and its key argument, wrapped under
/// the name for at most [`CALL_LINES`] rows, then the line counts it changed
/// and how long it took.
fn call_line(call: &ToolCall, now: f64, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let running = matches!(call.status, ToolStatus::Running | ToolStatus::Streaming);
    let (glyph, tone) = match call.status {
        ToolStatus::Error => (theme.cross(), TextRole::Failed),
        ToolStatus::Completed => (theme.check(), TextRole::Done),
        ToolStatus::Running | ToolStatus::Streaming => (theme.arrow(), TextRole::Running),
    };
    let mut spans = vec![
        Span::styled(format!("{glyph} "), theme.style(tone)),
        Span::styled(
            one_line(&if running {
                tool_verb(&call.name).to_string()
            } else {
                tool_label(&call.name)
            }),
            theme
                .style(if running {
                    TextRole::Running
                } else {
                    TextRole::Primary
                })
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(detail) = &call.detail {
        // A command is code: it sits on the code surface.
        let shell = matches!(call.name.as_str(), "bash" | "shell");
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            one_line(&first_line(detail)),
            theme.style(if shell {
                TextRole::InlineCode
            } else {
                TextRole::Dim
            }),
        ));
    }
    let glyph = spans.remove(0);
    let body = std::mem::take(&mut spans);
    let (added, removed) = call.files.iter().fold((0, 0), |(added, removed), file| {
        (added + file.additions, removed + file.deletions)
    });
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
    let elapsed = match (call.started, call.completed) {
        (Some(started), Some(completed)) => Some(completed - started),
        (Some(started), None) if running => Some(now - started),
        _ => None,
    };
    if let Some(elapsed) = elapsed.filter(|elapsed| running || *elapsed >= SHOWN_DURATION) {
        spans.push(Span::styled(
            format!(" {} {}", theme.separator(), duration(elapsed)),
            theme.style(TextRole::Faint),
        ));
    }
    let mut rows = wrap_spans(&body, width.saturating_sub(2));
    if rows.len() > CALL_LINES {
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

/// What a call row folds under it: the compact diff of a file change, the
/// first lines of command output, or nothing for reads.
fn call_body(call: &ToolCall, width: u16, theme: Theme) -> Vec<Line<'static>> {
    if let Some(error) = &call.error {
        return vec![clip_line(
            Line::from(Span::styled(
                format!("  {}", one_line(&first_line(error))),
                theme.style(TextRole::Failed),
            )),
            width,
            theme,
        )];
    }
    if !call.files.is_empty() {
        let mut lines = Vec::new();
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
            if let Some(patch) = &file.patch {
                lines.extend(diff::render(patch, true, DIFF_LINES, width, theme));
            }
        }
        return lines;
    }
    if !shows_output(&call.name) {
        return Vec::new();
    }
    // The shell tool tells the model "(no output)"; the row alone says it.
    let Some(output) = call
        .output
        .as_ref()
        .filter(|output| output.trim() != "(no output)")
    else {
        return Vec::new();
    };
    let text = sanitise(output);
    let logical: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let mut lines: Vec<Line<'static>> = logical
        .iter()
        .take(OUTPUT_LINES)
        .map(|line| {
            clip_line(
                Line::from(Span::styled(
                    format!("  {}", crate::layout::expand_tabs(line)),
                    theme.style(if call.status == ToolStatus::Error {
                        TextRole::Failed
                    } else {
                        TextRole::Dim
                    }),
                )),
                width,
                theme,
            )
        })
        .collect();
    if logical.len() > OUTPUT_LINES {
        lines.push(diff::omitted(logical.len() - OUTPUT_LINES, width, theme));
    }
    lines
}

/// Reads, writes and question answers are summarised by their row; their
/// raw output only shows in the run detail.
fn shows_output(name: &str) -> bool {
    !matches!(
        name,
        "read" | "write" | "edit" | "patch" | "agent" | "subagent" | "task" | "question" | "skill"
    )
}

/// Every expandable item in reading order: tool runs and subagent blocks.
fn expandable(state: &AppState) -> Vec<BlockId> {
    let blocks = state.blocks();
    let subagents = subagents(state);
    sequence(&blocks, &subagents)
        .into_iter()
        .filter(|item| match item {
            Item::Block(block) | Item::Spawner(block) => {
                matches!(block.kind, BlockKind::ToolRun(_))
            }
            Item::Subagent(_) => true,
        })
        .map(|item| item.id().clone())
        .collect()
}

/// The item the detail overlay shows after a step of `delta` from `current`:
/// negative steps toward older ones. With nothing open it is the newest tool
/// run or subagent; stepping past either end wraps.
pub fn step_run(state: &AppState, current: Option<&BlockId>, delta: isize) -> Option<BlockId> {
    let runs = expandable(state);
    let newest = runs.len().checked_sub(1)?;
    let Some(index) = current.and_then(|current| runs.iter().position(|id| id == current)) else {
        return runs.get(newest).cloned();
    };
    let len = isize::try_from(runs.len()).ok()?;
    let index = isize::try_from(index).ok()?;
    let next = usize::try_from((index + delta).rem_euclid(len)).ok()?;
    runs.get(next).cloned()
}

/// Which item the detail overlay shows, as `N of M`, oldest first.
pub fn run_position(state: &AppState, id: &BlockId) -> Option<(usize, usize)> {
    let runs = expandable(state);
    let index = runs.iter().position(|run| run == id)?;
    Some((index + 1, runs.len()))
}

/// The detail overlay, rendered from the source, not scrollback: every call
/// of a tool run with its full diff and output, or a subagent's whole result.
pub fn run_detail(
    state: &AppState,
    id: &BlockId,
    width: u16,
    theme: Theme,
) -> Option<Vec<Line<'static>>> {
    if let Some(block) = subagents(state).into_iter().find(|block| block.id == *id) {
        return Some(subagent_detail(&block, width, theme));
    }
    let session_id = state.active_session()?;
    let message = state.transcript.message(session_id, &id.message_id)?;
    let MessageKind::Assistant(assistant) = &message.kind else {
        return None;
    };
    let calls: Vec<&ToolPart> = assistant
        .content
        .iter()
        .skip(id.part_index)
        .map_while(|part| match part {
            AssistantPart::Tool(tool) => Some(tool),
            _ => None,
        })
        .collect();
    if calls.is_empty() {
        return None;
    }
    let mut lines = vec![Line::from(Span::styled(
        format!("tool run {} {}", theme.separator(), call_count(calls.len())),
        theme.style(TextRole::Dim),
    ))];
    for call in calls {
        let glyph = match call.status {
            ToolStatus::Error => theme.cross(),
            ToolStatus::Completed => theme.check(),
            ToolStatus::Running | ToolStatus::Streaming => theme.arrow(),
        };
        let tone = match call.status {
            ToolStatus::Error => TextRole::Failed,
            ToolStatus::Completed => TextRole::Done,
            ToolStatus::Running | ToolStatus::Streaming => TextRole::Running,
        };
        let mut header = vec![
            Span::styled(format!("{glyph} "), theme.style(tone)),
            Span::styled(sanitise(&call.name), theme.style(TextRole::Primary)),
        ];
        if let Some(detail) = plasma_tui_core::transcript::tool_detail(call) {
            header.push(Span::styled(
                format!(" {}", first_line(&sanitise(&detail))),
                theme.style(TextRole::Dim),
            ));
        }
        if let (Some(started), Some(completed)) = (call.started, call.completed) {
            header.push(Span::styled(
                format!(" {} {}", theme.separator(), duration(completed - started)),
                theme.style(TextRole::Faint),
            ));
        }
        lines.push(clip_line(Line::from(header), width, theme));
        if let Some(error) = &call.error {
            lines.extend(wrap_text(
                &format!("{} {}", theme.cross(), error.message),
                width,
                theme.style(TextRole::Failed),
            ));
        }
        let files = plasma_tui_core::transcript::file_changes(call);
        for file in &files {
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
            if let Some(patch) = &file.patch {
                lines.extend(diff::render(patch, false, DETAIL_LINES, width, theme));
            }
        }
        if files.is_empty() {
            for content in &call.content {
                match content {
                    plasma_protocol::ToolContent::Text { text } => {
                        let mut preview = preview_lines(
                            text,
                            DETAIL_LINES,
                            width,
                            theme.style(TextRole::Dim),
                            theme,
                        );
                        lines.append(&mut preview);
                    }
                    plasma_protocol::ToolContent::File { uri, .. } => {
                        lines.push(Line::from(Span::styled(
                            sanitise(uri),
                            theme.style(TextRole::Faint),
                        )));
                    }
                }
            }
        }
        if let ToolInput::Ready(input) = &call.input
            && files.is_empty()
            && lines.len() < 400
        {
            let rendered = serde_json::to_string(input).unwrap_or_default();
            if rendered.len() > 2 {
                lines.push(clip_line(
                    Line::from(Span::styled(
                        sanitise(&rendered),
                        theme.style(TextRole::Faint),
                    )),
                    width,
                    theme,
                ));
            }
        }
    }
    Some(lines)
}

/// Rows the detail overlay shows of one output or diff.
const DETAIL_LINES: usize = 200;

fn subagent_detail(block: &SubagentBlock, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let (label, tone) = task_label(block.status);
    let mut lines = vec![clip_line(
        Line::from(vec![
            Span::styled(
                sanitise(block.agent.as_deref().unwrap_or("agent")),
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {} ", theme.separator()),
                theme.style(TextRole::Faint),
            ),
            Span::styled(one_line(&block.title), theme.style(TextRole::Dim)),
            Span::styled(
                format!(" {} ", theme.separator()),
                theme.style(TextRole::Faint),
            ),
            Span::styled(label, theme.style(tone)),
        ]),
        width,
        theme,
    )];
    match block
        .result
        .as_deref()
        .filter(|result| !result.trim().is_empty())
    {
        Some(result) => lines.extend(wrap_text(result, width, theme.style(TextRole::Primary))),
        None => lines.push(Line::from(Span::styled(
            if block.complete {
                "no result"
            } else {
                "still running"
            },
            theme.style(TextRole::Faint),
        ))),
    }
    lines
}

/// The agents overlay: every child, newest first.
pub fn agents_overlay(
    state: &AppState,
    selected: usize,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let rows = children(state);
    if rows.is_empty() {
        return vec![Line::from(Span::styled(
            "no child sessions",
            theme.style(TextRole::Faint),
        ))];
    }
    rows.iter()
        .enumerate()
        .map(|(index, child)| {
            let selected = index == selected;
            let mark = if selected {
                format!("{} ", theme.arrow())
            } else {
                "  ".to_string()
            };
            let role = Role::from_agent(child.agent.as_deref().unwrap_or("agent"));
            let state_label = if child.running { "running" } else { "idle" };
            let mut spans = vec![
                Span::styled(mark, theme.style(TextRole::Primary)),
                Span::styled(theme.mark(role).padded(), theme.style(TextRole::Primary)),
                Span::styled(
                    sanitise(&child.title),
                    theme
                        .style(if selected {
                            TextRole::Primary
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
                Span::styled(
                    state_label,
                    theme.style(if child.running {
                        TextRole::Running
                    } else {
                        TextRole::Queued
                    }),
                ),
            ];
            if child.cost > 0.0 {
                spans.push(Span::styled(
                    format!(" {} ${:.2}", theme.separator(), child.cost),
                    theme.style(TextRole::Faint),
                ));
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}

/// `read` → `Reading`.
pub fn tool_verb(name: &str) -> &'static str {
    match name {
        "read" => "Reading",
        "write" => "Writing",
        "edit" | "patch" => "Editing",
        "grep" | "glob" | "search" => "Searching",
        "bash" | "shell" => "Running",
        "webfetch" | "fetch" => "Fetching",
        "websearch" => "Searching the web",
        "agent" | "subagent" | "task" => "Starting",
        "question" => "Asking",
        "list" => "Listing",
        _ => "Calling",
    }
}

/// The name a settled call row shows: `read` → `Read`.
fn tool_label(name: &str) -> String {
    match name {
        "bash" | "shell" => "Shell".to_string(),
        "webfetch" | "fetch" => "Fetch".to_string(),
        "websearch" => "Web search".to_string(),
        "agent" | "subagent" | "task" => "Agent".to_string(),
        "question" => "Asked".to_string(),
        other => {
            let mut chars = other.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
}

fn tool_kind(name: &str) -> &str {
    match name {
        "read" => "read",
        "write" | "edit" | "patch" => "write",
        "grep" | "glob" | "search" | "websearch" => "search",
        "bash" | "shell" => "command",
        "webfetch" | "fetch" => "fetch",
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

/// `3 reads, 1 search` for a set of calls.
fn kinds_text(calls: &[ToolCall]) -> String {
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

fn call_count(count: usize) -> String {
    format!("{count} call{}", if count == 1 { "" } else { "s" })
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

fn preview_lines(
    text: &str,
    limit: usize,
    width: u16,
    style: ratatui::style::Style,
    theme: Theme,
) -> Vec<Line<'static>> {
    let text = sanitise(text);
    let total = text.lines().count();
    let mut lines = Vec::new();
    for logical in text.lines().take(limit) {
        lines.extend(wrap_text(logical, width, style));
    }
    if total > limit
        && let Some(last) = lines.last_mut()
    {
        last.spans.push(Span::styled(
            format!(" {} {} more lines", theme.separator(), total - limit),
            style,
        ));
    }
    lines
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
