//! The agents panel below the prompt, and the working line: the
//! agents of the active session that still run, as a tree with nested agents
//! under the agent that spawned them. A finished agent leaves the panel.
//!
//! Progress comes from what the parent stream already carries: the task
//! record for name, description and timing, and the child session's own
//! transcript for the newest activity.

use crate::layout::{AGENT_ROWS, clip_line, compact, duration, grapheme_width, measure};
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use crate::transcript::{elapsed_between, finished, pending_tool_label};
use plasma_protocol::{TaskInfo, TaskStatus, TokenUsage};
use plasma_tui_core::footer::{count, input_tokens};
use plasma_tui_core::{AppState, AssistantPart, MessageKind, RetryStatus, ToolStatus};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const MARGIN: u16 = 2;

/// Milliseconds without progress before a running agent is shown as stalled.
pub const STALL_THRESHOLD_MS: f64 = 120_000.0;

/// Whether a row in the anchored session panel represents a subagent session
/// or a background shell command anchored to the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Agent,
    Shell,
}

/// One agent or background command of the tree, placed under the session that spawned it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    pub kind: RowKind,
    pub name: String,
    pub resumed: bool,
    pub title: String,
    /// Model slug the agent runs on (e.g. `"anthropic/claude-sonnet-4-5#high"`);
    /// `None` for background shell commands or when unreported.
    pub model: Option<String>,
    pub status: TaskStatus,
    pub started: Option<f64>,
    pub completed: Option<f64>,
    /// The newest step's prompt, cached input included; `None` when unreported.
    pub input: Option<u64>,
    /// Output across every step so far.
    pub output: Option<u64>,
    /// A running agent's newest visible activity, such as the tool it calls.
    pub activity: Option<String>,
    /// Retry details when the session is backing off for a provider retry.
    pub retry: Option<RetryStatus>,
    /// Newest meaningful progress timestamp (epoch ms) observed for this session.
    pub last_progress: Option<f64>,
    /// The child session the agent runs in; `None` for background shell commands.
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    /// Log file path for background shell commands.
    pub log: Option<String>,
    /// The tree drawn before a nested agent, such as `│  └─ `.
    pub branch: String,
    pub current: bool,
}

impl AgentRow {
    /// The task a stop acts on: a subagent or background shell command that has
    /// not ended. An attached session is not one; cancelling its task only
    /// stops following it.
    pub fn stoppable(&self) -> Option<&str> {
        let id = self.task_id.as_deref()?;
        (!self.resumed && !finished(self.status)).then_some(id)
    }
}

/// The agents and background shell commands of the active session that still
/// run, as a tree in start order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentPanel {
    pub agents: Vec<AgentRow>,
}

impl AgentPanel {
    pub fn running_subs(&self) -> usize {
        self.agents
            .iter()
            .skip(1)
            .filter(|agent| agent.kind == RowKind::Agent && live(agent.status))
            .count()
    }

