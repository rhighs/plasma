//! The agents panel below the prompt, and the working line: the
//! agents of the active session that still run, as a tree with nested agents
//! under the agent that spawned them. A finished agent leaves the panel.
//!
//! Progress comes from what the parent stream already carries: the task
//! record for name, description and timing, and the child session's own
//! transcript for the newest activity.

use crate::layout::{AGENT_ROWS, clip_line, compact, duration, measure};
use crate::sanitise::sanitise;
use crate::theme::{GlyphTier, TextRole, Theme};
use crate::transcript::{SPAWNING_TOOLS, elapsed_between, finished, pending_tool_label};
use plasma_protocol::{TaskInfo, TaskStatus, TokenUsage};
use plasma_tui_core::footer::{count, input_tokens};
use plasma_tui_core::{AppState, AssistantPart, MessageKind, ToolPart, ToolStatus};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const MARGIN: u16 = 2;

/// One agent of the tree, placed under the agent that spawned it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    pub name: String,
    pub resumed: bool,
    pub title: String,
    pub status: TaskStatus,
    pub started: Option<f64>,
    pub completed: Option<f64>,
    /// The newest step's prompt, cached input included; `None` when unreported.
    pub input: Option<u64>,
    /// Output across every step so far.
    pub output: Option<u64>,
    /// A running agent's newest visible activity, such as the tool it calls.
    pub activity: Option<String>,
    /// The child session the agent runs in.
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    /// The tree drawn before a nested agent, such as `│  └─ `.
    pub branch: String,
    pub current: bool,
}

impl AgentRow {
    /// The task a stop acts on: a subagent that has not ended. An attached
    /// session is not one; cancelling its task only stops following it.
    pub fn stoppable(&self) -> Option<&str> {
        let id = self.task_id.as_deref()?;
        (!self.resumed && !finished(self.status)).then_some(id)
    }
}

/// The agents of the active session that still run, as a tree in start
/// order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentPanel {
    pub agents: Vec<AgentRow>,
}

impl AgentPanel {
    pub fn running_subs(&self) -> usize {
        self.agents
            .iter()
            .skip(1)
            .filter(|agent| live(agent.status))
            .count()
    }

    pub fn running(&self) -> usize {
        self.agents
            .iter()
            .filter(|agent| live(agent.status))
            .count()
    }
}

pub(crate) fn task_name(task: &TaskInfo) -> String {
    if let Some(name) = [task.slug.as_deref(), task.agent.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|name| !name.is_empty())
    {
        return name.to_owned();
    }
    if !task.title.trim().is_empty() {
        return task.title.trim().to_owned();
    }
    short_id(task.session_id.as_deref().unwrap_or(&task.id))
}

fn short_id(id: &str) -> String {
    if let Some(legacy) = id.strip_prefix("ses_") {
        return legacy
            .get(legacy.len().saturating_sub(8)..)
            .unwrap_or(legacy)
            .to_owned();
    }
    id.chars().take(8).collect()
}

pub(crate) fn with_short_id(name: &str, id: &str) -> String {
    format!("{name} ({})", short_id(id))
}

fn live(status: TaskStatus) -> bool {
    matches!(status, TaskStatus::Running | TaskStatus::Waiting)
}

/// Waiting for a place or for the session's current work, not yet running.
fn queued(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Blocked
    )
}

fn visible(task: &TaskInfo) -> bool {
    live(task.status) || queued(task.status)
}

