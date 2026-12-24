use crate::layout::{clip_line, compact, duration, grapheme_width, measure};
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use crate::transcript::{elapsed_between, finished, pending_tool_label};
use plasma_protocol::{CompactionState, TaskInfo, TaskStatus, TokenUsage};
use plasma_tui_core::footer::{count, input_tokens};
use plasma_tui_core::{
    AppState, Assistant, AssistantPart, MessageKind, RetryStatus, ToolPart, ToolStatus,
};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const MARGIN: u16 = 2;

pub const STALL_THRESHOLD_MS: f64 = 120_000.0;
const SILENCE_THRESHOLD_MS: f64 = 10_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Agent,
    Shell,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    pub kind: RowKind,
    pub name: String,
    pub title: String,
    pub model: Option<String>,
    pub status: TaskStatus,
    pub started: Option<f64>,
    pub completed: Option<f64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub activity: Option<String>,
    pub retry: Option<RetryStatus>,
    pub last_progress: Option<f64>,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub log: Option<String>,
    pub branch: String,
    pub current: bool,
}

impl AgentRow {
    pub fn stoppable(&self) -> Option<&str> {
        let id = self.task_id.as_deref()?;
        (!finished(self.status)).then_some(id)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentPanel {
    pub agents: Vec<AgentRow>,
}

impl AgentPanel {
    pub fn preferred_rows(&self, limit: Option<usize>, width: u16) -> u16 {
        if self.agents.is_empty() || width < 2 * MARGIN {
            return 0;
        }
        let count = self.agents.len();
        u16::try_from(count.saturating_add(1).min(limit.unwrap_or(usize::MAX))).unwrap_or(u16::MAX)
    }

    fn visible_rows(&self, budget: u16, width: u16) -> usize {
        let budget = usize::from(budget);
        let overflow_hint = budget > 1 && self.agents.len() > budget && width >= 2 * MARGIN;
        budget - usize::from(overflow_hint)
    }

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

pub(crate) fn live(status: TaskStatus) -> bool {
    matches!(status, TaskStatus::Running | TaskStatus::Waiting)
}

fn queued(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Blocked
    )
}

fn visible(task: &TaskInfo) -> bool {
    !task.status.is_terminal()
}

pub fn panel(state: &AppState) -> AgentPanel {
    let Some(active) = state.active_session() else {
        return AgentPanel::default();
    };
    let mut root = active;
    let mut lineage = HashSet::new();
    while lineage.insert(root.to_string()) {
        let Some(parent) = state
            .task_parent(root)
            .filter(|parent| !lineage.contains(*parent))
        else {
            break;
        };
        root = parent;
    }
    let mut agents = Vec::new();
    let mut seen = HashSet::from([root.to_string()]);
    collect(state, root, None, &lineage, &mut seen, &mut agents);
    if !agents.is_empty() {
        let summary = state.sessions.get(root);
        let input = transcript_step_usage(state, root).map(input_tokens);
        agents.insert(
            0,
            AgentRow {
                kind: RowKind::Agent,
                name: "main".to_string(),
                title: summary
                    .and_then(|session| session.title.clone())
                    .unwrap_or_default(),
                model: session_model(state, root)
                    .or_else(|| (root == active).then(|| state.footer().model).flatten()),
                status: if state.sessions.is_running(root) {
                    TaskStatus::Running
                } else {
                    TaskStatus::Completed
                },
                started: state.turn_since(root),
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

fn collect(
    state: &AppState,
    parent: &str,
    indent: Option<&str>,
    lineage: &HashSet<String>,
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
            seen.insert(id.to_owned()) || (lineage.contains(id) && cyclic.insert(id))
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
            title: task.title.clone(),
            model,
            status: task.status,
            started: task.time.started.or_else(|| {
                (queued(task.status) && task.time.created > 0.0).then_some(task.time.created)
            }),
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
            collect(state, session_id, Some(&nested), lineage, seen, out);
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

pub fn window(
    panel: &AgentPanel,
    focus: Option<usize>,
    scroll: Option<usize>,
    budget: u16,
    width: u16,
) -> Range<usize> {
    let count = panel.agents.len();
    let room = panel.visible_rows(budget, width);
    if room == 0 {
        return 0..0;
    }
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
        .rposition(|agent| !agent.status.is_terminal())
        .map_or(count, |index| index + 1);
    let end = anchor.max(room.min(count));
    let start = end.saturating_sub(room);
    match focus.filter(|focus| *focus < count) {
        Some(focus) if focus < start => focus..count.min(focus + room),
        Some(focus) if focus >= end => (focus + 1).saturating_sub(room)..focus + 1,
        _ => start..end,
    }
}

pub fn panel_lines(
    panel: &AgentPanel,
    focus: Option<usize>,
    scroll: Option<usize>,
    budget: u16,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let shown = window(panel, focus, scroll, budget, width);
    panel_lines_in(panel, focus, shown, budget, now, width, theme)
}

pub fn panel_lines_in(
    panel: &AgentPanel,
    focus: Option<usize>,
    shown: Range<usize>,
    budget: u16,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    if shown.is_empty() {
        return Vec::new();
    }
    let focus = focus.filter(|focus| shown.contains(focus));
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
    if lines.len() == usize::from(budget) || width < 2 * MARGIN {
        return lines;
    }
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
    lines.push(clip_line(
        Line::from(Span::styled(
            format!("  {}", summary.join(separator)),
            theme.style(TextRole::Faint),
        )),
        width - MARGIN,
        theme,
    ));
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
        TaskStatus::Running => (theme.spinner(now), TextRole::Running),
        TaskStatus::Waiting => (theme.bullet(), TextRole::Waiting),
        TaskStatus::Completed => (theme.check(), TextRole::Done),
        TaskStatus::Failed | TaskStatus::TimedOut => (theme.cross(), TextRole::Failed),
        TaskStatus::Cancelled => (theme.cross(), TextRole::Faint),
        TaskStatus::Pending | TaskStatus::Blocked | TaskStatus::Ready if is_shell => {
            (theme.dotted(), TextRole::Waiting)
        }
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
            one_line(&agent.title)
        } else {
            one_line(&agent.name)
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
        let name = one_line(&agent.name);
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
        if !agent.title.is_empty() && agent.title.trim() != agent.name {
            spans.push(Span::styled(separator, theme.style(TextRole::Faint)));
            spans.push(Span::styled(
                one_line(&agent.title),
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
        let label = if is_shell {
            format!("queued {} resources", theme.separator())
        } else if agent.status == TaskStatus::Blocked {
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
        let label = one_line(&pending_tool_label(activity, theme));
        spans.push(Span::styled(separator, theme.style(TextRole::Faint)));
        if agent.status == TaskStatus::Running {
            spans.extend(shimmer(&label, now, theme));
        } else {
            spans.push(Span::styled(label, theme.style(TextRole::Faint)));
        }
    }
    let end = if running || queued(agent.status) {
        Some(now)
    } else {
        agent.completed
    };
    let elapsed = elapsed_between(agent.started, end)
        .map(|ms| duration(ms.min(3_599_940_000.0)))
        .unwrap_or_default();
    let stats_spans: Vec<Span<'static>> = if is_shell {
        if width + MARGIN >= 40 {
            let mut s = vec![Span::styled("bg", theme.style(TextRole::CommandPrompt))];
            if !elapsed.is_empty() {
                s.push(Span::styled(
                    format!("{separator}{elapsed:>7}"),
                    theme.style(TextRole::Faint),
                ));
            }
            s
        } else if !elapsed.is_empty() {
            vec![Span::styled(
                format!("{elapsed:>7}"),
                theme.style(TextRole::Faint),
            )]
        } else {
            Vec::new()
        }
    } else if width + MARGIN >= 40 {
        let format_count = |n| match n {
            Some(1_000_000_000..) => "1B+".to_string(),
            Some(n) => compact(n),
            None => "-".to_string(),
        };
        let suffix = if elapsed.is_empty() {
            String::new()
        } else {
            format!("{separator}{elapsed:>7}")
        };
        vec![Span::styled(
            format!(
                "{:>6} in {:>6} out{suffix}",
                format_count(agent.input),
                format_count(agent.output)
            ),
            theme.style(TextRole::Faint),
        )]
    } else if !elapsed.is_empty() {
        vec![Span::styled(
            format!("{elapsed:>7}"),
            theme.style(TextRole::Faint),
        )]
    } else {
        Vec::new()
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

pub fn working(
    state: &AppState,
    now: f64,
    interrupt: &str,
    width: u16,
    theme: Theme,
) -> Option<Line<'static>> {
    let hint = format!("{} interrupt", one_line(interrupt));
    working_hint(state, now, &hint, width, theme)
}

pub fn working_hint(
    state: &AppState,
    now: f64,
    action_hint: &str,
    width: u16,
    theme: Theme,
) -> Option<Line<'static>> {
    let action_hint = one_line(action_hint);
    let (status, since, hint) = if let Some(since) = state.starting_turn() {
        let status = TurnStatus::new("starting", TextRole::Running);
        (status, since, String::new())
    } else {
        let session_id = state.active_session()?;
        if !state.sessions.is_running(session_id) {
            return None;
        }
        (
            turn_status(state, session_id, now, theme),
            state.turn_since(session_id).unwrap_or(now),
            if action_hint.is_empty() {
                String::new()
            } else {
                format!("  {action_hint}")
            },
        )
    };
    let waiting = status.role == TextRole::Waiting;
    let color_time = theme.motion_time(now).max(0.0);
    let spinner_style = if waiting {
        theme.style(TextRole::Waiting)
    } else if let Some(color) = theme.plasma_color(((color_time / 2800.0) % 1.0) as f32, 0.80) {
        ratatui::style::Style::default()
            .fg(color)
            .add_modifier(Modifier::BOLD)
    } else {
        theme.style(TextRole::Running).add_modifier(Modifier::BOLD)
    };
    let prefix = format!(" {} ", theme.spinner(now));
    let tail = format!("  {}{hint}", duration((now - since).max(0.0)));
    let room = usize::from(width)
        .saturating_sub(measure(&prefix))
        .saturating_sub(measure(&tail));
    let joint = format!(" {} ", theme.separator());
    let silence = status
        .silence
        .map(|quiet| format!("no output for {}", duration(quiet)))
        .filter(|text| measure(text) <= room);
    let label_room = room.saturating_sub(
        silence
            .as_ref()
            .map_or(0, |text| measure(&joint) + measure(text)),
    );
    let label = one_line(&status.label);
    let mut spans = vec![Span::styled(prefix, spinner_style)];
    if measure(&label) <= label_room || label_room > grapheme_width(theme.overflow()) {
        let label = if waiting {
            Line::from(Span::styled(label, theme.style(TextRole::Waiting)))
        } else {
            Line::from(shimmer(&label, now, theme))
        };
        let room = u16::try_from(label_room).unwrap_or(u16::MAX);
        spans.extend(clip_line(label, room, theme).spans);
        if silence.is_some() {
            spans.push(Span::styled(joint, theme.style(TextRole::Faint)));
        }
    }
    if let Some(silence) = silence {
        spans.push(Span::styled(silence, theme.style(TextRole::Warning)));
    }
    let tail = if spans.len() > 1 {
        tail.as_str()
    } else {
        tail.trim_start()
    };
    spans.push(Span::styled(tail.to_owned(), theme.style(TextRole::Faint)));
    Some(clip_line(Line::from(spans), width, theme))
}

pub fn finished_line(state: &AppState, width: u16, theme: Theme) -> Option<Line<'static>> {
    let (turn, end) = state.finished_turn()?;
    let mark = if end.succeeded {
        theme.check()
    } else {
        theme.cross()
    };
    let mut text = format!(" {mark} {}", duration((end.at - turn.started).max(0.0)));
    let calls = turn.calls.len();
    if calls > 0 {
        let noun = if calls == 1 { "tool" } else { "tools" };
        text.push_str(&format!(" {} {calls} {noun}", theme.separator()));
    }
    let line = Line::from(Span::styled(text, theme.style(TextRole::Faint)));
    Some(clip_line(line, width, theme))
}

struct TurnStatus {
    label: String,
    role: TextRole,
    silence: Option<f64>,
}

impl TurnStatus {
    fn new(label: impl Into<String>, role: TextRole) -> Self {
        Self {
            label: label.into(),
            role,
            silence: None,
        }
    }
}

fn turn_status(state: &AppState, session_id: &str, now: f64, theme: Theme) -> TurnStatus {
    if let Some((_, notice, _)) = &state.retry_notice {
        return TurnStatus::new(theme.chrome_text(&notice.text), TextRole::Waiting);
    }
    let assistant = newest_assistant(state, session_id);
    if let Some(queued) = assistant.and_then(|assistant| queued_tool(assistant, theme)) {
        return TurnStatus::new(queued, TextRole::Waiting);
    }
    if compacting(state, session_id) {
        return TurnStatus::new("compacting", TextRole::Running);
    }
    let since = state.turn_since(session_id);
    let current = assistant.filter(|assistant| since.is_none_or(|at| assistant.created >= at));
    let tool = current.and_then(live_tool);
    let role = match tool {
        Some(tool) if asking(tool) => TextRole::Waiting,
        _ => TextRole::Running,
    };
    let phrase = state.activity.get(session_id).cloned();
    TurnStatus {
        label: phrase.unwrap_or_else(|| phase_word(current, tool)),
        role,
        silence: state
            .last_progress(session_id)
            .filter(|_| tool.is_none())
            .map(|at| now - at)
            .filter(|quiet| *quiet >= SILENCE_THRESHOLD_MS),
    }
}

fn phase_word(assistant: Option<&Assistant>, tool: Option<&ToolPart>) -> String {
    let Some(assistant) = assistant else {
        return "starting".to_owned();
    };
    match (tool, assistant.content.last()) {
        (Some(tool), _) if asking(tool) => "waiting for you".to_owned(),
        (Some(tool), _) if tool.status == ToolStatus::Streaming => {
            format!("preparing {}", tool.name)
        }
        (Some(tool), _) => format!("running {}", tool.name),
        (None, Some(AssistantPart::Reasoning(_))) if assistant.completed.is_none() => {
            "thinking".to_owned()
        }
        (None, Some(AssistantPart::Text(_))) if assistant.completed.is_none() => {
            "writing".to_owned()
        }
        _ => {
            let provider = assistant
                .model
                .as_ref()
                .map(|model| model.provider_id.as_str())
                .filter(|provider| !provider.is_empty())
                .unwrap_or("the model");
            format!("waiting for {provider}")
        }
    }
}

fn asking(tool: &ToolPart) -> bool {
    tool.name == "question" && tool.status == ToolStatus::Running
}

fn compacting(state: &AppState, session_id: &str) -> bool {
    state
        .transcript
        .messages(session_id)
        .iter()
        .rev()
        .find_map(|message| match &message.kind {
            MessageKind::Compaction { status, .. } => Some(*status == CompactionState::Running),
            MessageKind::Assistant(_) => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

pub(crate) fn shimmer(text: &str, now: f64, theme: Theme) -> Vec<Span<'static>> {
    use unicode_segmentation::UnicodeSegmentation;

    const SPEED: f64 = 55.0;
    const LEAD: usize = 4;
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    let cycle = graphemes.len() + 2 * LEAD;
    let now = theme.motion_time(now).max(0.0);
    let head = ((now / SPEED) % (cycle as f64)) as usize;
    let base_phase = ((now / 3600.0) % 1.0) as f32;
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

fn newest_assistant<'a>(state: &'a AppState, session_id: &str) -> Option<&'a Assistant> {
    state
        .transcript
        .messages(session_id)
        .iter()
        .rev()
        .find_map(|message| match &message.kind {
            MessageKind::Assistant(assistant) => Some(assistant.as_ref()),
            _ => None,
        })
}

fn live_tool(assistant: &Assistant) -> Option<&ToolPart> {
    assistant.content.iter().rev().find_map(|part| match part {
        AssistantPart::Tool(tool)
            if matches!(tool.status, ToolStatus::Running | ToolStatus::Streaming) =>
        {
            Some(tool.as_ref())
        }
        _ => None,
    })
}

fn queued_tool(assistant: &Assistant, theme: Theme) -> Option<String> {
    assistant.content.iter().rev().find_map(|part| match part {
        AssistantPart::Tool(tool) if tool.status == ToolStatus::Running && tool.queued => {
            let label = match tool
                .queue_reason
                .as_deref()
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
            {
                Some(reason) => format!(
                    "queued {} {}",
                    theme.separator(),
                    theme.chrome_text(&one_line(reason))
                ),
                None => "queued for resources".to_string(),
            };
            Some(label)
        }
        _ => None,
    })
}

fn activity(state: &AppState, session_id: &str) -> Option<String> {
    if let Some(words) = state.activity.get(session_id) {
        return Some(words.clone());
    }
    live_tool(newest_assistant(state, session_id)?).map(|tool| tool.name.clone())
}