    pub fn running_shells(&self) -> usize {
        self.agents
            .iter()
            .filter(|agent| agent.kind == RowKind::Shell && live(agent.status))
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

/// Strip a leading `<provider>/` prefix from a model slug, trimming whitespace.
/// Returns `""` when the input (or model portion) is empty.
pub fn short_model(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "";
    }
    match trimmed.split_once('/') {
        Some((provider, rest)) if !provider.trim().is_empty() => rest.trim(),
        _ => trimmed,
    }
}

fn session_model(state: &AppState, session_id: &str) -> Option<String> {
    let summary = state.sessions.get(session_id);
    summary
        .and_then(|session| {
            session
                .model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(str::to_owned)
                .or_else(|| session.model_ref.as_ref().map(plasma_tui_core::model_slug))
        })
        .or_else(|| {
            state
                .transcript
                .messages(session_id)
                .iter()
                .rev()
                .find_map(|message| match &message.kind {
                    MessageKind::Assistant(assistant) => {
                        assistant.model.as_ref().map(plasma_tui_core::model_slug)
                    }
                    _ => None,
                })
        })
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
                kind: RowKind::Agent,
                name: "main".to_string(),
                resumed: false,
                title: summary
                    .and_then(|session| session.title.clone())
                    .unwrap_or_else(|| root.to_string()),
                model: session_model(state, root)
                    .or_else(|| (root == active).then(|| state.footer().model).flatten()),
                status: if state.sessions.is_running(root) {
                    TaskStatus::Running
                } else {
                    TaskStatus::Completed
                },
                started: {
                    let messages = state.transcript.messages(root);
                    messages
                        .iter()
                        .rev()
                        .find(|message| matches!(message.kind, MessageKind::User { .. }))
                        .or_else(|| messages.last())
                        .map(|message| message.created)
                },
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
                retry: state
                    .sessions
                    .is_running(root)
                    .then(|| state.retry_status(root).cloned())
                    .flatten(),
                last_progress: state
                    .sessions
                    .is_running(root)
                    .then(|| state.last_progress(root))
                    .flatten(),
                session_id: Some(root.to_string()),
                task_id: None,
                log: None,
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
                && (visible(task)
                    || (task.kind.as_deref() != Some("shell")
                        && task
                            .session_id
                            .as_ref()
                            .is_some_and(|id| lineage.contains(id))))
        })
        .collect();
    tasks.sort_by(|left, right| {
        started(left)
            .total_cmp(&started(right))
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut cyclic = HashSet::new();
    tasks.retain(|task| {
        if task.kind.as_deref() == Some("shell") {
            return true;
        }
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
        let is_shell = task.kind.as_deref() == Some("shell");
        let (input, output) = if is_shell {
            (None, None)
        } else {
            task_usage(state, task)
        };
        let session_id = (!is_shell).then(|| task.session_id.clone()).flatten();
        let model = if is_shell {
            None
        } else {
            task.model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    session_id
                        .as_deref()
                        .and_then(|id| session_model(state, id))
                })
        };
        out.push(AgentRow {
            kind: if is_shell {
                RowKind::Shell
            } else {
                RowKind::Agent
            },
            name: if is_shell {
                "$".to_owned()
            } else {
                task_name(task)
            },
            resumed: task.kind.as_deref() == Some("resumed"),
            title: task.title.clone(),
            model,
            status: task.status,
            started: task.time.started,
            completed: task.time.completed,
            input,
            output,
            activity: session_id
                .as_deref()
                .filter(|_| live(task.status))
                .and_then(|session_id| activity(state, session_id)),
            retry: session_id
                .as_deref()
                .filter(|_| task.status == TaskStatus::Running)
                .and_then(|session_id| state.retry_status(session_id).cloned()),
            last_progress: session_id
                .as_deref()
                .filter(|_| task.status == TaskStatus::Running)
                .and_then(|session_id| state.last_progress(session_id)),
            session_id: session_id.clone(),
            task_id: Some(task.id.clone()),
            log: task.log.clone(),
            current: session_id.as_deref() == state.active_session(),
            branch: indent.map_or_else(String::new, |indent| {
                format!("{indent}{}", Theme::default().tree_branch(!last, true))
            }),
        });
        if let Some(session_id) = session_id
            .as_ref()
            .filter(|id| !cyclic.contains(id.as_str()))
        {
            let nested = indent.map_or_else(String::new, |indent| {
                format!("{indent}{}", Theme::default().tree_branch(!last, false))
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
/// focused, scrolled minimally to keep a focused row in view.
pub fn window(panel: &AgentPanel, focus: Option<usize>, scroll: Option<usize>) -> Range<usize> {
    let count = panel.agents.len();
    let room = usize::from(AGENT_ROWS) - 2;
    let max_start = count.saturating_sub(room);
    if let Some(scroll) = scroll {
        let mut start = scroll.min(max_start);
        if let Some(focus) = focus.filter(|focus| *focus < count) {
            if focus < start {
                start = focus;
            } else if focus >= start + room {
                start = (focus + 1).saturating_sub(room);
            }
        }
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
    let hidden = panel.agents.len() - shown.len();
    let panel_focused = focus.is_some();
    let mut lines: Vec<_> = panel.agents[shown.clone()]
        .iter()
        .zip(shown)
        .map(|(agent, index)| {
            row(
                agent,
                focus == Some(index),
                panel_focused,
                now,
                width,
                theme,
            )
        })
        .collect();
    let mut summary = Vec::new();
    if hidden > 0 {
        summary.push(format!("+{hidden} more"));
    }
    let move_hint = format!("{}{} move", theme.up(), theme.down());
    if let Some(idx) = focus {
        summary.push(move_hint.clone());
        let focused = &panel.agents[idx];
        if focused.session_id.is_some() {
            summary.push("enter open".to_string());
        } else if focused.kind == RowKind::Shell {
            summary.push("enter output".to_string());
        }
        if focused.stoppable().is_some() {
            summary.push("x stop".to_string());
        }
        summary.push("esc back".to_string());
    } else {
        summary.push(format!("{} select", theme.down()));
    }
    let room = usize::from(width.saturating_sub(MARGIN));
    let join_width = |parts: &[String], sep: &str| {
        2 + sep.len() * parts.len().saturating_sub(1)
            + parts.iter().map(|part| measure(part)).sum::<usize>()
    };
    let mut separator = "   ";
    for candidate in ["   ", "  ", " "] {
        separator = candidate;
        if join_width(&summary, separator) <= room {
            break;
        }
    }
    if join_width(&summary, separator) > room {
        for drop_label in ["x stop", move_hint.as_str(), "enter open", "enter output"] {
            if join_width(&summary, separator) <= room {
                break;
            }
            if let Some(pos) = summary.iter().position(|part| part == drop_label) {
                summary.remove(pos);
            }
        }
        if join_width(&summary, separator) > room && hidden > 0 && summary.len() > 1 {
            summary.remove(0);
        }
    }
    if width >= 2 * MARGIN {
        lines.push(clip_line(
            Line::from(Span::styled(
                format!("  {}", summary.join(separator)),
                theme.style(TextRole::Faint),
            )),
            width - MARGIN,
            theme,
        ));
    }
    lines.push(Line::default());
    lines
}

fn row(
    agent: &AgentRow,
    focused: bool,
    panel_focused: bool,
    now: f64,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let width = width.saturating_sub(MARGIN);
    if width < MARGIN {
        return Line::default();
    }
    let separator = "  ";
    let branch = if agent.branch.is_empty() {
        String::new()
    } else {
        theme.tree_prefix(&format!(
            "  {}",
            sanitise(&agent.branch).replace(['\n', '\t'], " ")
        ))
    };
    let running = live(agent.status);
    let is_shell = agent.kind == RowKind::Shell;
    let retrying = !is_shell && agent.status == TaskStatus::Running && agent.retry.is_some();
    let stalled_ms = (!is_shell && !retrying && agent.status == TaskStatus::Running)
        .then(|| {
            let since = agent.last_progress.or(agent.started)?;
            let quiet = elapsed_between(Some(since), Some(now))?;
            (quiet >= STALL_THRESHOLD_MS).then_some(quiet)
        })
        .flatten();
    let (mark, role) = match agent.status {
        TaskStatus::Running if is_shell => (theme.spinner(now), TextRole::CommandPrompt),
        TaskStatus::Running if retrying => (theme.spinner(now), TextRole::Waiting),
        TaskStatus::Running if stalled_ms.is_some() => (theme.bullet(), TextRole::Warning),
        TaskStatus::Running if agent.resumed => (theme.spinner(now), TextRole::ResumedRunning),
        TaskStatus::Running => (theme.spinner(now), TextRole::Running),
        TaskStatus::Waiting => (theme.bullet(), TextRole::Waiting),
        TaskStatus::Completed => (theme.check(), TextRole::Done),
        TaskStatus::Failed | TaskStatus::TimedOut => (theme.cross(), TextRole::Failed),
        TaskStatus::Cancelled => (theme.cross(), TextRole::Faint),
        TaskStatus::Pending | TaskStatus::Blocked | TaskStatus::Ready => {
            (theme.dotted(), TextRole::Queued)
        }
    };
    let show_arrow = if panel_focused {
        focused
    } else {
        agent.current
    };
    let mut spans = vec![
        Span::styled(
            if show_arrow {
                format!("{} ", theme.arrow())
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
    ];
    if is_shell {
        spans.push(Span::styled(
            "$ ",
            theme
                .style(TextRole::CommandPrompt)
                .add_modifier(Modifier::BOLD),
        ));
        let cmd = if !agent.title.trim().is_empty() {
            one_line(&agent.title).replace('\t', " ")
        } else {
            one_line(&agent.name).replace('\t', " ")
        };
        if agent.status == TaskStatus::Running {
            spans.extend(shimmer(&cmd, now, theme));
        } else {
            let cmd_style = if agent.status == TaskStatus::Cancelled {
                theme.style(TextRole::Faint)
            } else if running {
                theme.style(TextRole::InlineCode)
            } else {
                theme.style(TextRole::Dim)
            };
            spans.push(Span::styled(cmd, cmd_style));
        }
    } else {
        let name = one_line(&agent.name).replace('\t', " ");
        if agent.status == TaskStatus::Running && !retrying && stalled_ms.is_none() {
            spans.extend(shimmer(&name, now, theme));
        } else {
            spans.push(Span::styled(
                name,
                if agent.current {
                    theme.style(TextRole::Prompt).add_modifier(Modifier::BOLD)
                } else if stalled_ms.is_some() {
                    theme.style(TextRole::Warning).add_modifier(Modifier::BOLD)
                } else if running {
                    theme.style(TextRole::Primary).add_modifier(Modifier::BOLD)
                } else {
                    theme.style(TextRole::Dim)
                },
            ));
        }
        if width + MARGIN >= 56
            && let Some(raw_model) = agent.model.as_deref()
        {
            let clean = one_line(raw_model);
            let model = short_model(&clean);
            if !model.is_empty() {
                spans.push(Span::styled(separator, theme.style(TextRole::Faint)));
                spans.push(Span::styled(model.to_owned(), theme.style(TextRole::Faint)));
            }
        }
        for label in [
            agent.resumed.then_some("resumed"),
            (!agent.title.is_empty() && agent.title.trim() != agent.name).then_some(&agent.title),
        ]
        .into_iter()
        .flatten()
        {
            spans.push(Span::styled(separator, theme.style(TextRole::Faint)));
            spans.push(Span::styled(
                one_line(label).replace('\t', " "),
                theme.style(TextRole::Dim),
            ));
        }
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
    } else if let Some(retry) = &agent.retry
        && retrying
    {
        spans.push(Span::styled(
            format!("{separator}{}", retry_label(retry)),
            theme.style(TextRole::Waiting),
        ));
    } else if let Some(quiet_ms) = stalled_ms {
        let quiet = duration(quiet_ms.min(3_599_940_000.0));
        spans.push(Span::styled(
            format!("{separator}stalled {quiet}"),
            theme.style(TextRole::Warning),
        ));
    } else if let Some(activity) = &agent.activity {
        let label = one_line(&pending_tool_label(activity, theme)).replace('\t', " ");
        spans.push(Span::styled(separator, theme.style(TextRole::Faint)));
        if agent.status == TaskStatus::Running {
            spans.extend(shimmer(&label, now, theme));
        } else {
            spans.push(Span::styled(label, theme.style(TextRole::Faint)));
        }
    }
    let end = if running { Some(now) } else { agent.completed };
    let elapsed = elapsed_between(agent.started, end)
        .map(|ms| duration(ms.min(3_599_940_000.0)))
        .unwrap_or_default();
    let stats_spans: Vec<Span<'static>> = if is_shell {
        if width + MARGIN >= 40 {
            vec![
                Span::styled("bg", theme.style(TextRole::CommandPrompt)),
                Span::styled(
                    format!("{separator}{elapsed:>7}"),
                    theme.style(TextRole::Faint),
                ),
            ]
        } else {
            vec![Span::styled(
                format!("{elapsed:>7}"),
                theme.style(TextRole::Faint),
            )]
        }
    } else if width + MARGIN >= 40 {
        let format_count = |n| match n {
            Some(1_000_000_000..) => "1B+".to_string(),
            Some(n) => compact(n),
            None => "-".to_string(),
        };
        vec![Span::styled(
            format!(
                "{:>6} in {:>6} out{separator}{elapsed:>7}",
                format_count(agent.input),
                format_count(agent.output)
            ),
            theme.style(TextRole::Faint),
        )]
    } else {
        vec![Span::styled(
            format!("{elapsed:>7}"),
            theme.style(TextRole::Faint),
        )]
    };
    let stats_width: usize = stats_spans
        .iter()
        .map(|s| measure(s.content.as_ref()))
        .sum();
    let room = usize::from(width).saturating_sub(stats_width);
    if room <= 1 {
        return clip_line(Line::from(spans), width, theme);
    }
    let mut line = clip_line(Line::from(spans), room.saturating_sub(1) as u16, theme);
    let padding = room.saturating_sub(line.width());
    line.spans.push(Span::raw(" ".repeat(padding)));
    line.spans.extend(stats_spans);
    clip_line(line, width, theme)
}

fn retry_label(retry: &RetryStatus) -> String {
    match (retry.attempt, retry.of) {
        (Some(attempt), Some(of)) => format!("retrying {attempt}/{of}"),
        (Some(attempt), None) => format!("retrying #{attempt}"),
        (None, _) => "retrying".to_string(),
    }
}

pub fn spinner(now: f64, theme: Theme) -> &'static str {
    theme.spinner(now)
}

/// Reads at most the final 4 KiB of a background shell log file and returns
/// its newest non-empty line for quick inspection in the TUI.
pub fn tail_log(path: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const MAX_TAIL: u64 = 4096;
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(MAX_TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_TAIL).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| one_line(line).chars().take(160).collect())
}

/// The line above the composer while the active session works: a spinner, a
/// shimmering strip of model-written words on what it is doing, how long the
/// turn has run and how to stop it. Before the first words arrive, or with
/// `activity = false`, the strip is empty: the line never names a phase.
pub fn working(
    state: &AppState,
    now: f64,
    interrupt: &str,
    width: u16,
    theme: Theme,
) -> Option<Line<'static>> {
    let (label, waiting, since, hint) = if let Some(since) = state.starting_turn() {
        (String::new(), false, since, String::new())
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
        let (label, waiting) = match &state.retry_notice {
            Some((_, notice, _)) => (notice.text.clone(), true),
            None => (
                state.activity.get(session_id).cloned().unwrap_or_default(),
                false,
            ),
        };
        (
            label,
            waiting,
            since,
            format!("  {} interrupt", one_line(interrupt).replace('\t', " ")),
        )
    };
    let age = (now - since).max(0.0);
    let spinner_style = if waiting {
        theme.style(TextRole::Waiting)
    } else if let Some(color) = theme.plasma_color(((now.max(0.0) / 2800.0) % 1.0) as f32, 0.80) {
        ratatui::style::Style::default()
            .fg(color)
            .add_modifier(Modifier::BOLD)
    } else {
        theme.style(TextRole::Running).add_modifier(Modifier::BOLD)
    };
    let prefix = format!(" {} ", theme.spinner(now));
    let mut spans = vec![Span::styled(prefix.clone(), spinner_style)];
    let label = one_line(&label).replace('\t', " ");
    let bare_tail = format!("{}{hint}", duration(age));
    let tail = if label.is_empty() {
        bare_tail
    } else {
        let spaced_tail = format!("  {bare_tail}");
        let label_room = usize::from(width)
            .saturating_sub(measure(&prefix))
            .saturating_sub(measure(&spaced_tail));
        let overflow_width = grapheme_width(theme.overflow());
        if measure(&label) <= label_room || label_room > overflow_width {
            let room = u16::try_from(label_room).unwrap_or(u16::MAX);
            let clipped = if waiting {
                clip_line(
                    Line::from(Span::styled(label, theme.style(TextRole::Waiting))),
                    room,
                    theme,
                )
            } else {
                clip_line(Line::from(shimmer(&label, now, theme)), room, theme)
            };
            spans.extend(clipped.spans);
            spaced_tail
        } else {
            bare_tail
        }
    };
    spans.push(Span::styled(tail, theme.style(TextRole::Faint)));
    Some(clip_line(Line::from(spans), width, theme))
}

/// Dim text with a bright sweeping highlight (bold in mono).
pub(crate) fn shimmer(text: &str, now: f64, theme: Theme) -> Vec<Span<'static>> {
    use unicode_segmentation::UnicodeSegmentation;

    const SPEED: f64 = 55.0;
    const LEAD: usize = 4;
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    let cycle = graphemes.len() + 2 * LEAD;
    let head = ((now.max(0.0) / SPEED) % (cycle as f64)) as usize;
    let base_phase = ((now.max(0.0) / 3600.0) % 1.0) as f32;
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_style = None;
    for (index, grapheme) in graphemes.iter().enumerate() {
        let from_head = (index + LEAD).abs_diff(head);
        let style = match from_head {
            0 | 1 => match theme.plasma_color(base_phase + index as f32 * 0.03, 0.85) {
                Some(color) => ratatui::style::Style::default()
                    .fg(color)
                    .add_modifier(Modifier::BOLD),
                None => theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            },
            2 | 3 => match theme.plasma_color(base_phase + index as f32 * 0.03, 0.55) {
                Some(color) => ratatui::style::Style::default().fg(color),
                None => theme.style(TextRole::Primary),
            },
            _ => theme.style(TextRole::Dim),
        };
        if run_style != Some(style) {
            if let Some(done) = run_style.take() {
                spans.push(Span::styled(std::mem::take(&mut run), done));
            }
            run_style = Some(style);
        }
        run.push_str(grapheme);
    }
    if let Some(style) = run_style {
        spans.push(Span::styled(run, style));
    }
    spans
}

/// The child's newest activity: the model's words on it, else the tool it
/// is calling. `None` while it only thinks or writes, and before the child's
/// first step reaches the stream.
fn activity(state: &AppState, session_id: &str) -> Option<String> {
    if let Some(words) = state.activity.get(session_id) {
        return Some(words.clone());
    }
    let assistant = state
        .transcript
        .messages(session_id)
        .iter()
        .rev()
        .find_map(|message| match &message.kind {
            MessageKind::Assistant(assistant) => Some(assistant),
            _ => None,
        })?;
    assistant.content.iter().rev().find_map(|part| match part {
        AssistantPart::Tool(tool)
            if matches!(tool.status, ToolStatus::Running | ToolStatus::Streaming) =>
        {
            Some(tool.name.clone())
        }
        _ => None,
    })
}