/// Collect the main session and its tree, even when viewing a child.
pub fn panel(state: &AppState) -> AgentPanel {
    let Some(active) = state.active_session() else {
        return AgentPanel::default();
    };
    let mut attached = HashMap::<&str, &TaskInfo>::new();
    for task in state.tasks.tasks() {
        if task.kind.as_deref() == Some("resumed")
            && visible(task)
            && let Some(id) = task.session_id.as_deref()
        {
            let preferred = attached.entry(id).or_insert(task);
            if task
                .time
                .updated
                .total_cmp(&preferred.time.updated)
                .then_with(|| task.id.cmp(&preferred.id))
                .is_gt()
            {
                *preferred = task;
            }
        }
    }
    let mut root = active;
    let mut lineage = HashSet::new();
    while lineage.insert(root.to_string()) {
        let parent = attached
            .get(root)
            .map(|task| task.parent_id.as_str())
            .or_else(|| {
                state
                    .sessions
                    .get(root)
                    .and_then(|session| session.parent_id.as_deref())
            })
            .or_else(|| {
                state.tasks.tasks().find_map(|task| {
                    (task.session_id.as_deref() == Some(root)
                        && task.kind.as_deref() != Some("resumed"))
                    .then_some(task.parent_id.as_str())
                })
            });
        let Some(parent) = parent.filter(|parent| !lineage.contains(*parent)) else {
            break;
        };
        root = parent;
    }
    let mut agents = Vec::new();
    let mut seen = HashSet::from([root.to_string()]);
    collect(
        state,
        root,
        None,
        &lineage,
        &attached,
        &mut seen,
        &mut agents,
    );
    if !agents.is_empty() {
        let summary = state.sessions.get(root);
        let input = transcript_step_usage(state, root).map(input_tokens);
        agents.insert(
            0,
            AgentRow {
                name: "main".to_string(),
                resumed: false,
                title: summary
                    .and_then(|session| session.title.clone())
                    .unwrap_or_else(|| root.to_string()),
                status: if state.sessions.is_running(root) {
                    TaskStatus::Running
                } else {
                    TaskStatus::Completed
                },
                started: state
                    .transcript
                    .messages(root)
                    .last()
                    .map(|message| message.created),
                completed: None,
                input,
                output: summary
                    .map(|session| count(session.tokens.output))
                    .filter(|output| input.is_some() || *output > 0),
                activity: state
                    .sessions
                    .is_running(root)
                    .then(|| activity(state, root))
                    .flatten(),
                session_id: Some(root.to_string()),
                task_id: None,
                branch: String::new(),
                current: root == active,
            },
        );
    }
    let mut counts = HashMap::new();
    for row in &agents {
        *counts.entry(row.name.clone()).or_insert(0) += 1;
    }
    for row in &mut agents {
        if counts[&row.name] > 1
            && let Some(id) = &row.session_id
        {
            row.name = with_short_id(&row.name, id);
        }
    }
    AgentPanel { agents }
}

