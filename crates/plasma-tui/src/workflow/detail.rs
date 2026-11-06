//! An agent's card: its status and facts, then the Prompt, Activity and
//! Outcome sections. Long sections fold to their first lines until the card is
//! expanded.

use crate::layout::{measure, wrap_text};
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use crate::workflow::progress::{status_glyph, truncate};
use plasma_tui_core::{
    AgentDetail, AgentRow, AgentStatus, CallStatus, RowState, duration_text, token_count,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// Lines of a folded Prompt section.
const PROMPT_LINES: usize = 2;
/// Lines of a folded Outcome section.
const OUTCOME_LINES: usize = 20;
/// Calls a folded Activity section keeps, besides the running ones.
const RECENT_CALLS: usize = 3;
/// Output lines an expanded call shows.
const OUTPUT_LINES: usize = 6;
/// Child tasks a folded card lists.
const TASK_LINES: usize = 3;

/// The card's lines and whether expanding it would show more.
#[derive(Debug, Clone, Default)]
pub struct Card {
    pub lines: Vec<Line<'static>>,
    pub expandable: bool,
}

/// Build one agent's card at `width` columns.
pub fn card(
    agent: &AgentRow,
    detail: &AgentDetail,
    status: AgentStatus,
    expanded: bool,
    width: usize,
    now: f64,
    theme: Theme,
) -> Card {
    let text = width.saturating_sub(2).max(8);
    let mut lines = vec![status_line(agent, status, width, theme)];
    let stats = stats(agent, detail, status, now);
    if !stats.is_empty() {
        lines.push(dim(&truncate(&stats.join(" · "), width, theme), theme));
    }
    lines.push(Line::default());

    let prompt = match agent.prompt() {
        Some(prompt) => indented(&prompt, text, theme.style(TextRole::Faint)),
        None => vec![dim(
            &format!(
                "  {}",
                match status {
                    AgentStatus::Queued => "Available once the agent starts.",
                    AgentStatus::Running => "Not available yet (agent still running).",
                    _ => "Transcript not available.",
                }
            ),
            theme,
        )],
    };
    let mut expandable = section(
        &mut lines,
        "Prompt",
        prompt,
        PROMPT_LINES,
        expanded,
        width,
        theme,
    ) > 0;
    lines.push(Line::default());

    if !detail.tasks.is_empty() {
        expandable |= tasks(&mut lines, detail, expanded, width, theme);
        lines.push(Line::default());
    }

    if status != AgentStatus::Queued {
        expandable |= activity(&mut lines, detail, status, expanded, width, theme);
        lines.push(Line::default());
    }

    let outcome = outcome(agent, status, text, theme);
    expandable |= section(
        &mut lines,
        "Outcome",
        outcome,
        OUTCOME_LINES,
        expanded,
        width,
        theme,
    ) > 0;
    Card { lines, expandable }
}

/// `● Running · Opus 5.5 · general · attempt 2 (stalled)`.
fn status_line(agent: &AgentRow, status: AgentStatus, width: usize, theme: Theme) -> Line<'static> {
    let (glyph, role) = status_glyph(status, theme);
    let mut meta: Vec<String> = Vec::new();
    meta.extend(agent.model_label());
    meta.extend(agent.agent.clone());
    if agent.isolation.is_some() {
        meta.push("worktree".to_string());
    }
    if agent.cached {
        meta.push("from resume journal".to_string());
    }
    meta.extend(agent.attempt_note());
    let head = measure(&glyph) + 1 + measure(status.name());
    let mut spans = vec![
        Span::styled(glyph, theme.style(role)),
        Span::raw(" "),
        Span::styled(
            status.name().to_string(),
            theme.style(role).add_modifier(Modifier::BOLD),
        ),
    ];
    if !meta.is_empty() {
        spans.push(Span::styled(
            truncate(
                &sanitise(&format!(" · {}", meta.join(" · "))),
                width.saturating_sub(head),
                theme,
            ),
            theme.style(TextRole::Faint),
        ));
    }
    Line::from(spans)
}

fn stats(agent: &AgentRow, detail: &AgentDetail, status: AgentStatus, now: f64) -> Vec<String> {
    let mut stats = Vec::new();
    if let Some(tokens) = agent.tokens() {
        stats.push(format!("{} tok", token_count(tokens)));
    }
    let calls = agent
        .tool_calls
        .unwrap_or(u32::try_from(detail.calls.len()).unwrap_or(u32::MAX));
    if calls > 0 {
        stats.push(format!(
            "{calls} {}",
            if calls == 1 {
                "tool call"
            } else {
                "tool calls"
            }
        ));
    }
    if let Some(duration) = agent.duration(status, now) {
        stats.push(duration_text(duration));
    }
    if status == AgentStatus::Queued {
        stats.push(format!("waiting {}", duration_text(now - agent.queued)));
    }
    if let Some(idle) = agent.idle(status, now) {
        stats.push(format!("idle {}", duration_text(idle)));
    }
    stats
}

