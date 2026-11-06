//! The workflow view, laid out the way Claude Code's `/workflows` detail is:
//! the run's name, description and agent count over two boxed panes, the
//! phases on the left and the selected phase's agents on the right. Opening
//! an agent puts its card in the right pane. Below 64 columns the panes stack.
//!
//! Every row is fitted to its column, so nothing wraps: titles and labels
//! truncate with an ellipsis and the time column stays right-aligned.

use crate::layout::{grapheme_width, measure};
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use crate::workflow::detail;
use plasma_protocol::WorkflowStatus;
use plasma_tui_core::{
    AgentRow, AgentStatus, AppState, PhaseGroup, PhaseStatus, StatusFilter, WorkflowLevel,
    WorkflowProjection, WorkflowView, chord_label, duration_text, elapsed_text, resume_in,
    token_count,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

/// Below this many body rows the header drops its gap and boxes drop rows.
const TIGHT_ROWS: usize = 15;
/// The narrowest content width that still shows two panes.
const TWO_PANE_WIDTH: usize = 64;
/// The widest the right-aligned time column grows.
const TIME_COLUMN: usize = 6;

/// The view's rows, exactly `rows` of them, and its key hint.
pub fn view(
    state: &AppState,
    width: u16,
    rows: usize,
    theme: Theme,
) -> Option<(Vec<Line<'static>>, Line<'static>)> {
    let view = state.workflow.view()?;
    let projection = state.workflow.projection_for(&view.run_id);
    let model = Model::new(state, &projection, view, usize::from(width), rows, theme);
    let mut lines = model.body();
    lines.truncate(rows.max(1));
    while lines.len() < rows {
        lines.push(Line::default());
    }
    Some((lines, model.footer()))
}

/// The largest scroll offset of the open agent card.
pub fn scroll_limit(state: &AppState, width: u16, rows: usize, theme: Theme) -> usize {
    let Some(view) = state.workflow.view() else {
        return 0;
    };
    if view.level != WorkflowLevel::Agent {
        return 0;
    }
    let projection = state.workflow.projection_for(&view.run_id);
    let model = Model::new(state, &projection, view, usize::from(width), rows, theme);
    model.card().map_or(0, |card| {
        card.lines.len().saturating_sub(model.card_viewport())
    })
}

struct Model<'a> {
    state: &'a AppState,
    projection: &'a WorkflowProjection,
    view: &'a WorkflowView,
    theme: Theme,
    now: f64,
    /// Content width.
    width: usize,
    rows: usize,
    tight: bool,
    active: bool,
    phase: usize,
    /// The selected phase's agents under the level's filter.
    agents: Vec<usize>,
    agent: usize,
}

impl<'a> Model<'a> {
    fn new(
        state: &'a AppState,
        projection: &'a WorkflowProjection,
        view: &'a WorkflowView,
        width: usize,
        rows: usize,
        theme: Theme,
    ) -> Self {
        let (phase, agent) = state.workflow.selection(projection).unwrap_or((0, 0));
        let filter = if view.level == WorkflowLevel::Phases {
            StatusFilter::All
        } else {
            view.filter
        };
        Self {
            state,
            projection,
            view,
            theme,
            now: state.connection.now(),
            width,
            rows,
            tight: rows < TIGHT_ROWS,
            active: projection.active(),
            phase,
            agents: projection.phase_agents(phase, filter),
            agent,
        }
    }

    fn group(&self) -> Option<&PhaseGroup> {
        self.projection.phases.get(self.phase)
    }

    fn agent_at(&self, position: usize) -> Option<&AgentRow> {
        self.agents
            .get(position)
            .and_then(|index| self.projection.agents.get(*index))
    }

    fn selected(&self) -> Option<&AgentRow> {
        if self.view.level == WorkflowLevel::Phases {
            return None;
        }
        self.agent_at(self.agent)
    }