/// Push the children of `parent`, each followed by its own. `indent` is the
/// tree drawn before a nested level; `None` at the top. A child session
/// already in the tree is not expanded again, so cyclic task links from the
/// server cannot recurse forever.
fn collect(
    state: &AppState,
    parent: &str,
    indent: Option<&str>,
    lineage: &HashSet<String>,
    attached: &HashMap<&str, &TaskInfo>,
    seen: &mut HashSet<String>,
    out: &mut Vec<AgentRow>,
) {
    let started = |task: &TaskInfo| task.time.started.unwrap_or(task.time.created);
    let mut tasks: Vec<_> = state
        .tasks
        .tasks()
        .filter(|task| {
            task.parent_id == parent
                && task.kind.as_deref() != Some("shell")
                && (visible(task)
                    || task
                        .session_id
                        .as_ref()
                        .is_some_and(|id| lineage.contains(id)))
        })
        .collect();
    tasks.sort_by(|left, right| {
        started(left)
            .total_cmp(&started(right))
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut cyclic = HashSet::new();
    tasks.retain(|task| {
        task.session_id.as_deref().is_none_or(|id| {
            attached
                .get(id)
                .is_none_or(|preferred| preferred.id == task.id)
                && (seen.insert(id.to_owned()) || (lineage.contains(id) && cyclic.insert(id)))
        })
    });
    let total = tasks.len();
    for (index, task) in tasks.into_iter().enumerate() {
        let last = index + 1 == total;
        let (input, output) = task_usage(state, task);
        out.push(AgentRow {
            name: task_name(task),
            resumed: task.kind.as_deref() == Some("resumed"),
            title: task.title.clone(),
            status: task.status,
            started: task.time.started,
            completed: task.time.completed,
            input,
            output,
            activity: task
                .session_id
                .as_deref()
                .filter(|_| live(task.status))
                .and_then(|session_id| activity(state, session_id)),
            session_id: task.session_id.clone(),
            task_id: Some(task.id.clone()),
            current: task.session_id.as_deref() == state.active_session(),
            branch: indent.map_or_else(String::new, |indent| {
                format!("{indent}{}", if last { "└─ " } else { "├─ " })
            }),
        });
        if let Some(session_id) = task
            .session_id
            .as_ref()
            .filter(|id| !cyclic.contains(id.as_str()))
        {
            let nested = indent.map_or_else(String::new, |indent| {
                format!("{indent}{}", if last { "   " } else { "│  " })
            });
            collect(
                state,
                session_id,
                Some(&nested),
                lineage,
                attached,
                seen,
                out,
            );
        }
    }
}

fn task_usage(state: &AppState, task: &TaskInfo) -> (Option<u64>, Option<u64>) {
    let Some(session_id) = task.session_id.as_deref() else {
        return (None, None);
    };
    let snapshot = task.usage.as_ref();
    let reported = snapshot.filter(|usage| plasma_tui_core::tasks::task_usage_reported(usage));
    if let Some((step, output)) = state.tasks.step_usage(session_id) {
        // Without a checkpoint the totals may overlap. Keep the larger
        // observed subtotal instead of adding them.
        let output = output
            .into_iter()
            .chain(
                reported
                    .filter(|usage| usage.last_step_seq.is_none())
                    .map(|usage| usage.tokens.output),
            )
            .reduce(f64::max);
        return (step.map(input_tokens), output.map(count));
    }
    let input = snapshot
        .and_then(|usage| usage.last_step_tokens.as_ref())
        .map(input_tokens);
    (input, reported.map(|usage| count(usage.tokens.output)))
}

fn transcript_step_usage<'a>(state: &'a AppState, session_id: &str) -> Option<&'a TokenUsage> {
    state
        .transcript
        .messages(session_id)
        .iter()
        .rev()
        .find_map(|message| match &message.kind {
            MessageKind::Assistant(assistant) if assistant.completed.is_some() => {
                Some(&assistant.tokens)
            }
            _ => None,
        })
        .and_then(Option::as_ref)
}

/// The rows of the tree on screen: the newest active rows when nothing is
/// focused, scrolled just enough to keep a focused row in view.
pub fn window(panel: &AgentPanel, focus: Option<usize>, scroll: Option<usize>) -> Range<usize> {
    let count = panel.agents.len();
    let room = usize::from(AGENT_ROWS) - 2;
    if let Some(scroll) = scroll {
        let start = scroll.min(count.saturating_sub(room));
        return start..count.min(start + room);
    }
    let anchor = panel
        .agents
        .iter()
        .rposition(|agent| live(agent.status) || queued(agent.status))
        .map_or(count, |index| index + 1);
    let end = anchor.max(room.min(count));
    let start = end.saturating_sub(room);
    match focus.filter(|focus| *focus < count) {
        Some(focus) if focus < start => focus..count.min(focus + room),
        Some(focus) if focus >= end => (focus + 1).saturating_sub(room)..focus + 1,
        _ => start..end,
    }
}