/// A titled section folded to `collapsed` lines. Returns how many lines the
/// fold hides; a fold hides at least two lines or none.
fn section(
    lines: &mut Vec<Line<'static>>,
    title: &str,
    body: Vec<Line<'static>>,
    collapsed: usize,
    expanded: bool,
    width: usize,
    theme: Theme,
) -> usize {
    let extra = body.len().saturating_sub(collapsed);
    let hidden = if extra >= 2 { extra } else { 0 };
    let mut header = vec![heading(title, theme)];
    if hidden > 0 {
        let tag = if expanded {
            format!(" · {} lines", body.len())
        } else {
            format!(" · {} lines · {} expand", body.len(), theme.enter())
        };
        header.push(Span::styled(
            truncate(&tag, width.saturating_sub(measure(title)), theme),
            theme.style(TextRole::Faint),
        ));
    }
    lines.push(Line::from(header));
    let shown = if expanded || hidden == 0 {
        body.len()
    } else {
        collapsed
    };
    lines.extend(body.into_iter().take(shown));
    if !expanded && hidden > 0 {
        lines.push(dim(
            &format!(
                "  {} {hidden} more {}",
                theme.ellipsis(),
                if hidden == 1 { "line" } else { "lines" }
            ),
            theme,
        ));
    }
    hidden
}

/// The agent's own child tasks. Returns whether a fold hides some.
fn tasks(
    lines: &mut Vec<Line<'static>>,
    detail: &AgentDetail,
    expanded: bool,
    width: usize,
    theme: Theme,
) -> bool {
    let done = detail
        .tasks
        .iter()
        .filter(|task| task.state == RowState::Completed)
        .count();
    lines.push(Line::from(vec![
        heading("Tasks", theme),
        Span::styled(
            format!(" · {done}/{} done", detail.tasks.len()),
            theme.style(TextRole::Faint),
        ),
    ]));
    let rank = |state: RowState| match state {
        RowState::Running | RowState::Waiting => 0,
        RowState::Completed => 2,
        _ => 1,
    };
    let mut ordered: Vec<_> = detail.tasks.iter().collect();
    if !expanded {
        ordered.sort_by_key(|task| rank(task.state));
    }
    let shown = if expanded {
        ordered.len()
    } else {
        ordered.len().min(TASK_LINES)
    };
    for task in ordered.iter().take(shown) {
        let (glyph, role) = match task.state {
            RowState::Completed => (theme.tick(), TextRole::Done),
            RowState::Failed | RowState::TimedOut => (theme.heavy_cross(), TextRole::Failed),
            RowState::Running | RowState::Waiting => (theme.dot(), TextRole::Faint),
            _ => (theme.dotted(), TextRole::Faint),
        };
        let agent = task
            .agent
            .as_deref()
            .map(|agent| format!(" · {agent}"))
            .unwrap_or_default();
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(glyph.to_string(), theme.style(role)),
            Span::raw(" "),
            Span::styled(
                truncate(
                    &format!("{}{agent}", sanitise(&task.title)),
                    width.saturating_sub(4),
                    theme,
                ),
                theme.style(TextRole::Dim),
            ),
        ]));
    }
    let rest = &ordered[shown..];
    if !rest.is_empty() {
        let running = rest.iter().filter(|task| rank(task.state) == 0).count();
        let completed = rest.iter().filter(|task| rank(task.state) == 2).count();
        let pending = rest.len() - running - completed;
        lines.push(dim(
            &format!(
                "  {} +{running} in progress, {pending} pending, {completed} completed",
                theme.ellipsis()
            ),
            theme,
        ));
    }
    !rest.is_empty()
}