    fn filter_label(&self) -> Option<&'static str> {
        if self.view.level == WorkflowLevel::Phases {
            return None;
        }
        self.view.filter.label()
    }

    /// Two panes' inner budget: the content width less the frame.
    fn inner(&self) -> usize {
        self.width.saturating_sub(9)
    }

    /// The narrow layouts' box content width.
    fn narrow(&self) -> usize {
        self.width.saturating_sub(6).max(12)
    }

    fn header_rows(&self) -> usize {
        if self.tight { 3 } else { 4 }
    }

    fn pane_viewport(&self) -> usize {
        self.rows.saturating_sub(self.header_rows() + 2).max(1)
    }

    fn card_box_viewport(&self) -> usize {
        self.rows.saturating_sub(self.header_rows() + 3).max(3)
    }

    /// The phase pane width and the agent pane width, when both fit.
    fn phase_panes(&self) -> Option<(usize, usize)> {
        let widest = self
            .projection
            .phases
            .iter()
            .enumerate()
            .map(|(index, phase)| {
                let count = count(phase);
                2 + measure(phase_glyph(phase, index, self.theme).0.as_str())
                    + 1
                    + measure(&phase.title)
                    + if count.is_empty() {
                        0
                    } else {
                        1 + measure(&count)
                    }
            })
            .max()
            .unwrap_or(0)
            .max(14);
        let left = widest.min(34).min(self.inner().saturating_sub(24)).max(12);
        let right = self.inner().saturating_sub(left);
        (self.width >= TWO_PANE_WIDTH && right >= 20).then_some((left, right))
    }

    /// The agent list width and the card width, when both fit.
    fn agent_panes(&self) -> Option<(usize, usize)> {
        let widest = self
            .agents
            .iter()
            .filter_map(|index| self.projection.agents.get(*index))
            .map(|agent| 4 + measure(&agent.title))
            .max()
            .unwrap_or(0)
            .max(14);
        let left = widest.min(30).min(self.inner().saturating_sub(30)).max(12);
        let right = self.inner().saturating_sub(left);
        (!self.projection.phases.is_empty() && self.width >= TWO_PANE_WIDTH && right >= 30)
            .then_some((left, right))
    }

    fn card_width(&self) -> usize {
        self.agent_panes().map_or(self.narrow(), |(_, right)| right)
    }

    fn card_viewport(&self) -> usize {
        if self.agent_panes().is_some() {
            self.pane_viewport()
        } else {
            self.card_box_viewport()
        }
    }

    fn card(&self) -> Option<detail::Card> {
        let agent = self.selected()?;
        let status = agent.status(self.active);
        let calls = self.state.workflow.detail(agent, &self.state.transcript);
        Some(detail::card(
            agent,
            &calls,
            status,
            self.view.expanded,
            self.card_width(),
            self.now,
            self.theme,
        ))
    }

    fn body(&self) -> Vec<Line<'static>> {
        if self.projection.phases.is_empty() {
            return vec![Line::from(Span::styled(
                " No agents yet.",
                self.theme.style(TextRole::Faint),
            ))];
        }
        let mut lines = self.header();
        if self.view.level == WorkflowLevel::Agent {
            let Some(card) = self.card() else {
                return lines;
            };
            let scroll = self
                .view
                .scroll
                .min(card.lines.len().saturating_sub(self.card_viewport()));
            match self.agent_panes() {
                Some((left, right)) => {
                    lines.extend(self.agent_two_pane(left, right, &card, scroll))
                }
                None => lines.extend(self.card_box(&card, scroll)),
            }
            return lines;
        }
        match self.phase_panes() {
            Some((left, right)) => lines.extend(self.phase_two_pane(left, right)),
            None => lines.extend(self.stacked()),
        }
        lines
    }

    /// The name, then the description beside the agent count and run time.
    fn header(&self) -> Vec<Line<'static>> {
        let run = self.projection.run.as_ref();
        let name = run.map_or_else(|| "workflow".to_string(), |run| run.workflow.clone());
        let resume = run.and_then(|run| self.state.workflow.resume_at(run));
        let subtext = match resume {
            Some(resume) => format!(
                "Paused · usage limit resets in {}",
                resume_in(self.now, resume)
            ),
            None => run
                .and_then(|run| self.state.workflow.description(run))
                .unwrap_or_default(),
        };
        let (done, total) = self.projection.totals();
        let suffix = match run.map(|run| run.status) {
            Some(WorkflowStatus::Completed) => " · done",
            Some(WorkflowStatus::Cancelled) => " · stopped",
            Some(WorkflowStatus::Paused) => " · paused",
            Some(WorkflowStatus::Failed) => " · failed",
            _ => "",
        };
        let stats = format!(
            "{done}/{total} {} · {}{suffix} ",
            plural(total, "agent"),
            elapsed_text(self.projection.elapsed(self.now))
        );
        // The leading space and at least one before the stats.
        let room = self.width.saturating_sub(measure(&stats) + 2);
        let subtext = truncate(&one_line(&sanitise(&subtext)), room, self.theme);
        let gap = self
            .width
            .saturating_sub(1 + measure(&subtext) + measure(&stats));
        let mut lines = vec![
            Line::from(Span::styled(
                self.theme.rule(1).repeat(self.width.max(1)),
                self.theme.style(TextRole::OverlayBorder),
            )),
            Line::from(Span::styled(
                format!(
                    " {}",
                    truncate(&sanitise(&name), self.width.saturating_sub(1), self.theme)
                ),
                self.theme
                    .style(TextRole::Title)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(vec![
                Span::styled(format!(" {subtext}"), self.theme.style(TextRole::Faint)),
                Span::raw(" ".repeat(gap)),
                Span::styled(stats, self.theme.style(TextRole::Faint)),
            ]),
        ];
        if !self.tight {
            lines.push(Line::default());
        }
        lines
    }

    /// Phases on the left, the selected phase's agents on the right.
    fn phase_two_pane(&self, left: usize, right: usize) -> Vec<Line<'static>> {
        let viewport = self.pane_viewport();
        let phases = &self.projection.phases;
        let phase_window = window(self.phase, phases.len(), viewport);
        let agent_window = window(self.agent, self.agents.len(), viewport);
        let label_width = label_width(self.agent_labels(), right.saturating_sub(4));
        let right_title = format!(
            "{} · {}",
            self.group().map_or("", |group| group.title.as_str()),
            agent_count(self.agents.len(), self.filter_label())
        );
        let mut lines = vec![self.border(
            true,
            (left, Some("Phases"), None),
            (right, Some(&right_title), None),
        )];
        for row in 0..viewport {
            let phase = phase_window.0 + row;
            let left_spans = if phase < phase_window.1 {
                self.phase_row(phase, left)
            } else {
                Vec::new()
            };
            let agent = agent_window.0 + row;
            let right_spans = if agent < agent_window.1 {
                self.agent_row(agent, right, label_width)
            } else if self.agents.is_empty() && row == 0 {
                vec![Span::styled(
                    self.empty_message(),
                    self.theme.style(TextRole::Faint),
                )]
            } else {
                Vec::new()
            };
            lines.push(self.pane_row(left_spans, left, right_spans, right));
        }
        lines.push(
            self.border(
                false,
                (
                    left,
                    None,
                    (phases.len() > viewport)
                        .then(|| scroll_tag(phase_window, phases.len(), self.theme)),
                ),
                (
                    right,
                    None,
                    (self.agents.len() > viewport)
                        .then(|| scroll_tag(agent_window, self.agents.len(), self.theme)),
                ),
            ),
        );
        lines
    }

    /// The phase's agents on the left, the open card on the right.
    fn agent_two_pane(
        &self,
        left: usize,
        right: usize,
        card: &detail::Card,
        scroll: usize,
    ) -> Vec<Line<'static>> {
        let viewport = self.pane_viewport();
        let agent_window = window(self.agent, self.agents.len(), viewport);
        let left_title = format!(
            "{} · {}",
            self.group().map_or("", |group| group.title.as_str()),
            agent_count(self.agents.len(), self.filter_label())
        );
        let right_title = self.selected().map(|agent| sanitise(&agent.title));
        let mut lines = vec![self.border(
            true,
            (left, Some(&left_title), None),
            (right, right_title.as_deref(), None),
        )];
        let end = card.lines.len().min(scroll + viewport);
        for row in 0..viewport {
            let agent = agent_window.0 + row;
            let left_spans = if agent < agent_window.1 {
                self.compact_agent_row(agent, left)
            } else {
                Vec::new()
            };
            let right_spans = if scroll + row < end {
                card.lines[scroll + row].spans.clone()
            } else {
                Vec::new()
            };
            lines.push(self.pane_row(left_spans, left, right_spans, right));
        }
        lines.push(
            self.border(
                false,
                (
                    left,
                    None,
                    (self.agents.len() > viewport)
                        .then(|| scroll_tag(agent_window, self.agents.len(), self.theme)),
                ),
                (
                    right,
                    None,
                    (card.lines.len() > viewport)
                        .then(|| scroll_tag((scroll, end), card.lines.len(), self.theme)),
                ),
            ),
        );
        lines
    }

    /// The card in its own box, for widths too narrow for two panes.
    fn card_box(&self, card: &detail::Card, scroll: usize) -> Vec<Line<'static>> {
        let width = self.narrow();
        let viewport = self.card_box_viewport();
        let mut lines = vec![self.top(width)];
        let position = format!(" · {}/{}", self.agent + 1, self.agents.len());
        let label = self
            .selected()
            .map(|agent| sanitise(&agent.title))
            .unwrap_or_default();
        lines.push(self.boxed(
            vec![
                Span::styled(
                    truncate(
                        &label,
                        width.saturating_sub(measure(&position)).max(1),
                        self.theme,
                    ),
                    self.theme
                        .style(TextRole::Selected)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(position, self.theme.style(TextRole::Faint)),
            ],
            width,
        ));
        let end = card.lines.len().min(scroll + viewport);
        for row in 0..viewport {
            let spans = if scroll + row < end {
                card.lines[scroll + row].spans.clone()
            } else {
                Vec::new()
            };
            lines.push(self.boxed(spans, width));
        }
        lines.push(
            self.bottom(
                width,
                (card.lines.len() > viewport)
                    .then(|| scroll_tag((scroll, end), card.lines.len(), self.theme)),
            ),
        );
        lines
    }

    /// The narrow layout: numbered phase rows, then the selected phase's
    /// agents in a box.
    fn stacked(&self) -> Vec<Line<'static>> {
        let phases = &self.projection.phases;
        let budget = self.rows.saturating_sub(if self.tight { 6 } else { 9 });
        let shown = budget.saturating_sub(3).max(1);
        let overflow = phases.len() > shown;
        let visible = if overflow {
            shown.saturating_sub(1).max(1)
        } else {
            phases.len()
        };
        let viewport = budget
            .saturating_sub(visible + usize::from(overflow))
            .max(1);
        let phase_window = window(self.phase, phases.len(), visible);
        let mut lines: Vec<Line<'static>> = (phase_window.0..phase_window.1)
            .map(|index| self.stacked_phase_row(index))
            .collect();
        if overflow {
            lines.push(Line::from(Span::styled(
                format!("  {}", scroll_tag(phase_window, phases.len(), self.theme)),
                self.theme.style(TextRole::Faint),
            )));
        }
        lines.extend(self.agents_box(viewport));
        lines
    }

    fn agents_box(&self, viewport: usize) -> Vec<Line<'static>> {
        let width = self.narrow();
        let mut lines = vec![self.top(width)];
        let title = self
            .group()
            .map(|group| sanitise(&group.title))
            .unwrap_or_default();
        let count = agent_count(self.agents.len(), self.filter_label());
        let title_style = self
            .theme
            .style(TextRole::Selected)
            .add_modifier(Modifier::BOLD);
        if self.tight {
            let tail = truncate(
                &format!(" · {count}"),
                width.saturating_sub(1).max(1),
                self.theme,
            );
            lines.push(self.boxed(
                vec![
                    Span::styled(
                        truncate(
                            &title,
                            width.saturating_sub(measure(&tail)).max(1),
                            self.theme,
                        ),
                        title_style,
                    ),
                    Span::styled(tail, self.theme.style(TextRole::Faint)),
                ],
                width,
            ));
        } else {
            lines.push(self.boxed(
                vec![Span::styled(
                    truncate(&title, width, self.theme),
                    title_style,
                )],
                width,
            ));
            lines.push(self.boxed(
                vec![Span::styled(
                    truncate(&count, width, self.theme),
                    self.theme.style(TextRole::Faint),
                )],
                width,
            ));
            lines.push(self.boxed(Vec::new(), width));
        }
        let agent_window = window(self.agent, self.agents.len(), viewport);
        if self.agents.is_empty() {
            lines.push(self.boxed(
                vec![Span::styled(
                    self.empty_message(),
                    self.theme.style(TextRole::Faint),
                )],
                width,
            ));
        }
        let label_width = label_width(self.agent_labels(), width.saturating_sub(5));
        for position in agent_window.0..agent_window.1 {
            let Some(agent) = self.agent_at(position) else {
                continue;
            };
            let selected = self.view.level == WorkflowLevel::Agents && position == self.agent;
            let mut spans = vec![pointer_span(selected, false, self.theme), Span::raw(" ")];
            spans.extend(self.agent_cells(agent, selected, width.saturating_sub(2), label_width));
            lines.push(self.boxed(spans, width));
        }
        let drawn = agent_window.1 - agent_window.0 + usize::from(self.agents.is_empty());
        for _ in drawn..viewport {
            lines.push(self.boxed(Vec::new(), width));
        }
        lines.push(
            self.bottom(
                width,
                (self.agents.len() > viewport)
                    .then(|| scroll_tag(agent_window, self.agents.len(), self.theme)),
            ),
        );
        lines
    }

    fn agent_labels(&self) -> usize {
        self.agents
            .iter()
            .filter_map(|index| self.projection.agents.get(*index))
            .map(|agent| measure(&sanitise(&agent.title)))
            .max()
            .unwrap_or(0)
    }

    fn empty_message(&self) -> String {
        if self
            .group()
            .is_some_and(|group| group.status == PhaseStatus::NotStarted)
        {
            return "Not started yet".to_string();
        }
        match self.filter_label() {
            Some(label) => format!("No {label} agents"),
            None => "No agents".to_string(),
        }
    }

    /// A phase row in the left pane: pointer, glyph, title, then the count
    /// right-aligned.
    fn phase_row(&self, index: usize, width: usize) -> Vec<Span<'static>> {
        let Some(phase) = self.projection.phases.get(index) else {
            return Vec::new();
        };
        let selected = index == self.phase;
        let pointer = if self.view.level == WorkflowLevel::Phases && selected {
            format!("{} ", self.theme.pointer())
        } else {
            "  ".to_string()
        };
        let (glyph, glyph_role) = phase_glyph(phase, index, self.theme);
        let count = count(phase);
        let used = measure(&pointer) + measure(&glyph) + 1;
        let reserve = if count.is_empty() {
            0
        } else {
            1 + measure(&count)
        };
        let title = truncate(
            &sanitise(&phase.title),
            width.saturating_sub(used + reserve).max(1),
            self.theme,
        );
        let gap = width.saturating_sub(used + measure(&title) + reserve);
        let selected_style = self.theme.style(TextRole::Selected);
        let title_style = if selected {
            selected_style
        } else if phase.status == PhaseStatus::NotStarted {
            self.theme.style(TextRole::Faint)
        } else {
            Style::default()
        };
        let mut spans = vec![
            Span::styled(pointer, selected_style),
            Span::styled(
                glyph,
                if selected {
                    selected_style
                } else {
                    self.theme.style(glyph_role)
                },
            ),
            Span::raw(" "),
            Span::styled(title, title_style),
            Span::raw(" ".repeat(gap)),
        ];
        if !count.is_empty() {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                count,
                if selected {
                    selected_style
                } else {
                    self.theme.style(TextRole::Faint)
                },
            ));
        }
        spans
    }

    /// A phase row of the narrow layout: label column of 17, then the count.
    fn stacked_phase_row(&self, index: usize) -> Line<'static> {
        const LABEL: usize = 17;
        let Some(phase) = self.projection.phases.get(index) else {
            return Line::default();
        };
        let selected = index == self.phase;
        let pointer = if selected { self.theme.pointer() } else { " " };
        let (glyph, glyph_role) = phase_glyph(phase, index, self.theme);
        let used = measure(pointer) + 1 + measure(&glyph) + 1;
        let title = truncate(
            &sanitise(&phase.title),
            LABEL.saturating_sub(used).max(1),
            self.theme,
        );
        let gap = LABEL.saturating_sub(used + measure(&title));
        let selected_style = self.theme.style(TextRole::Selected);
        let tone = if selected {
            selected_style
        } else {
            match phase.status {
                PhaseStatus::Done => self.theme.style(TextRole::Done),
                PhaseStatus::Failed => self.theme.style(TextRole::Failed),
                PhaseStatus::Running | PhaseStatus::NotStarted => self.theme.style(TextRole::Faint),
            }
        };
        let glyph_style = match phase.status {
            PhaseStatus::Done | PhaseStatus::Failed => tone,
            _ if selected => tone,
            _ => self.theme.style(glyph_role),
        };
        Line::from(vec![
            Span::styled(pointer.to_string(), selected_style),
            Span::raw(" "),
            Span::styled(glyph, glyph_style),
            Span::raw(" "),
            Span::styled(title, tone),
            Span::raw(" ".repeat(gap)),
            Span::styled(count(phase), tone),
        ])
    }

    /// An agent row in the right pane: pointer, glyph, label, then model,
    /// tokens and notes, with the time right-aligned.
    fn agent_row(&self, position: usize, width: usize, label_width: usize) -> Vec<Span<'static>> {
        let Some(agent) = self.agent_at(position) else {
            return Vec::new();
        };
        let selected = self.view.level == WorkflowLevel::Agents && position == self.agent;
        let mut spans = vec![pointer_span(selected, false, self.theme)];
        spans.extend(self.agent_cells(agent, selected, width.saturating_sub(1), label_width));
        spans
    }

    /// Glyph, label and the row tail for `width` columns after the pointer.
    fn agent_cells(
        &self,
        agent: &AgentRow,
        selected: bool,
        width: usize,
        label_width: usize,
    ) -> Vec<Span<'static>> {
        let status = agent.status(self.active);
        let (glyph, role) = status_glyph(status, self.theme);
        let label = truncate(&sanitise(&agent.title), label_width, self.theme);
        let pad = label_width.saturating_sub(measure(&label));
        let label_style = if selected {
            self.theme.style(TextRole::Selected)
        } else if agent.unsettled() {
            self.theme.style(TextRole::Faint)
        } else {
            Style::default()
        };
        let mut spans = vec![
            Span::styled(glyph, self.theme.style(role)),
            Span::raw(" "),
            Span::styled(format!("{label}{}", " ".repeat(pad)), label_style),
            Span::raw(" "),
        ];
        spans.extend(self.row_tail(
            agent,
            status,
            selected,
            width.saturating_sub(label_width + 3),
        ));
        spans
    }

    /// An agent row in the agent level's list: pointer, glyph and label.
    fn compact_agent_row(&self, position: usize, width: usize) -> Vec<Span<'static>> {
        let Some(agent) = self.agent_at(position) else {
            return Vec::new();
        };
        let selected = position == self.agent;
        let (glyph, role) = status_glyph(agent.status(self.active), self.theme);
        let label_style = if selected {
            self.theme.style(TextRole::Selected)
        } else if agent.unsettled() {
            self.theme.style(TextRole::Faint)
        } else {
            Style::default()
        };
        vec![
            pointer_span(selected, true, self.theme),
            Span::styled(glyph, self.theme.style(role)),
            Span::raw(" "),
            Span::styled(
                truncate(
                    &sanitise(&agent.title),
                    width.saturating_sub(4).max(1),
                    self.theme,
                ),
                label_style,
            ),
        ]
    }

    /// `model · stats` then the time, right-aligned, exactly `width` wide.
    fn row_tail(
        &self,
        agent: &AgentRow,
        status: AgentStatus,
        selected: bool,
        width: usize,
    ) -> Vec<Span<'static>> {
        if width == 0 {
            return Vec::new();
        }
        let mut model = agent.model_label().unwrap_or_default();
        let mut notes: Vec<String> = Vec::new();
        if agent.isolation.is_some() {
            notes.push("worktree".to_string());
        }
        if let Some(tokens) = agent.tokens() {
            notes.push(format!("{} tok", token_count(tokens)));
        }
        if let Some(idle) = agent.idle(status, self.now) {
            notes.push(format!("idle {}", duration_text(idle)));
        }
        match status {
            AgentStatus::Queued => notes.push("queued".to_string()),
            AgentStatus::Interrupted => notes.push("stopped".to_string()),
            AgentStatus::Skipped => notes.push("skipped".to_string()),
            AgentStatus::Blocked => notes.push("blocked".to_string()),
            AgentStatus::Failed => notes.push("failed".to_string()),
            AgentStatus::Running | AgentStatus::Done => {}
        }
        let mut stats = notes.join(" · ");
        let time = agent
            .duration(status, self.now)
            .map(elapsed_text)
            .map(|time| {
                let time = truncate(&time, width, self.theme);
                let pad = TIME_COLUMN.min(width).saturating_sub(measure(&time));
                format!("{}{time}", " ".repeat(pad))
            })
            .unwrap_or_default();
        let room = if time.is_empty() {
            width
        } else {
            width.saturating_sub(measure(&time) + 1)
        };
        let separator = |left: &str, right: &str| {
            if !left.is_empty() && !right.is_empty() {
                3
            } else {
                0
            }
        };
        if measure(&model) + separator(&model, &stats) + measure(&stats) > room {
            let left = room.saturating_sub(measure(&model) + separator(&model, &stats));
            stats = fit_or_empty(&stats, left, self.theme);
            if measure(&model) + separator(&model, &stats) + measure(&stats) > room {
                let left = room.saturating_sub(measure(&stats) + separator(&model, &stats));
                model = fit_or_empty(&model, left, self.theme);
            }
        }
        let middle = if !model.is_empty() && !stats.is_empty() {
            " · "
        } else {
            ""
        };
        let gap = width
            .saturating_sub(measure(&model) + measure(middle) + measure(&stats) + measure(&time));
        let style = if selected {
            self.theme.style(TextRole::Selected)
        } else {
            self.theme.style(TextRole::Faint)
        };
        vec![
            Span::styled(model, style),
            Span::styled(middle.to_string(), style),
            Span::styled(stats, style),
            Span::raw(" ".repeat(gap)),
            Span::styled(time, style),
        ]
    }

    /// `╭ left ──┬ right ──╮`, or the bottom edge with its scroll tags. Each
    /// side is its width, title and tag.
    fn border(
        &self,
        top: bool,
        left: (usize, Option<&str>, Option<String>),
        right: (usize, Option<&str>, Option<String>),
    ) -> Line<'static> {
        let [top_left, top_right, bottom_left, bottom_right] = self.theme.corners();
        let [tee_down, tee_up] = self.theme.tees();
        let frame = self.theme.style(TextRole::OverlayBorder);
        let (start, middle, end) = if top {
            (top_left, tee_down, top_right)
        } else {
            (bottom_left, tee_up, bottom_right)
        };
        let mut spans = vec![Span::styled(format!(" {start}"), frame)];
        spans.extend(self.edge(left.0 + 2, left.1, left.2));
        spans.push(Span::styled(middle.to_string(), frame));
        spans.extend(self.edge(right.0 + 2, right.1, right.2));
        spans.push(Span::styled(end.to_string(), frame));
        Line::from(spans)
    }

    /// One pane's edge: ` title ` then the rule, then ` tag ` at the end.
    fn edge(&self, width: usize, title: Option<&str>, tag: Option<String>) -> Vec<Span<'static>> {
        let frame = self.theme.style(TextRole::OverlayBorder);
        let mut spans = Vec::new();
        let mut used = 0;
        if let Some(title) = title {
            let label = format!(
                " {} ",
                truncate(&sanitise(title), width.saturating_sub(2).max(1), self.theme)
            );
            used += measure(&label);
            spans.push(Span::styled(label, self.theme.style(TextRole::Primary)));
        }
        let tag = tag
            .map(|tag| {
                format!(
                    " {} ",
                    truncate(&tag, width.saturating_sub(used + 2), self.theme)
                )
            })
            .unwrap_or_default();
        let fill = width.saturating_sub(used + measure(&tag));
        spans.push(Span::styled(self.theme.rule(1).repeat(fill), frame));
        if !tag.is_empty() {
            spans.push(Span::styled(tag, self.theme.style(TextRole::Faint)));
        }
        spans
    }

    /// ` │ left │ right │`.
    fn pane_row(
        &self,
        left: Vec<Span<'static>>,
        left_width: usize,
        right: Vec<Span<'static>>,
        right_width: usize,
    ) -> Line<'static> {
        let frame = self.theme.style(TextRole::OverlayBorder);
        let pipe = self.theme.pipe();
        let mut spans = vec![Span::styled(format!(" {pipe} "), frame)];
        spans.extend(fit(left, left_width, self.theme));
        spans.push(Span::styled(format!(" {pipe} "), frame));
        spans.extend(fit(right, right_width, self.theme));
        spans.push(Span::styled(format!(" {pipe}"), frame));
        Line::from(spans)
    }

    /// ` │ content │` for the narrow boxes.
    fn boxed(&self, content: Vec<Span<'static>>, width: usize) -> Line<'static> {
        let frame = self.theme.style(TextRole::OverlayBorder);
        let pipe = self.theme.pipe();
        let mut spans = vec![Span::styled(format!(" {pipe} "), frame)];
        spans.extend(fit(content, width, self.theme));
        spans.push(Span::styled(format!(" {pipe}"), frame));
        Line::from(spans)
    }

    fn top(&self, width: usize) -> Line<'static> {
        let [top_left, top_right, _, _] = self.theme.corners();
        Line::from(Span::styled(
            format!(
                " {top_left}{}{top_right}",
                self.theme.rule(1).repeat(width + 2)
            ),
            self.theme.style(TextRole::OverlayBorder),
        ))
    }

    fn bottom(&self, width: usize, tag: Option<String>) -> Line<'static> {
        let [_, _, bottom_left, bottom_right] = self.theme.corners();
        let frame = self.theme.style(TextRole::OverlayBorder);
        let mut spans = vec![Span::styled(format!(" {bottom_left}"), frame)];
        spans.extend(self.edge(width + 2, None, tag));
        spans.push(Span::styled(bottom_right.to_string(), frame));
        Line::from(spans)
    }

    /// The key hint, in Claude Code's order.
    fn footer(&self) -> Line<'static> {
        let theme = self.theme;
        let run = self.projection.run.as_ref();
        let status = run.map(|run| run.status);
        let running = matches!(
            status,
            Some(WorkflowStatus::Running | WorkflowStatus::Waiting | WorkflowStatus::Queued)
        );
        let key = |id: &str, default: &str, verb: &str| {
            chord_label(self.state, id, default).map(|chord| format!("{chord} {verb}"))
        };
        let mut parts: Vec<String> = Vec::new();
        let arrows = format!("{}{}", theme.up(), theme.down());
        if self.view.level == WorkflowLevel::Agent {
            parts.push(format!("{arrows} agent"));
            if let Some(card) = self.card() {
                if card.lines.len() > self.card_viewport() {
                    parts.push("j/k scroll".to_string());
                }
                if card.expandable {
                    parts.push(format!(
                        "{} {}",
                        theme.enter(),
                        if self.view.expanded {
                            "collapse"
                        } else {
                            "expand"
                        }
                    ));
                }
            }
        } else if !self.projection.phases.is_empty() {
            parts.push(format!("{arrows} select"));
        }
        let agent_running = self
            .selected()
            .is_some_and(|agent| agent.status(self.active) == AgentStatus::Running);
        if agent_running {
            parts.extend(key("workflow.stop", "x", "stop"));
        }
        let unfinished = running || status == Some(WorkflowStatus::Paused);
        if unfinished && self.view.level == WorkflowLevel::Phases {
            parts.extend(key("workflow.stop", "x", "stop workflow"));
        }
        if agent_running && self.selected().is_some_and(|agent| agent.task_id.is_some()) {
            parts.extend(key("workflow.restart", "r", "restart"));
        }
        if running {
            parts.extend(key("workflow.pause", "p", "pause"));
        } else if status == Some(WorkflowStatus::Paused) {
            parts.extend(key("workflow.pause", "p", "resume"));
        }
        if self.view.level == WorkflowLevel::Agents {
            let verb = match self.view.filter.label() {
                Some(label) => format!("filter: {label}"),
                None => "filter".to_string(),
            };
            parts.extend(key("workflow.filter", "f", &verb));
        }
        parts.push("esc back".to_string());
        if run.is_some_and(|run| run.path.is_some()) {
            parts.extend(key("workflow.save", "s", "save"));
        }
        Line::from(Span::styled(
            format!(" {}", parts.join(&format!(" {} ", theme.separator()))),
            theme.style(TextRole::Faint).add_modifier(Modifier::ITALIC),
        ))
    }
}