/// The panel rows: shown while an agent runs or a row is focused, at most
/// [`AGENT_ROWS`] tall: the agents, then the key hints and a blank row.
pub fn panel_lines(
    panel: &AgentPanel,
    focus: Option<usize>,
    scroll: Option<usize>,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let focus = focus.filter(|focus| *focus < panel.agents.len());
    if panel.agents.is_empty() {
        return Vec::new();
    }
    let shown = window(panel, focus, scroll);
    let separator = format!(" {} ", theme.separator());
    let hidden = panel.agents.len() - shown.len();
    let mut lines: Vec<_> = panel.agents[shown.clone()]
        .iter()
        .zip(shown)
        .map(|(agent, index)| row(agent, focus == Some(index), now, width, theme))
        .collect();
    let mut summary = Vec::new();
    if hidden > 0 {
        summary.push(format!("+{hidden} more"));
    }
    if width >= 40 {
        summary.push("in: latest step, out: all steps".to_string());
    }
    if let Some(idx) = focus {
        summary.push(format!("{}{} move", theme.up(), theme.down()));
        if panel.agents[idx].session_id.is_some() {
            summary.push("enter open".to_string());
        }
        summary.push("esc back".to_string());
    } else {
        summary.push(format!("{} select", theme.down()));
    }
    if width >= 2 * MARGIN {
        lines.push(clip_line(
            Line::from(Span::styled(
                format!("  {}", summary.join(&separator)),
                theme.style(TextRole::Faint),
            )),
            width - MARGIN,
            theme,
        ));
    }
    lines.push(Line::default());
    lines
}

fn row(agent: &AgentRow, focused: bool, now: f64, width: u16, theme: Theme) -> Line<'static> {
    let width = width.saturating_sub(MARGIN);
    if width < MARGIN {
        return Line::default();
    }
    let separator = format!(" {} ", theme.separator());
    let branch = if agent.branch.is_empty() {
        String::new()
    } else {
        let branch = format!("  {}", agent.branch);
        match theme.glyph_tier() {
            GlyphTier::Blocks => branch,
            GlyphTier::Ascii => branch
                .chars()
                .map(|ch| match ch {
                    '│' | '├' => '|',
                    '└' => '`',
                    '─' => '-',
                    other => other,
                })
                .collect(),
        }
    };
    let running = live(agent.status);
    let (mark, role) = match agent.status {
        TaskStatus::Running if agent.resumed => (spinner(now, theme), TextRole::ResumedRunning),
        TaskStatus::Running => (spinner(now, theme), TextRole::Running),
        TaskStatus::Waiting => (theme.bullet(), TextRole::Waiting),
        TaskStatus::Completed => (theme.check(), TextRole::Done),
        TaskStatus::Failed | TaskStatus::TimedOut => (theme.cross(), TextRole::Failed),
        TaskStatus::Cancelled => (theme.cross(), TextRole::Faint),
        TaskStatus::Pending | TaskStatus::Blocked | TaskStatus::Ready => {
            (theme.separator(), TextRole::Queued)
        }
    };
    let mut spans = vec![
        Span::styled(
            if agent.current {
                format!("{} ", theme.arrow())
            } else if focused {
                format!("{} ", theme.bullet())
            } else {
                "  ".to_string()
            },
            theme.style(if focused {
                TextRole::FormSelected
            } else {
                TextRole::Prompt
            }),
        ),
        Span::styled(branch, theme.style(TextRole::Faint)),
        Span::styled(format!("{mark} "), theme.style(role)),
        Span::styled(
            sanitise(&agent.name),
            if agent.current {
                theme.style(TextRole::Prompt).add_modifier(Modifier::BOLD)
            } else if running {
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD)
            } else {
                theme.style(TextRole::Dim)
            },
        ),
    ];
    for label in [
        agent.resumed.then_some("resumed"),
        (!agent.title.is_empty() && agent.title.trim() != agent.name).then_some(&agent.title),
    ]
    .into_iter()
    .flatten()
    {
        spans.push(Span::styled(
            separator.clone(),
            theme.style(TextRole::Faint),
        ));
        spans.push(Span::styled(sanitise(label), theme.style(TextRole::Dim)));
    }
    if agent.status == TaskStatus::Waiting {
        let hint = if focused {
            format!("{separator}enter")
        } else {
            String::new()
        };
        spans.push(Span::styled(
            format!("{separator}needs you{hint}"),
            theme.style(TextRole::Waiting),
        ));
    } else if queued(agent.status) {
        let label = if agent.status == TaskStatus::Blocked {
            format!("blocked{separator}waiting for current work")
        } else {
            "queued".to_string()
        };
        spans.push(Span::styled(
            format!("{separator}{label}"),
            theme.style(role),
        ));
    } else if agent.status == TaskStatus::Cancelled {
        spans.push(Span::styled(
            format!("{separator}stopped"),
            theme.style(TextRole::Faint),
        ));
    } else if let Some(activity) = &agent.activity {
        spans.push(Span::styled(
            format!(
                "{separator}{}",
                sanitise(&pending_tool_label(activity, theme))
            ),
            theme.style(TextRole::Faint),
        ));
    }
    let end = if running { Some(now) } else { agent.completed };
    let elapsed = elapsed_between(agent.started, end)
        .map(|ms| duration(ms.min(3_599_940_000.0)))
        .unwrap_or_default();
    let stats = if width + MARGIN >= 40 {
        let format_count = |n| match n {
            Some(1_000_000_000..) => "1B+".to_string(),
            Some(n) => compact(n),
            None => "-".to_string(),
        };
        format!(
            "{:>6} in {:>6} out{separator}{elapsed:>7}",
            format_count(agent.input),
            format_count(agent.output)
        )
    } else {
        format!("{elapsed:>7}")
    };
    let room = usize::from(width).saturating_sub(measure(&stats));
    if room <= 1 {
        return clip_line(Line::from(spans), width, theme);
    }
    let mut line = clip_line(Line::from(spans), room.saturating_sub(1) as u16, theme);
    let padding = room.saturating_sub(line.width());
    line.spans.push(Span::raw(" ".repeat(padding)));
    line.spans
        .push(Span::styled(stats, theme.style(TextRole::Faint)));
    clip_line(line, width, theme)
}