/// The child's tool calls: the last few and every running one, or all of
/// them with their output when expanded. Returns whether expanding shows more.
fn activity(
    lines: &mut Vec<Line<'static>>,
    detail: &AgentDetail,
    status: AgentStatus,
    expanded: bool,
    width: usize,
    theme: Theme,
) -> bool {
    let calls = &detail.calls;
    let first = calls.len().saturating_sub(RECENT_CALLS);
    let shown: Vec<usize> = (0..calls.len())
        .filter(|index| expanded || *index >= first || calls[*index].status == CallStatus::Running)
        .collect();
    let mut tag = String::new();
    if shown.len() < calls.len() {
        tag = format!(
            " · {}{} of {} tool calls",
            if shown.len() <= RECENT_CALLS {
                "last "
            } else {
                ""
            },
            shown.len(),
            calls.len()
        );
    }
    let expand = format!(" · {} expand", theme.enter());
    let room = width.saturating_sub(measure("Activity"));
    if !expanded && !calls.is_empty() && measure(&tag) + measure(&expand) <= room {
        tag.push_str(&expand);
    }
    let mut header = vec![heading("Activity", theme)];
    if !tag.is_empty() {
        header.push(Span::styled(
            truncate(&tag, room, theme),
            theme.style(TextRole::Faint),
        ));
    }
    lines.push(Line::from(header));
    if calls.is_empty() {
        lines.push(dim(
            if status == AgentStatus::Running {
                "  No tool calls yet."
            } else {
                "  No tool calls."
            },
            theme,
        ));
        return false;
    }
    for index in shown {
        let call = &calls[index];
        let (glyph, glyph_style, suffix) = match call.status {
            CallStatus::Running => (theme.dot(), theme.style(TextRole::Faint), " · running"),
            CallStatus::Ok => (theme.dot(), theme.style(TextRole::Done), ""),
            CallStatus::Error => (theme.dot(), theme.style(TextRole::Failed), " · error"),
        };
        let summary = call
            .detail
            .as_deref()
            .map(one_line)
            .filter(|detail| !detail.is_empty())
            .map(|detail| format!("({detail})"))
            .unwrap_or_default();
        let text_style = if call.status == CallStatus::Running {
            Style::default()
        } else {
            theme.style(TextRole::Faint)
        };
        let label = truncate(
            &sanitise(&format!("{}{summary}", call.name)),
            width.saturating_sub(4 + measure(suffix)),
            theme,
        );
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(glyph.to_string(), glyph_style),
            Span::raw(" "),
            Span::styled(label, text_style),
            Span::styled(
                suffix.to_string(),
                if call.status == CallStatus::Error {
                    theme.style(TextRole::Failed)
                } else {
                    theme.style(TextRole::Faint)
                },
            ),
        ]));
        if !expanded {
            continue;
        }
        let body = call.error.as_deref().or(call.output.as_deref());
        let Some(body) = body.filter(|body| !body.trim().is_empty()) else {
            continue;
        };
        let role = if call.error.is_some() {
            TextRole::Failed
        } else {
            TextRole::Faint
        };
        let wrapped = wrap_text(
            body,
            u16::try_from(width.saturating_sub(7).max(8)).unwrap_or(u16::MAX),
            theme.style(role),
        );
        let more = wrapped.len().saturating_sub(OUTPUT_LINES);
        for (row, line) in wrapped.into_iter().take(OUTPUT_LINES).enumerate() {
            let lead = if row == 0 {
                format!("    {}  ", theme.elbow())
            } else {
                "       ".to_string()
            };
            let mut spans = vec![Span::styled(lead, theme.style(TextRole::Faint))];
            spans.extend(line.spans);
            lines.push(Line::from(spans));
        }
        if more > 0 {
            lines.push(dim(
                &format!(
                    "       {} {more} more {}",
                    theme.ellipsis(),
                    if more == 1 { "line" } else { "lines" }
                ),
                theme,
            ));
        }
    }
    true
}

fn outcome(
    agent: &AgentRow,
    status: AgentStatus,
    width: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let note = match status {
        AgentStatus::Queued => Some("Waiting for an agent slot."),
        AgentStatus::Running => Some("Still running…"),
        AgentStatus::Interrupted => Some("The workflow stopped before this agent finished."),
        AgentStatus::Skipped => Some("Skipped by user."),
        AgentStatus::Failed | AgentStatus::Blocked | AgentStatus::Done => None,
    };
    if let Some(note) = note {
        return vec![dim(&format!("  {note}"), theme)];
    }
    if matches!(status, AgentStatus::Failed | AgentStatus::Blocked) {
        return indented(
            agent.error.as_deref().unwrap_or("failed"),
            width,
            theme.style(TextRole::Failed),
        );
    }
    match agent.outcome().filter(|text| !text.trim().is_empty()) {
        Some(text) => indented(&text, width, Style::default()),
        None => vec![dim("  (empty)", theme)],
    }
}

/// Wrapped text, every line indented by two columns.
fn indented(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    wrap_text(
        text.trim_end(),
        u16::try_from(width).unwrap_or(u16::MAX),
        style,
    )
    .into_iter()
    .map(|line| {
        let mut spans = vec![Span::raw("  ")];
        spans.extend(line.spans);
        Line::from(spans)
    })
    .collect()
}

fn heading(title: &str, theme: Theme) -> Span<'static> {
    Span::styled(
        title.to_string(),
        theme.style(TextRole::Faint).add_modifier(Modifier::BOLD),
    )
}

fn dim(text: &str, theme: Theme) -> Line<'static> {
    Line::from(Span::styled(text.to_string(), theme.style(TextRole::Faint)))
}