/// The phase glyph: a tick when done, a cross when failed, else its number.
fn phase_glyph(phase: &PhaseGroup, index: usize, theme: Theme) -> (String, TextRole) {
    match phase.status {
        PhaseStatus::Done => (theme.tick().to_string(), TextRole::Done),
        PhaseStatus::Failed => (theme.heavy_cross().to_string(), TextRole::Failed),
        PhaseStatus::Running | PhaseStatus::NotStarted => {
            ((index + 1).to_string(), TextRole::Faint)
        }
    }
}

/// An agent's glyph and its colour.
pub fn status_glyph(status: AgentStatus, theme: Theme) -> (String, TextRole) {
    match status {
        AgentStatus::Done => (theme.tick().to_string(), TextRole::Done),
        AgentStatus::Failed => (theme.heavy_cross().to_string(), TextRole::Failed),
        AgentStatus::Skipped => (theme.heavy_cross().to_string(), TextRole::Faint),
        AgentStatus::Blocked => (theme.heavy_cross().to_string(), TextRole::Blocked),
        AgentStatus::Queued | AgentStatus::Interrupted => {
            (theme.dotted().to_string(), TextRole::Faint)
        }
        AgentStatus::Running => (theme.dot().to_string(), TextRole::Faint),
    }
}

fn pointer_span(selected: bool, spaced: bool, theme: Theme) -> Span<'static> {
    let text = match (selected, spaced) {
        (true, true) => format!("{} ", theme.pointer()),
        (true, false) => theme.pointer().to_string(),
        (false, true) => "  ".to_string(),
        (false, false) => " ".to_string(),
    };
    Span::styled(text, theme.style(TextRole::Selected))
}