pub fn spinner(now: f64, theme: Theme) -> &'static str {
    const BLOCKS: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    const ASCII: [&str; 4] = ["|", "/", "-", "\\"];
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let frame = (now.max(0.0) / 100.0) as usize;
    match theme.glyph_tier() {
        GlyphTier::Blocks => BLOCKS[frame % BLOCKS.len()],
        GlyphTier::Ascii => ASCII[frame % ASCII.len()],
    }
}

/// The line above the composer while the active session works: a spinner,
/// what it is doing, how long the turn has run and how to stop it.
pub fn working(
    state: &AppState,
    now: f64,
    interrupt: &str,
    width: u16,
    theme: Theme,
) -> Option<Line<'static>> {
    let (text, role, since, hint) = if let Some(since) = state.starting_turn() {
        ("starting turn", TextRole::Thinking, since, String::new())
    } else {
        let session_id = state.active_session()?;
        if !state.sessions.is_running(session_id) {
            return None;
        }
        let messages = state.transcript.messages(session_id);
        let since = messages
            .iter()
            .rev()
            .find(|message| matches!(message.kind, MessageKind::User { .. }))
            .or_else(|| messages.last())
            .map_or(now, |message| message.created);
        let (text, role) = match (&state.retry_notice, turn_phase(state, session_id)) {
            (Some((_, notice, _)), _) => (notice.text.as_str(), TextRole::Waiting),
            (None, Phase::Working) => ("working", TextRole::Running),
            (None, Phase::Writing) => ("writing", TextRole::Primary),
            (None, Phase::Thinking) => ("thinking", TextRole::Thinking),
        };
        (
            text,
            role,
            since,
            format!(" {} {interrupt} to interrupt", theme.separator()),
        )
    };
    let separator = format!(" {} ", theme.separator());
    let age = (now - since).max(0.0);
    let mut spans = vec![Span::styled(
        format!(" {} ", spinner(now, theme)),
        theme.style(role),
    )];
    let label = sanitise(text);
    let style = theme.style(role);
    if role == TextRole::Waiting || !label.is_ascii() {
        spans.push(Span::styled(label, style));
    } else {
        // Sweep the phase label without changing its width or replacing any letters.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let head = (age / 120.0) as usize % (label.len() + 4);
        let start = head.saturating_sub(2).min(label.len());
        let end = head.min(label.len());
        // The animated phase names above are all ASCII; retry messages use the static path.
        spans.extend([
            Span::styled(label[..start].to_owned(), style),
            Span::styled(
                label[start..end].to_owned(),
                style.add_modifier(Modifier::BOLD),
            ),
            Span::styled(label[end..].to_owned(), style),
        ]);
    }
    spans.push(Span::styled(theme.ellipsis(), style));
    spans.push(Span::styled(
        format!("{separator}{}{hint}", duration(age)),
        theme.style(TextRole::Faint),
    ));
    Some(clip_line(Line::from(spans), width, theme))
}

enum Phase {
    Working,
    Writing,
    Thinking,
}

fn only_spawning_calls_are_running<'a>(
    state: &AppState,
    session_id: &str,
    mut running: impl Iterator<Item = &'a ToolPart>,
) -> bool {
    running.all(|tool| {
        if !SPAWNING_TOOLS.contains(&tool.name.as_str()) {
            return false;
        }
        let since = tool.started.unwrap_or(tool.created);
        let mut children = state
            .tasks
            .tasks()
            .filter(|task| {
                task.parent_id == session_id
                    && task.call_id.as_deref() == Some(tool.id.as_str())
                    && task.time.created >= since
            })
            .peekable();
        children.peek().is_some() && children.all(|task| finished(task.status))
    })
}

/// What the status row says. The transcript already shows a running tool, so
/// the row only says that one is running, never which.
fn turn_phase(state: &AppState, session_id: &str) -> Phase {
    let messages = state.transcript.messages(session_id);
    let turn = messages
        .iter()
        .rposition(|message| matches!(message.kind, MessageKind::User { .. }))
        .map_or(messages, |at| &messages[at..]);
    let mut parts = turn.iter().filter_map(|message| match &message.kind {
        MessageKind::Assistant(assistant) => Some(&assistant.content),
        _ => None,
    });
    let mut running = parts
        .clone()
        .flatten()
        .filter_map(|part| match part {
            AssistantPart::Tool(tool) if tool.status == ToolStatus::Running => Some(tool),
            _ => None,
        })
        .peekable();
    if running.peek().is_some() {
        return if only_spawning_calls_are_running(state, session_id, running) {
            Phase::Thinking
        } else {
            Phase::Working
        };
    }
    match parts.next_back().and_then(|content| content.last()) {
        Some(AssistantPart::Text(_)) => Phase::Writing,
        _ => Phase::Thinking,
    }
}

/// The child's newest activity: the tool it is calling, or whether it is
/// thinking or writing. `None` before the child's first step reaches the
/// stream.
fn activity(state: &AppState, session_id: &str) -> Option<String> {
    let assistant = state
        .transcript
        .messages(session_id)
        .iter()
        .rev()
        .find_map(|message| match &message.kind {
            MessageKind::Assistant(assistant) => Some(assistant),
            _ => None,
        })?;
    if let Some(tool) = assistant.content.iter().rev().find_map(|part| match part {
        AssistantPart::Tool(tool)
            if matches!(tool.status, ToolStatus::Running | ToolStatus::Streaming) =>
        {
            Some(tool)
        }
        _ => None,
    }) {
        return Some(tool.name.clone());
    }
    match assistant.content.last()? {
        AssistantPart::Tool(_) => None,
        AssistantPart::Reasoning(_) => Some("thinking".to_string()),
        AssistantPart::Text(_) => Some("writing".to_string()),
    }
}