/// `done/total`, or nothing for a phase with no agents.
fn count(phase: &PhaseGroup) -> String {
    if phase.total == 0 {
        return String::new();
    }
    format!("{}/{}", phase.done, phase.total)
}

/// `N agents`, or `showing N <filter>` under a filter.
fn agent_count(count: usize, filter: Option<&str>) -> String {
    match filter {
        Some(filter) => format!("showing {count} {filter}"),
        None => format!("{count} {}", plural(count as u32, "agent")),
    }
}

fn plural(count: u32, word: &str) -> String {
    if count == 1 {
        word.to_string()
    } else {
        format!("{word}s")
    }
}

/// The label column: wide enough for the longest label, between 12 and 40
/// columns, leaving the tail room for a model, tokens and the time.
fn label_width(widest: usize, width: usize) -> usize {
    let limit = 40.min(width.saturating_sub(30).max(22)).min(
        width
            .min(width.saturating_sub(TIME_COLUMN + 1).max(12))
            .max(4),
    );
    widest.max(12).min(limit)
}

/// The visible window `(from, to)` that keeps `selected` in view.
fn window(selected: usize, total: usize, viewport: usize) -> (usize, usize) {
    if total <= viewport {
        return (0, total);
    }
    let from = selected.saturating_sub(viewport / 2).min(total - viewport);
    (from, from + viewport)
}

/// `↑ 3–20 of 42 ↓`.
fn scroll_tag(window: (usize, usize), total: usize, theme: Theme) -> String {
    let up = if window.0 > 0 { theme.up() } else { " " };
    let down = if window.1 < total { theme.down() } else { " " };
    format!(
        "{up} {}{}{} of {total} {down}",
        window.0 + 1,
        theme.range(),
        window.1
    )
}

/// Truncate to `width` columns with a trailing ellipsis.
pub fn truncate(text: &str, width: usize, theme: Theme) -> String {
    if measure(text) <= width {
        return text.to_string();
    }
    let ellipsis = theme.ellipsis();
    if width <= measure(ellipsis) {
        return ellipsis.to_string();
    }
    let keep = width - measure(ellipsis);
    let mut out = String::new();
    let mut used = 0;
    for grapheme in text.graphemes(true) {
        let cells = grapheme_width(grapheme);
        if used + cells > keep {
            break;
        }
        out.push_str(grapheme);
        used += cells;
    }
    out.push_str(ellipsis);
    out
}

fn fit_or_empty(text: &str, width: usize, theme: Theme) -> String {
    if width == 0 {
        return String::new();
    }
    truncate(text, width, theme)
}

/// Spans cut to `width` columns, the cut span ending in an ellipsis, then
/// padded to exactly `width`.
pub fn fit(spans: Vec<Span<'static>>, width: usize, theme: Theme) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut used = 0;
    for span in spans {
        let cells = measure(&span.content);
        if used + cells > width {
            let room = width - used;
            if room > 0 {
                let text = truncate(&span.content, room, theme);
                used += measure(&text);
                out.push(Span::styled(text, span.style));
            }
            break;
        }
        used += cells;
        out.push(span);
    }
    if used < width {
        out.push(Span::raw(" ".repeat(width - used)));
    }
    out
}

/// The plain text of a line, for snapshot tests and the fit check.
pub fn plain(line: &Line<'static>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}
