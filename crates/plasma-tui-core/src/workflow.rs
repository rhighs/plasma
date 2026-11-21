//! Workflow state, its projection into phases and agents, the progress view
//! and launch consent.
//!
//! Steps arrive from two event families and tasks from a third, in no fixed
//! order. The projection joins a step with its task by `taskID` (falling back
//! to the task's `workflow.stepID` for the same run), lets the newest write
//! decide the displayed state, takes the attempt from the step, joins token and
//! cost usage from the child session and keeps the stall and waiting facts the
//! server derived at read time.
//!
//! Agents are grouped by the phase title each agent ran under, matched
//! against the declared phases by a case-insensitive prefix, with declared
//! phases the run has not reached
//! listed as not started. The view has three levels: phases, one phase's
//! agents and one agent's card. Consent lives here as a project → workflow →
//! script-digest map; the I/O edge loads and stores it, this module never
//! touches a file.

use crate::transcript::{BlockKind, ToolStatus, Transcript};
use plasma_protocol::{
    AttemptReason, TaskInfo, TaskIsolation, TaskStatus, TokenUsage, WorkflowDefinition,
    WorkflowDetail, WorkflowPhase, WorkflowRun, WorkflowSource, WorkflowStatus, WorkflowStep,
    WorkflowStepKind, WorkflowStepState,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Client defaults for the large-run warning: 25 agents or 1.5M projected
/// tokens. The server owns the projection; these thresholds are local policy.
pub const LARGE_RUN_AGENTS: u32 = 25;
pub const LARGE_RUN_TOKENS: u64 = 1_500_000;

/// A running agent counts as idle after this long without progress.
pub const IDLE_MS: f64 = 30_000.0;

/// The display state of a workflow row.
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
    Interrupted,
    #[default]
    Unknown,
}

impl RowState {
    /// The short label every workflow surface uses.
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pending => "queued",
            Self::Ready => "ready",
            Self::Blocked => "blocked",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Completed => "done",
            Self::Failed | Self::TimedOut => "failed",
            Self::Cancelled | Self::Interrupted => "cancelled",
            Self::Unknown => "unknown",
        }
    }

    /// Whether this state counts as settled.
    pub fn settled(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::TimedOut | Self::Cancelled | Self::Interrupted
        )
    }
}

/// An agent's status as the workflow view shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Queued,
    Running,
    Done,
    Failed,
    Skipped,
    Blocked,
    Interrupted,
}

impl AgentStatus {
    /// The order the status filter cycles through after `all`.
    pub const CYCLE: [AgentStatus; 7] = [
        Self::Running,
        Self::Queued,
        Self::Failed,
        Self::Done,
        Self::Skipped,
        Self::Blocked,
        Self::Interrupted,
    ];

    /// The name an agent card shows.
    pub fn name(self) -> &'static str {
        self.label()
    }

    /// The status filter label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "completed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Blocked => "blocked",
            Self::Interrupted => "stopped",
        }
    }
}

/// The agent filter of one phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusFilter {
    #[default]
    All,
    Only(AgentStatus),
}

impl StatusFilter {
    pub fn matches(self, status: AgentStatus) -> bool {
        match self {
            Self::All => true,
            Self::Only(only) => only == status,
        }
    }

    /// `None` for `all`, otherwise the status label.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Only(status) => Some(status.label()),
        }
    }

    /// The next filter after this one that at least one agent has, or `all`.
    pub fn next(self, present: &[AgentStatus]) -> Self {
        let order: Vec<StatusFilter> = std::iter::once(Self::All)
            .chain(AgentStatus::CYCLE.iter().copied().map(Self::Only))
            .collect();
        let start = order.iter().position(|filter| *filter == self).unwrap_or(0);
        (1..=order.len())
            .map(|step| order[(start + step) % order.len()])
            .find(|filter| match filter {
                Self::All => true,
                Self::Only(status) => present.contains(status),
            })
            .unwrap_or(Self::All)
    }
}

/// Cost and tokens attributed to one session.
#[derive(Debug, Clone, Default)]
pub struct SessionUsage {
    pub cost: f64,
    pub tokens: TokenUsage,
}

impl SessionUsage {
    /// Total tokens processed, including cached input and excluding duplicate reasoning.
    pub fn total_tokens(&self) -> u64 {
        crate::footer::context_tokens(&self.tokens)
    }
}

/// The thresholds that turn a run into a warned large run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LargeRunThresholds {
    pub agents: u32,
    pub tokens: u64,
}

impl Default for LargeRunThresholds {
    fn default() -> Self {
        Self {
            agents: LARGE_RUN_AGENTS,
            tokens: LARGE_RUN_TOKENS,
        }
    }
}

/// The live workflow line above the prompt rule.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLine {
    pub run_id: String,
    pub name: String,
    pub agents_done: u32,
    pub agents_total: u32,
    /// Some agent has not settled.
    pub running: bool,
    /// Some agent failed.
    pub failed: bool,
    pub started: f64,
    /// When the run stopped advancing: its completion, or its last write while
    /// paused. Elapsed time freezes here.
    pub ended: Option<f64>,
    /// When a provider asked the run to resume, rendered instead of elapsed.
    pub resume_at: Option<f64>,
    /// Replaces elapsed when the run crosses a threshold.
    pub warning: Option<String>,
}

/// Whether a phase's agents have started and how they settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseStatus {
    NotStarted,
    Running,
    Done,
    Failed,
}

/// One phase and the agents inside it.
#[derive(Debug, Clone)]
pub struct PhaseGroup {
    pub title: String,
    /// Indices into [`WorkflowProjection::agents`], in call order.
    pub agents: Vec<usize>,
    pub status: PhaseStatus,
    /// Agents that completed; failed agents are not done.
    pub done: u32,
    pub total: u32,
    pub tokens: u64,
}

/// One step projected with its task, phase and child-session usage.
#[derive(Debug, Clone)]
pub struct AgentRow {
    pub step_id: String,
    pub title: String,
    pub kind: WorkflowStepKind,
    /// 1-based `agent()` call order, when the server records it.
    pub index: Option<u32>,
    /// The phase title the agent ran under.
    pub group: Option<String>,
    /// Index into [`WorkflowProjection::phases`].
    pub phase: Option<usize>,
    pub state: RowState,
    pub attempt: u32,
    pub attempt_reason: Option<AttemptReason>,
    /// Runtime only: the server saw no progress for the stall window.
    pub stalled: bool,
    /// Runtime only: the provider asked this agent to wait.
    pub waiting_until: Option<f64>,
    pub task_id: Option<String>,
    pub session_id: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub isolation: Option<TaskIsolation>,
    pub usage: Option<SessionUsage>,
    pub tool_calls: Option<u32>,
    pub queued: f64,
    pub started: Option<f64>,
    pub ended: Option<f64>,
    pub last_progress: Option<f64>,
    pub cached: bool,
    pub skipped: bool,
    pub input: Option<Value>,
    pub result: Option<Value>,
    pub task_result: Option<String>,
    pub error: Option<String>,
}

impl AgentRow {
    /// Input plus output plus reasoning, when the child recorded usage.
    pub fn tokens(&self) -> Option<u64> {
        self.usage.as_ref().map(SessionUsage::total_tokens)
    }

    pub fn done(&self) -> bool {
        self.state == RowState::Completed
    }

    /// Settled without completing: failed, timed out or skipped.
    pub fn errored(&self) -> bool {
        matches!(self.state, RowState::Failed | RowState::TimedOut)
            || (self.skipped && self.state.settled())
    }

    /// Neither done nor errored: queued, running or stopped mid-run.
    pub fn unsettled(&self) -> bool {
        !self.done() && !self.errored()
    }

    /// The status the view shows. `active` is whether the run itself is still
    /// running; an unsettled agent of a stopped run shows as stopped.
    pub fn status(&self, active: bool) -> AgentStatus {
        if self.done() {
            return AgentStatus::Done;
        }
        if self.errored() {
            return if self.skipped {
                AgentStatus::Skipped
            } else {
                AgentStatus::Failed
            };
        }
        if !active || matches!(self.state, RowState::Cancelled | RowState::Interrupted) {
            return AgentStatus::Interrupted;
        }
        if self.started.is_none()
            && matches!(
                self.state,
                RowState::Pending | RowState::Ready | RowState::Blocked
            )
        {
            return AgentStatus::Queued;
        }
        AgentStatus::Running
    }

    /// How long the agent ran: settled agents to their end, running agents
    /// to `now`.
    pub fn duration(&self, status: AgentStatus, now: f64) -> Option<f64> {
        let started = self.started?;
        match (self.ended, status) {
            (Some(ended), _) => Some((ended - started).max(0.0)),
            (None, AgentStatus::Running) => Some((now - started).max(0.0)),
            _ => None,
        }
    }

    /// Seconds without progress, when a running agent has been quiet for at
    /// least [`IDLE_MS`].
    pub fn idle(&self, status: AgentStatus, now: f64) -> Option<f64> {
        if status != AgentStatus::Running {
            return None;
        }
        let quiet = now - self.last_progress?;
        (quiet >= IDLE_MS).then_some((quiet / 1000.0).floor() * 1000.0)
    }

    /// The model's short display name.
    pub fn model_label(&self) -> Option<String> {
        self.model.as_deref().map(model_label)
    }

    /// `attempt N (reason)` once the agent is past its first attempt.
    pub fn attempt_note(&self) -> Option<String> {
        if self.attempt <= 1 {
            return None;
        }
        let reason = match self.attempt_reason {
            Some(AttemptReason::Throttled) => "throttled",
            Some(AttemptReason::UserRetry) => "user retry",
            Some(AttemptReason::Stalled) | None => "stalled",
        };
        Some(format!("attempt {} ({reason})", self.attempt))
    }

    /// The prompt this step runs, when its input carries one.
    pub fn prompt(&self) -> Option<String> {
        let input = self.input.as_ref()?;
        for key in ["prompt", "command", "title"] {
            if let Some(value) = input.get(key).and_then(Value::as_str) {
                return Some(value.to_string());
            }
        }
        None
    }

    /// The agent's final reply: the task's result, or the step's.
    pub fn outcome(&self) -> Option<String> {
        if let Some(result) = &self.task_result {
            return Some(result.clone());
        }
        let value = self.result.as_ref()?;
        let value = value
            .get("data")
            .or_else(|| value.get("text"))
            .unwrap_or(value);
        Some(match value {
            Value::String(text) => text.clone(),
            Value::Null => return None,
            other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
        })
    }
}

/// The read model the workflow surfaces render.
#[derive(Debug, Clone, Default)]
pub struct WorkflowProjection {
    pub run: Option<WorkflowRun>,
    pub phases: Vec<PhaseGroup>,
    pub agents: Vec<AgentRow>,
}

impl WorkflowProjection {
    /// Whether the run is still running: its unsettled agents are live.
    pub fn active(&self) -> bool {
        self.run.as_ref().is_some_and(|run| running(run.status))
    }

    /// Completed agents and the agents the run has started or declared:
    /// the larger of the server's count and the agents seen.
    pub fn totals(&self) -> (u32, u32) {
        let done: u32 = self.phases.iter().map(|phase| phase.done).sum();
        let seen: u32 = self.phases.iter().map(|phase| phase.total).sum();
        let counted = self
            .run
            .as_ref()
            .and_then(|run| run.projection)
            .map_or(0, |projection| projection.agents);
        (done, counted.max(seen).max(done))
    }

    /// Run time: launch to completion, to the last write while paused, or to
    /// `now` while it runs.
    pub fn elapsed(&self, now: f64) -> f64 {
        let Some(run) = self.run.as_ref() else {
            return 0.0;
        };
        let end = run.time.completed.unwrap_or(if running(run.status) {
            now
        } else {
            run.time.updated
        });
        (end - run.time.created).max(0.0)
    }

    /// Total cost attributed through child sessions.
    pub fn cost(&self) -> f64 {
        self.agents
            .iter()
            .filter_map(|agent| agent.usage.as_ref())
            .map(|usage| usage.cost)
            .sum()
    }

    /// Token spend joined from the same child sessions.
    pub fn tokens(&self) -> u64 {
        self.agents
            .iter()
            .filter_map(AgentRow::tokens)
            .fold(0u64, u64::saturating_add)
    }

    /// The agents of one phase that pass a filter, in call order.
    pub fn phase_agents(&self, phase: usize, filter: StatusFilter) -> Vec<usize> {
        let active = self.active();
        self.phases
            .get(phase)
            .map(|group| {
                group
                    .agents
                    .iter()
                    .copied()
                    .filter(|index| {
                        self.agents
                            .get(*index)
                            .is_some_and(|agent| filter.matches(agent.status(active)))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The statuses at least one agent of a phase has.
    pub fn phase_statuses(&self, phase: usize) -> Vec<AgentStatus> {
        let active = self.active();
        self.phase_agents(phase, StatusFilter::All)
            .into_iter()
            .filter_map(|index| self.agents.get(index))
            .map(|agent| agent.status(active))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkflowLevel {
    /// The phase list beside the selected phase's agents.
    #[default]
    Phases,
    /// The selected phase's agents.
    Agents,
    /// One agent's card.
    Agent,
}

/// The workflow view's navigation state. Indices are clamped against the
/// projection when read, so a shrinking run never strands the selection.
#[derive(Debug, Clone)]
pub struct WorkflowView {
    pub run_id: String,
    pub level: WorkflowLevel,
    pub phase: usize,
    /// Position in the selected phase's filtered agents.
    pub agent: usize,
    pub filter: StatusFilter,
    /// Rows scrolled past at the top of the agent card.
    pub scroll: usize,
    /// The agent card shows every line of its sections.
    pub expanded: bool,
}

impl WorkflowView {
    fn new(run_id: String) -> Self {
        Self {
            run_id,
            level: WorkflowLevel::Phases,
            phase: 0,
            agent: 0,
            filter: StatusFilter::All,
            scroll: 0,
            expanded: false,
        }
    }

    fn reset_card(&mut self) {
        self.scroll = 0;
        self.expanded = false;
    }
}

/// Where a script is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaveScope {
    #[default]
    Project,
    Personal,
}

impl SaveScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Personal => "personal",
        }
    }

    /// The wire value `workflow.save` accepts.
    pub fn wire(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Personal => "global",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Project => Self::Personal,
            Self::Personal => Self::Project,
        }
    }
}

/// The save dialog, keyed by the run being saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveDialog {
    pub run_id: String,
    pub name: String,
    pub scope: SaveScope,
    pub error: Option<String>,
}

/// The answer to a launch consent prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Once,
    Always,
    Deny,
}

/// The launch consent dialog: phases, script and the digest an "always" answer
/// would record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDialog {
    pub session_id: String,
    pub workflow: String,
    pub project: String,
    pub input: Option<String>,
    pub phases: Vec<WorkflowPhase>,
    pub script: Option<String>,
    /// Why the script could not be read, shown in place of the script.
    pub script_error: Option<String>,
    pub digest: String,
    /// Rows scrolled past at the top; the renderer clamps it.
    pub scroll: usize,
}

/// A modal dialog over the progress view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowDialog {
    Save(SaveDialog),
    Approval(ApprovalDialog),
}

/// One recorded "launch without asking" fact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalEntry {
    pub project: String,
    pub workflow: String,
    pub digest: String,
}

/// Launch consent, keyed by project, then workflow. The stored value is the
/// script digest, so an edited script no longer matches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Approvals {
    entries: BTreeMap<String, BTreeMap<String, String>>,
}

impl Approvals {
    /// Whether this exact project, workflow and script were approved.
    pub fn allows(&self, project: &str, workflow: &str, digest: &str) -> bool {
        self.entries
            .get(project)
            .and_then(|workflows| workflows.get(workflow))
            .is_some_and(|saved| saved == digest)
    }

    /// Record an approval, replacing an older digest for the same workflow.
    pub fn grant(&mut self, project: &str, workflow: &str, digest: &str) {
        self.entries
            .entry(project.to_string())
            .or_default()
            .insert(workflow.to_string(), digest.to_string());
    }

    /// Remove one approval. Returns whether an entry was removed.
    pub fn revoke(&mut self, project: &str, workflow: &str) -> bool {
        self.entries
            .get_mut(project)
            .and_then(|workflows| workflows.remove(workflow))
            .is_some()
    }

    /// Every approval, ordered by project then workflow.
    pub fn entries(&self) -> Vec<ApprovalEntry> {
        self.entries
            .iter()
            .flat_map(|(project, workflows)| {
                workflows
                    .iter()
                    .map(move |(workflow, digest)| ApprovalEntry {
                        project: project.clone(),
                        workflow: workflow.clone(),
                        digest: digest.clone(),
                    })
            })
            .collect()
    }

    /// The approvals recorded for one project.
    pub fn for_project(&self, project: &str) -> Vec<ApprovalEntry> {
        self.entries()
            .into_iter()
            .filter(|entry| entry.project == project)
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.values().all(BTreeMap::is_empty)
    }
}

/// The SHA-256 of script text, as lowercase hex. An "always" approval skips
/// the dialog only for a script with this exact digest, and the server refuses
/// a start whose file no longer has it, so it must resist a crafted collision.
/// Digests from older clients (16 hex characters) never match one, so their
/// approvals ask again.
pub fn script_digest(script: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(script.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What an agent card adds to its row: the child's tool calls and the tasks
/// it started.
#[derive(Debug, Clone, Default)]
pub struct AgentDetail {
    pub calls: Vec<AgentCall>,
    pub tasks: Vec<AgentTask>,
}

/// Whether a tool call is still running and how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallStatus {
    Running,
    Ok,
    Error,
}

/// One tool call shown on an agent card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCall {
    pub name: String,
    pub detail: Option<String>,
    pub status: CallStatus,
    pub output: Option<String>,
    pub error: Option<String>,
}

/// One child task in agent detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTask {
    pub id: String,
    pub title: String,
    pub state: RowState,
    pub agent: Option<String>,
}

/// An accepted task checkpoint and the child's steps, keyed by event
/// position so a replayed step counts once.
#[derive(Debug, Clone, Default)]
struct StepUsage {
    seq: Option<u64>,
    totals: Option<TokenUsage>,
    steps: BTreeMap<u64, Option<TokenUsage>>,
}

fn token_counters(tokens: &TokenUsage) -> [f64; 5] {
    [
        tokens.input,
        tokens.output,
        tokens.reasoning,
        tokens.cache.read,
        tokens.cache.write,
    ]
}

/// Whether a task snapshot shows evidence of reported tokens on the existing
/// wire. With no local evidence, all-zero historical totals and a missing
/// latest-step token object cannot distinguish unreported usage from zero.
pub fn task_usage_reported(usage: &plasma_protocol::TaskUsage) -> bool {
    usage.last_step_tokens.is_some()
        || token_counters(&usage.tokens)
            .into_iter()
            .any(|count| count != 0.0)
}

/// Workflow state for the active session plus every run the client has seen.
#[derive(Debug, Clone, Default)]
pub struct WorkflowState {
    current: Option<String>,
    runs: BTreeMap<String, WorkflowRun>,
    steps: BTreeMap<String, Vec<WorkflowStep>>,
    tasks: BTreeMap<String, TaskInfo>,
    task_events: BTreeSet<String>,
    task_missed: BTreeSet<String>,
    // A delayed tree read cannot revive a disproved parent-child edge.
    detached: BTreeMap<String, BTreeSet<String>>,
    pub(crate) task_refresh_seen: BTreeSet<String>,
    usage: BTreeMap<String, SessionUsage>,
    step_usage: BTreeMap<String, StepUsage>,
    definitions: BTreeMap<String, Vec<WorkflowDefinition>>,
    live: Option<LiveLine>,
    view: Option<WorkflowView>,
    dialog: Option<WorkflowDialog>,
    approvals: Approvals,
    thresholds: LargeRunThresholds,
}

fn task_freshness(left: &TaskInfo, right: &TaskInfo) -> Ordering {
    match (left.attempt, right.attempt) {
        (Some(left), Some(right)) if left != right => left.cmp(&right),
        _ => left.time.updated.total_cmp(&right.time.updated),
    }
}

// These snapshots belong to the same child. Task timestamps do not order
// the journal reads that produced the usage.
fn merge_task_usage(
    previous: Option<plasma_protocol::TaskUsage>,
    incoming: Option<plasma_protocol::TaskUsage>,
) -> Option<plasma_protocol::TaskUsage> {
    let (mut previous, incoming) = match (previous, incoming) {
        (Some(previous), Some(incoming)) => (previous, incoming),
        (previous, incoming) => return incoming.or(previous),
    };
    match incoming.last_step_seq.cmp(&previous.last_step_seq) {
        Ordering::Less => return Some(previous),
        Ordering::Greater if previous.last_step_seq.is_some() => return Some(incoming),
        Ordering::Greater => {
            // A delayed checkpoint can cover less work than a legacy total.
            let old = token_counters(&previous.tokens);
            let new = token_counters(&incoming.tokens);
            return Some(if old.into_iter().zip(new).any(|(old, new)| new < old) {
                previous
            } else {
                incoming
            });
        }
        Ordering::Equal => {}
    }

    let old = token_counters(&previous.tokens);
    let new = token_counters(&incoming.tokens);
    if old.into_iter().zip(new).any(|(old, new)| new < old)
        || (task_usage_reported(&previous) && !task_usage_reported(&incoming))
        || old == new
    {
        if previous.last_step_seq.is_some() || old == new {
            previous.last_step_tokens = previous.last_step_tokens.or(incoming.last_step_tokens);
        }
        return Some(previous);
    }
    Some(incoming)
}

pub(crate) fn is_resumed_attachment(task: &TaskInfo) -> bool {
    task.kind.as_deref() == Some("resumed")
        && matches!(
            task.status,
            TaskStatus::Pending
                | TaskStatus::Blocked
                | TaskStatus::Ready
                | TaskStatus::Running
                | TaskStatus::Waiting
        )
}

impl WorkflowState {
    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub fn current_run(&self) -> Option<&WorkflowRun> {
        self.current
            .as_deref()
            .and_then(|run_id| self.runs.get(run_id))
    }

    pub fn live(&self) -> Option<&LiveLine> {
        self.live.as_ref()
    }

    /// Drop the live line. Reconnect and shutdown cannot vouch for progress.
    pub fn clear_live(&mut self) {
        self.live = None;
    }

    pub fn run(&self, run_id: &str) -> Option<&WorkflowRun> {
        self.runs.get(run_id)
    }

    /// Every run the client has seen, newest start first, so live updates
    /// never reorder the list.
    pub fn runs(&self) -> impl Iterator<Item = &WorkflowRun> {
        let mut runs: Vec<&WorkflowRun> = self.runs.values().collect();
        runs.sort_by(|left, right| {
            right
                .time
                .created
                .total_cmp(&left.time.created)
                .then_with(|| right.id.cmp(&left.id))
        });
        runs.into_iter()
    }

    /// Every definition read for one session.
    pub fn definitions(&self, session_id: &str) -> &[WorkflowDefinition] {
        self.definitions
            .get(session_id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn definition(&self, session_id: &str, name: &str) -> Option<&WorkflowDefinition> {
        self.definitions(session_id)
            .iter()
            .find(|definition| definition.name == name)
    }

    pub fn task(&self, task_id: &str) -> Option<&TaskInfo> {
        self.tasks.get(task_id)
    }

    /// Every task the client has seen.
    pub fn tasks(&self) -> impl Iterator<Item = &TaskInfo> {
        self.tasks.values()
    }

    pub(crate) fn resumed_task(&self, session_id: &str) -> Option<&TaskInfo> {
        self.tasks()
            .filter(|task| {
                task.session_id.as_deref() == Some(session_id) && is_resumed_attachment(task)
            })
            .max_by(|a, b| {
                a.time
                    .updated
                    .total_cmp(&b.time.updated)
                    .then_with(|| a.id.cmp(&b.id))
            })
    }

    /// An active task wins over the tree hint. A terminal task only disproves
    /// a hint for its own parent; a different parent may have resumed the child.
    pub(crate) fn resumed_parent<'a>(
        &'a self,
        session_id: &str,
        hint: Option<&'a str>,
    ) -> Option<&'a str> {
        if let Some(task) = self.resumed_task(session_id) {
            return Some(&task.parent_id);
        }
        self.attachment_hint(session_id, hint)
    }

    pub(crate) fn attachment_hint<'a>(
        &self,
        child: &str,
        hint: Option<&'a str>,
    ) -> Option<&'a str> {
        hint.filter(|parent| {
            !self
                .detached
                .get(*parent)
                .is_some_and(|ids| ids.contains(child))
        })
    }

    pub(crate) fn reconcile_attachment(&mut self, parent: &str, child: &str) {
        let attached = self.tasks().any(|task| {
            task.parent_id == parent
                && task.session_id.as_deref() == Some(child)
                && is_resumed_attachment(task)
        });
        if attached {
            if let Some(ids) = self.detached.get_mut(parent) {
                ids.remove(child);
                if ids.is_empty() {
                    self.detached.remove(parent);
                }
            }
        } else {
            self.detached
                .entry(parent.to_owned())
                .or_default()
                .insert(child.to_owned());
        }
    }

    pub fn usage(&self, session_id: &str) -> Option<&SessionUsage> {
        self.usage.get(session_id)
    }

    pub fn view(&self) -> Option<&WorkflowView> {
        self.view.as_ref()
    }

    pub fn dialog(&self) -> Option<&WorkflowDialog> {
        self.dialog.as_ref()
    }

    pub fn approvals(&self) -> &Approvals {
        &self.approvals
    }

    pub fn thresholds(&self) -> LargeRunThresholds {
        self.thresholds
    }

    pub fn set_thresholds(&mut self, thresholds: LargeRunThresholds) {
        self.thresholds = thresholds;
        self.rebuild_live();
    }

    /// Replace the persisted consent map after a load or a write.
    pub fn set_approvals(&mut self, approvals: Approvals) {
        self.approvals = approvals;
    }

    /// The description the run's header shows: the script's own, or the
    /// definition's.
    pub fn description(&self, run: &WorkflowRun) -> Option<String> {
        run.description.clone().or_else(|| {
            self.definition(&run.session_id, &run.workflow)
                .and_then(|definition| definition.description.clone())
        })
    }

    /// Insert a run and make it current when the active session has no active
    /// run of its own.
    pub fn apply_run(&mut self, run: &WorkflowRun, active_session: Option<&str>) {
        let run_id = run.id.clone();
        let session_id = run.session_id.clone();
        self.runs.insert(run_id.clone(), run.clone());
        if active_session == Some(session_id.as_str()) {
            let current_active = self
                .current
                .as_deref()
                .and_then(|id| self.runs.get(id))
                .is_some_and(|current| is_active(current.status));
            if self.current.is_none() || (!current_active && is_active(run.status)) {
                self.current = Some(run_id.clone());
            }
        }
        if self.current.as_deref() == Some(run_id.as_str()) {
            self.rebuild_live();
        }
    }

    /// Insert or replace one step, keeping first-arrival order.
    pub fn apply_step(&mut self, step: &WorkflowStep) {
        let run_id = step.run_id.clone();
        {
            let steps = self.steps.entry(run_id.clone()).or_default();
            match steps.iter().position(|existing| existing.id == step.id) {
                Some(index) => steps[index] = step.clone(),
                None => steps.push(step.clone()),
            }
        }
        if self.current.as_deref() == Some(run_id.as_str())
            || self.view.as_ref().is_some_and(|view| view.run_id == run_id)
        {
            self.rebuild_live();
        }
    }

    /// Latest finished step's usage and cumulative output, each absent when
    /// unreported. The outer option is absent before any step is known.
    pub fn step_usage(&self, session_id: &str) -> Option<(Option<&TokenUsage>, Option<f64>)> {
        use std::ops::Bound::{Excluded, Unbounded};

        let usage = self.step_usage.get(session_id)?;
        let (_, last) = usage.steps.last_key_value()?;
        let start = usage.seq.map_or(Unbounded, Excluded);
        let mut output = usage.totals.as_ref().map(|total| total.output);
        for tokens in usage
            .steps
            .range((start, Unbounded))
            .filter_map(|(_, tokens)| tokens.as_ref())
        {
            *output.get_or_insert(0.0) += tokens.output;
        }
        Some((last.as_ref(), output))
    }

    pub(crate) fn record_step(&mut self, session_id: &str, seq: u64, tokens: Option<&TokenUsage>) {
        let usage = self.step_usage.entry(session_id.to_owned()).or_default();
        if usage.seq.is_none_or(|checkpoint| seq > checkpoint) {
            let step = usage.steps.entry(seq).or_default();
            if step.is_none() {
                *step = tokens.cloned();
            }
        } else if let Some(tokens) = tokens {
            // A covered replay proves presence but does not add a delta.
            usage.totals.get_or_insert_with(TokenUsage::default);
            if usage.seq == Some(seq) {
                usage
                    .steps
                    .entry(seq)
                    .or_default()
                    .get_or_insert_with(|| tokens.clone());
            }
        }
    }

    fn record_task_steps(&mut self, task: &TaskInfo) {
        let (Some(id), Some(total)) = (&task.session_id, &task.usage) else {
            return;
        };
        let Some(seq) = total.last_step_seq else {
            return;
        };
        let usage = self.step_usage.entry(id.clone()).or_default();
        if usage.seq.is_some_and(|checkpoint| seq < checkpoint) {
            return;
        }
        if usage.seq == Some(seq)
            && let Some(accepted) = &usage.totals
        {
            let old = token_counters(accepted);
            let new = token_counters(&total.tokens);
            // Same-step evidence can fill missing input even when the
            // cumulative counters from that read are stale.
            if old == new || old.into_iter().zip(new).any(|(old, new)| new < old) {
                if let Some(tokens) = &total.last_step_tokens {
                    usage
                        .steps
                        .entry(seq)
                        .or_default()
                        .get_or_insert_with(|| tokens.clone());
                }
                return;
            }
        }
        let reported = task_usage_reported(total)
            || usage.totals.is_some()
            || usage
                .steps
                .range(..=seq)
                .any(|(_, tokens)| tokens.is_some());
        let last = total
            .last_step_tokens
            .as_ref()
            .or_else(|| usage.steps.get(&seq).and_then(Option::as_ref))
            .cloned();
        usage.seq = Some(seq);
        usage.totals = reported.then(|| total.tokens.clone());
        usage.steps.retain(|step, _| *step > seq);
        usage.steps.insert(seq, last);
    }

    /// Insert or replace one task. A settled task carries its child's usage.
    pub fn apply_task(&mut self, task: &TaskInfo) {
        let mut next = task.clone();
        let mut stale = false;
        if let Some(current) = self.tasks.get_mut(&task.id) {
            stale = task_freshness(task, current) == Ordering::Less;
            if current.session_id == task.session_id {
                next.usage = merge_task_usage(current.usage.take(), next.usage.take());
            } else if stale {
                return;
            }
            if stale {
                current.usage = next.usage.take();
                std::mem::swap(current, &mut next);
            }
        }
        self.record_task_steps(&next);
        self.tasks.insert(task.id.clone(), next);
        if !stale {
            self.task_missed.remove(&task.id);
            self.task_events.insert(task.id.clone());
        }
        if self.current.is_some() {
            self.rebuild_live();
        }
    }

    /// Merge a task list, retaining newer events and allowing later reads to remove tasks.
    pub fn replace_tasks(&mut self, session_id: &str, tasks: Vec<TaskInfo>) {
        let mut previous = std::mem::take(&mut self.tasks);
        for mut task in tasks {
            self.task_missed.remove(&task.id);
            if let Some(mut current) = previous.remove(&task.id) {
                let order = task_freshness(&current, &task);
                let keep_current = order == Ordering::Greater
                    || (order == Ordering::Equal && self.task_events.contains(&task.id));
                let same_child = current.session_id == task.session_id;
                if same_child {
                    task.usage = merge_task_usage(current.usage.take(), task.usage.take());
                }
                if keep_current {
                    if same_child {
                        current.usage = task.usage;
                    }
                    task = current;
                } else {
                    self.task_events.remove(&task.id);
                }
            } else {
                self.task_events.remove(&task.id);
            }
            self.record_task_steps(&task);
            self.tasks.insert(task.id.clone(), task);
        }
        for (id, task) in previous {
            if task.parent_id != session_id {
                self.tasks.insert(id, task);
            } else if self.task_missed.insert(id.clone()) {
                // A newer task may be absent from an in-flight read. Give it one
                // read to catch up without making absent tasks permanent.
                self.tasks.insert(id, task);
            } else {
                self.task_events.remove(&id);
                self.task_missed.remove(&id);
                if task.kind.as_deref() == Some("resumed")
                    && let Some(child) = task.session_id.as_deref()
                {
                    self.reconcile_attachment(session_id, child);
                }
            }
        }
        self.rebuild_live();
    }

    /// Record session usage, then rejoin it into the current run.
    pub fn apply_usage(&mut self, session_id: &str, cost: f64, tokens: &TokenUsage) {
        self.usage.insert(
            session_id.to_string(),
            SessionUsage {
                cost,
                tokens: tokens.clone(),
            },
        );
        self.rebuild_live();
    }

    /// Select the current run for a session: active states first, then the
    /// newest write. Returns the selected run ID.
    pub fn select_for_session(&mut self, session_id: &str) -> Option<String> {
        let picked = self
            .runs
            .values()
            .filter(|run| run.session_id == session_id)
            .max_by(|left, right| {
                active_rank(left.status)
                    .cmp(&active_rank(right.status))
                    .then_with(|| left.time.updated.total_cmp(&right.time.updated))
                    .then_with(|| left.id.cmp(&right.id))
            })
            .map(|run| run.id.clone());
        self.current = picked.clone();
        self.rebuild_live();
        picked
    }

    /// Merge a `workflow.get` read: the read's order, each step at its newest
    /// write, then steps that streamed in while the read was in flight.
    /// On a tie, a nonterminal read can reopen a terminal step only on a higher attempt.
    pub fn apply_detail(&mut self, detail: &WorkflowDetail, active_session: Option<&str>) {
        let run_id = detail.run.id.clone();
        let session_id = detail.run.session_id.clone();
        self.insert_read(&detail.run);
        let local = self.steps.remove(&run_id).unwrap_or_default();
        let mut steps: Vec<WorkflowStep> = detail
            .steps
            .iter()
            .map(|step| {
                local
                    .iter()
                    .find(|existing| existing.id == step.id)
                    .filter(|existing| {
                        existing.time.updated > step.time.updated
                            || (existing.time.updated == step.time.updated
                                && step.attempt <= existing.attempt
                                && step_finished(existing.state)
                                && !step_finished(step.state))
                    })
                    .unwrap_or(step)
                    .clone()
            })
            .collect();
        steps.extend(
            local
                .into_iter()
                .filter(|existing| !detail.steps.iter().any(|step| step.id == existing.id)),
        );
        self.steps.insert(run_id.clone(), steps);
        if active_session == Some(session_id.as_str()) || self.current.is_none() {
            self.current = Some(run_id);
        }
        self.rebuild_live();
    }

    /// Insert many runs from a session read and select the current one.
    pub fn apply_runs(&mut self, session_id: &str, runs: &[WorkflowRun]) -> Option<String> {
        for run in runs {
            self.insert_read(run);
        }
        self.select_for_session(session_id)
    }

    /// A read needs a newer timestamp to revive a terminal run.
    fn insert_read(&mut self, run: &WorkflowRun) {
        let keep_known = self.runs.get(&run.id).is_some_and(|known| {
            known.time.updated > run.time.updated
                || (known.time.updated == run.time.updated
                    && workflow_finished(known.status)
                    && !workflow_finished(run.status))
        });
        if !keep_known {
            self.runs.insert(run.id.clone(), run.clone());
        }
    }

    /// Insert many runs from the across-session read without changing which
    /// run owns the live line.
    pub fn apply_recent(&mut self, runs: &[WorkflowRun]) {
        for run in runs {
            self.insert_read(run);
        }
        self.rebuild_live();
    }

    /// Record the definitions one session can launch.
    pub fn apply_definitions(&mut self, session_id: &str, definitions: Vec<WorkflowDefinition>) {
        self.definitions.insert(session_id.to_string(), definitions);
    }

    /// Open one run in the workflow view, at the phase list.
    pub fn open_run(&mut self, run_id: &str) {
        self.view = Some(WorkflowView::new(run_id.to_string()));
        self.dialog = None;
    }

    /// Return from a dialog or one level. Returns false when the workflow
    /// view closed and the list owns input again.
    pub fn back(&mut self) -> bool {
        if self.dialog.take().is_some() {
            return true;
        }
        let Some(view) = self.view.as_mut() else {
            return false;
        };
        match view.level {
            WorkflowLevel::Agent => {
                view.level = WorkflowLevel::Agents;
                view.reset_card();
            }
            WorkflowLevel::Agents => view.level = WorkflowLevel::Phases,
            WorkflowLevel::Phases => {
                self.view = None;
                return false;
            }
        }
        true
    }

    pub fn close_view(&mut self) {
        self.view = None;
        self.dialog = None;
    }

    /// The selected phase and agent position, clamped to the run as it is now.
    pub fn selection(&self, projection: &WorkflowProjection) -> Option<(usize, usize)> {
        let view = self.view.as_ref()?;
        let phase = view.phase.min(projection.phases.len().saturating_sub(1));
        let agents = projection.phase_agents(phase, view.filter).len();
        Some((phase, view.agent.min(agents.saturating_sub(1))))
    }

    /// Move the selection at the current level: phases, agents, or the agent
    /// a card shows. Moves stop at either end. Returns the child session of
    /// the agent a card moved to, so its transcript can be read.
    pub fn move_selection(&mut self, delta: isize) -> Option<String> {
        let view = self.view.as_ref()?;
        let projection = self.projection_for(&view.run_id);
        let (phase, agent) = self.selection(&projection)?;
        let view = self.view.as_mut()?;
        view.reset_card();
        match view.level {
            WorkflowLevel::Phases => {
                view.phase = clamp_step(phase, delta, projection.phases.len());
                view.agent = 0;
                None
            }
            WorkflowLevel::Agents => {
                let count = projection.phase_agents(phase, view.filter).len();
                view.phase = phase;
                view.agent = clamp_step(agent, delta, count);
                None
            }
            WorkflowLevel::Agent => {
                let members = projection.phase_agents(phase, view.filter);
                view.phase = phase;
                view.agent = clamp_step(agent, delta, members.len());
                if view.agent == agent {
                    return None;
                }
                let selected = *members.get(view.agent)?;
                projection.agents.get(selected)?.session_id.clone()
            }
        }
    }

    /// Enter the next level: a phase's agents, then an agent's card. On a
    /// card it folds or unfolds the sections. Returns the child session of a
    /// card that opened, so its transcript can be read.
    pub fn drill(&mut self) -> Option<String> {
        let view = self.view.as_ref()?;
        let projection = self.projection_for(&view.run_id);
        let (phase, agent) = self.selection(&projection)?;
        let view = self.view.as_mut()?;
        match view.level {
            WorkflowLevel::Phases => {
                if projection.phase_agents(phase, StatusFilter::All).is_empty() {
                    return None;
                }
                view.phase = phase;
                view.agent = 0;
                view.filter = StatusFilter::All;
                view.level = WorkflowLevel::Agents;
                None
            }
            WorkflowLevel::Agents => {
                let selected = *projection.phase_agents(phase, view.filter).get(agent)?;
                view.agent = projection
                    .phase_agents(phase, StatusFilter::All)
                    .iter()
                    .position(|index| *index == selected)
                    .unwrap_or(0);
                view.filter = StatusFilter::All;
                view.level = WorkflowLevel::Agent;
                view.reset_card();
                projection.agents.get(selected)?.session_id.clone()
            }
            WorkflowLevel::Agent => {
                view.expanded = !view.expanded;
                None
            }
        }
    }

    /// Cycle the agent filter to the next status the phase has.
    pub fn cycle_filter(&mut self) {
        let Some(view) = self.view.as_ref() else {
            return;
        };
        if view.level != WorkflowLevel::Agents {
            return;
        }
        let projection = self.projection_for(&view.run_id);
        let Some((phase, _)) = self.selection(&projection) else {
            return;
        };
        let present = projection.phase_statuses(phase);
        let Some(view) = self.view.as_mut() else {
            return;
        };
        view.filter = view.filter.next(&present);
        view.agent = 0;
        view.reset_card();
    }

    pub fn set_dialog(&mut self, dialog: Option<WorkflowDialog>) {
        self.dialog = dialog;
    }

    /// Scroll the launch dialog, or the agent card when no dialog is open.
    /// The offset stays within `0..=max`, the last full page of the body, so
    /// scrolling back moves the view at once.
    pub fn scroll(&mut self, delta: isize, max: usize) {
        let offset = match &mut self.dialog {
            Some(WorkflowDialog::Approval(dialog)) => &mut dialog.scroll,
            Some(WorkflowDialog::Save(_)) => return,
            None => match &mut self.view {
                Some(view) => &mut view.scroll,
                None => return,
            },
        };
        *offset = (*offset).min(max).saturating_add_signed(delta).min(max);
    }

    /// Open the save dialog for the run in view, named after its workflow.
    pub fn open_save(&mut self) {
        let Some(view) = &self.view else {
            return;
        };
        let Some(run) = self.runs.get(&view.run_id) else {
            return;
        };
        if run.source == WorkflowSource::Dynamic {
            return;
        }
        self.dialog = Some(WorkflowDialog::Save(SaveDialog {
            run_id: run.id.clone(),
            name: run.workflow.clone(),
            scope: SaveScope::Project,
            error: None,
        }));
    }

    /// Append one character to the save dialog's name.
    pub fn save_name_push(&mut self, value: char) {
        if let Some(WorkflowDialog::Save(dialog)) = &mut self.dialog {
            dialog.name.push(value);
            dialog.error = None;
        }
    }

    /// Remove the last character from the save dialog's name.
    pub fn save_name_pop(&mut self) {
        if let Some(WorkflowDialog::Save(dialog)) = &mut self.dialog {
            dialog.name.pop();
            dialog.error = None;
        }
    }

    /// Toggle the save scope between project and personal.
    pub fn toggle_save_scope(&mut self) {
        if let Some(WorkflowDialog::Save(dialog)) = &mut self.dialog {
            dialog.scope = dialog.scope.toggle();
            dialog.error = None;
        }
    }

    /// Show a failed save without closing the dialog.
    pub fn save_error(&mut self, error: String) {
        if let Some(WorkflowDialog::Save(dialog)) = &mut self.dialog {
            dialog.error = Some(error);
        }
    }

    /// Grant an "always" answer for the open dialog.
    pub fn grant_open_approval(&mut self) -> Option<(String, String, String)> {
        let Some(WorkflowDialog::Approval(dialog)) = &self.dialog else {
            return None;
        };
        self.approvals
            .grant(&dialog.project, &dialog.workflow, &dialog.digest);
        Some((
            dialog.project.clone(),
            dialog.workflow.clone(),
            dialog.digest.clone(),
        ))
    }

    pub fn revoke_approval(&mut self, project: &str, workflow: &str) -> bool {
        self.approvals.revoke(project, workflow)
    }

    /// Project the current run into phases and agents.
    pub fn projection(&self) -> WorkflowProjection {
        match self.current() {
            Some(run_id) => self.projection_for(run_id),
            None => WorkflowProjection::default(),
        }
    }

    /// Project one run into phases and agents, without changing the selection.
    pub fn projection_for(&self, run_id: &str) -> WorkflowProjection {
        let run = self.runs.get(run_id).cloned();
        let steps = self.steps.get(run_id).cloned().unwrap_or_default();
        let declared: Vec<&WorkflowStep> = steps
            .iter()
            .filter(|step| step.kind == WorkflowStepKind::Phase)
            .collect();
        // A script's agent() records its phase, and one called outside any phase
        // stays unphased; script agents never move between
        // phases. Steps without either field come from module workflows or
        // older servers and join the phase that had started when they did.
        let mut agents: Vec<AgentRow> = steps
            .iter()
            .filter(|step| agent_kind(step.kind))
            .map(|step| {
                let group = match (&step.phase, step.index) {
                    (Some(title), _) => Some(title.clone()),
                    (None, Some(_)) => None,
                    (None, None) => {
                        phase_for_step(&declared, step).map(|index| declared[index].title.clone())
                    }
                };
                self.agent_row(step, run.as_ref(), group)
            })
            .collect();
        let titles: Vec<&str> = declared.iter().map(|step| step.title.as_str()).collect();
        let phases = group_phases(&titles, &mut agents);
        WorkflowProjection {
            run,
            phases,
            agents,
        }
    }

    fn agent_row(
        &self,
        step: &WorkflowStep,
        run: Option<&WorkflowRun>,
        group: Option<String>,
    ) -> AgentRow {
        let task = self.task_for(step);
        // A pending step with no start of its own waits for a slot, even when
        // it still points at the task of an attempt a resume interrupted.
        let queued = step.state == WorkflowStepState::Pending && step.time.started.is_none();
        let session_id = task.and_then(|task| task.session_id.clone());
        let usage = session_id
            .as_deref()
            .and_then(|session_id| self.usage.get(session_id))
            .cloned()
            .or_else(|| task.and_then(|task| task.usage.as_ref().map(usage_from_task)));
        AgentRow {
            step_id: step.id.clone(),
            title: step.title.clone(),
            kind: step.kind,
            index: step.index,
            group,
            phase: None,
            state: if queued {
                RowState::Pending
            } else {
                row_state(step, task)
            },
            attempt: step.attempt.max(0.0) as u32,
            attempt_reason: step.attempt_reason.or_else(|| {
                task.filter(|task| {
                    task.stalled.unwrap_or(false) || task.stall_restarted.unwrap_or(false)
                })
                .map(|_| AttemptReason::Stalled)
            }),
            stalled: task.is_some_and(|task| {
                task.stalled.unwrap_or(false) || task.stall_restarted.unwrap_or(false)
            }),
            waiting_until: task
                .and_then(|task| task.waiting_until)
                .or_else(|| run.and_then(|run| run.waiting_until)),
            task_id: task
                .map(|task| task.id.clone())
                .or_else(|| step.task_id.clone()),
            session_id,
            agent: step
                .agent
                .clone()
                .or_else(|| task.and_then(|task| task.agent.clone())),
            model: step
                .model
                .clone()
                .or_else(|| task.and_then(|task| task.model.clone())),
            isolation: step
                .isolation
                .or_else(|| task.and_then(|task| task.isolation)),
            usage,
            tool_calls: step.tool_calls,
            queued: step.time.created,
            started: step
                .time
                .started
                .or_else(|| task.filter(|_| !queued).and_then(|task| task.time.started)),
            ended: step.time.completed.or_else(|| {
                task.filter(|_| !queued)
                    .and_then(|task| task.time.completed)
            }),
            last_progress: step.last_progress_at,
            cached: step.cached.unwrap_or(false),
            skipped: step.skipped.unwrap_or(false),
            input: step.input.clone(),
            result: step.result.clone(),
            task_result: task.and_then(|task| task.result.clone()),
            error: step
                .error
                .clone()
                .or_else(|| task.and_then(|task| task.error.clone())),
        }
    }

    /// One agent's tool calls, read from its retained child transcript, and
    /// the tasks it started.
    pub fn detail(&self, agent: &AgentRow, transcript: &Transcript) -> AgentDetail {
        let Some(session_id) = agent.session_id.as_deref() else {
            return AgentDetail::default();
        };
        let mut tasks: Vec<&TaskInfo> = self
            .tasks
            .values()
            .filter(|task| task.parent_id == session_id)
            .collect();
        tasks.sort_by(|left, right| left.time.updated.total_cmp(&right.time.updated));
        AgentDetail {
            calls: calls(transcript, session_id),
            tasks: tasks
                .into_iter()
                .map(|task| AgentTask {
                    id: task.id.clone(),
                    title: task.title.clone(),
                    state: task_state(task.status),
                    agent: task.agent.clone(),
                })
                .collect(),
        }
    }

    /// The agent under the pointer at the agents level, or on the open card.
    pub fn selected_agent(&self) -> Option<AgentRow> {
        let view = self.view.as_ref()?;
        if view.level == WorkflowLevel::Phases {
            return None;
        }
        let projection = self.projection_for(&view.run_id);
        let (phase, agent) = self.selection(&projection)?;
        let index = *projection.phase_agents(phase, view.filter).get(agent)?;
        projection.agents.get(index).cloned()
    }

    /// The task a restart targets: the selected running agent's, so siblings
    /// keep running.
    pub fn restart_target(&self) -> Option<String> {
        let view = self.view.as_ref()?;
        let active = self
            .runs
            .get(&view.run_id)
            .is_some_and(|run| running(run.status));
        let agent = self.selected_agent()?;
        (agent.status(active) == AgentStatus::Running)
            .then_some(agent.task_id)
            .flatten()
    }

    /// The run and step a stop targets when an agent is selected and running.
    pub fn skip_target(&self) -> Option<(String, String)> {
        let view = self.view.as_ref()?;
        let active = self
            .runs
            .get(&view.run_id)
            .is_some_and(|run| running(run.status));
        let agent = self.selected_agent()?;
        (agent.status(active) == AgentStatus::Running).then(|| (view.run_id.clone(), agent.step_id))
    }

    /// The resume time of an unfinished run held on a provider wait: its own
    /// field, or the nearest wait of an unfinished task it owns. The server
    /// keeps a held run `running`, so the hold, not the status, makes it wait.
    pub fn resume_at(&self, run: &WorkflowRun) -> Option<f64> {
        if !is_active(run.status) {
            return None;
        }
        run.waiting_until.or_else(|| {
            self.tasks
                .values()
                .filter(|task| {
                    !task_finished(task.status)
                        && task
                            .workflow
                            .as_ref()
                            .is_some_and(|workflow| workflow.run_id == run.id)
                })
                .filter_map(|task| task.waiting_until)
                .min_by(f64::total_cmp)
        })
    }

    fn task_for(&self, step: &WorkflowStep) -> Option<&TaskInfo> {
        if let Some(task_id) = step.task_id.as_deref()
            && let Some(task) = self.tasks.get(task_id)
        {
            return Some(task);
        }
        self.tasks.values().find(|task| {
            task.workflow.as_ref().is_some_and(|reference| {
                reference.run_id == step.run_id && reference.step_id == step.id
            })
        })
    }

    fn rebuild_live(&mut self) {
        let live = self.build_live();
        self.live = live;
    }

    fn build_live(&self) -> Option<LiveLine> {
        let run = self.current_run()?;
        if !is_active(run.status) {
            return None;
        }
        let projection = self.projection();
        let (done, total) = projection.totals();
        let projected_tokens = run.projection.map_or(projection.tokens(), |projection| {
            projection.projected_tokens
        });
        let warning = large_run_warning(total, projected_tokens, self.thresholds);
        Some(LiveLine {
            run_id: run.id.clone(),
            name: run.workflow.clone(),
            agents_done: done,
            agents_total: total,
            running: running(run.status) && projection.agents.iter().any(AgentRow::unsettled),
            failed: projection.agents.iter().any(AgentRow::errored),
            started: run.time.created,
            ended: (!running(run.status)).then(|| run.time.completed.unwrap_or(run.time.updated)),
            resume_at: self.resume_at(run),
            warning,
        })
    }
}

/// The steps that show as agents: work a script started, never its
/// structure or its notes.
fn agent_kind(kind: WorkflowStepKind) -> bool {
    matches!(
        kind,
        WorkflowStepKind::Task
            | WorkflowStepKind::Shell
            | WorkflowStepKind::Verify
            | WorkflowStepKind::Approve
    )
}

/// Group agents into phases. Each declared phase claims the first unclaimed
/// group whose title matches it; a declared phase with no group has not
/// started. Groups no declared phase claimed follow in the order the run
/// reached them. Unphased agents form `phase 0` beside phased ones, or one
/// `agents` phase when no agent has a phase. That phase also shows beside
/// declared phases so no agent drops out.
fn group_phases(declared: &[&str], agents: &mut [AgentRow]) -> Vec<PhaseGroup> {
    let unphased = if agents.iter().any(|agent| agent.group.is_some()) {
        "phase 0"
    } else {
        "agents"
    };
    let mut groups: Vec<(usize, String, Vec<usize>)> = Vec::new();
    let mut extra = 0;
    for (index, agent) in agents.iter().enumerate() {
        let key = agent.group.clone().unwrap_or_default();
        if let Some((_, _, members)) = groups.iter_mut().find(|(_, title, _)| *title == key) {
            members.push(index);
            continue;
        }
        let order = match &agent.group {
            None => 0,
            Some(title) => match declared.iter().position(|declared| declared == title) {
                Some(position) => position + 1,
                None => {
                    extra += 1;
                    declared.len() + extra
                }
            },
        };
        groups.push((order, key, vec![index]));
    }
    groups.sort_by_key(|(order, _, _)| *order);
    for (order, title, _) in &mut groups {
        if *order == 0 {
            *title = unphased.to_string();
        }
    }
    let mut claimed = vec![false; groups.len()];
    let mut phases: Vec<PhaseGroup> = declared
        .iter()
        .map(|title| {
            let found = groups
                .iter()
                .enumerate()
                .position(|(index, (order, group, _))| {
                    !claimed[index] && *order != 0 && titles_match(title, group)
                });
            match found {
                Some(index) => {
                    claimed[index] = true;
                    summarise(title, &groups[index].2, agents)
                }
                None => PhaseGroup {
                    title: title.to_string(),
                    agents: Vec::new(),
                    status: PhaseStatus::NotStarted,
                    done: 0,
                    total: 0,
                    tokens: 0,
                },
            }
        })
        .collect();
    for (index, (_, title, members)) in groups.iter().enumerate() {
        if !claimed[index] {
            phases.push(summarise(title, members, agents));
        }
    }
    for (phase, group) in phases.iter().enumerate() {
        for index in &group.agents {
            if let Some(agent) = agents.get_mut(*index) {
                agent.phase = Some(phase);
            }
        }
    }
    phases
}

fn summarise(title: &str, members: &[usize], agents: &[AgentRow]) -> PhaseGroup {
    let rows: Vec<&AgentRow> = members
        .iter()
        .filter_map(|index| agents.get(*index))
        .collect();
    let done = rows.iter().filter(|agent| agent.done()).count() as u32;
    let failed = rows.iter().any(|agent| agent.errored());
    let settled = !rows.is_empty() && rows.iter().all(|agent| !agent.unsettled());
    PhaseGroup {
        title: title.to_string(),
        agents: members.to_vec(),
        status: match (settled, failed) {
            (true, true) => PhaseStatus::Failed,
            (true, false) => PhaseStatus::Done,
            (false, _) => PhaseStatus::Running,
        },
        done,
        total: rows.len() as u32,
        tokens: rows
            .iter()
            .filter_map(|agent| agent.tokens())
            .fold(0u64, u64::saturating_add),
    }
}

/// Phase titles match ignoring case and surrounding space, or when one starts
/// with the other.
pub fn titles_match(left: &str, right: &str) -> bool {
    let left = left.trim().to_lowercase();
    let right = right.trim().to_lowercase();
    if left.is_empty() || right.is_empty() {
        return left == right;
    }
    left.starts_with(&right) || right.starts_with(&left)
}

fn clamp_step(position: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    position.saturating_add_signed(delta).min(count - 1)
}

/// Which declared phase owns one step that does not name its phase. A step
/// that names a phase as its parent belongs to it; otherwise the step belongs
/// to the latest phase that had started by the time the step started. A
/// pending step with no start time belongs to the next phase that has not
/// started yet.
fn phase_for_step(phases: &[&WorkflowStep], step: &WorkflowStep) -> Option<usize> {
    if let Some(parent) = step.parent_id.as_deref() {
        let parent = parent.trim_end_matches('/');
        if let Some(index) = phases.iter().position(|phase| phase.id == parent) {
            return Some(index);
        }
    }
    match step.time.started {
        Some(started) => phases
            .iter()
            .enumerate()
            .filter(|(_, phase)| phase.time.started.is_some_and(|value| value <= started))
            .max_by(|(_, left), (_, right)| {
                left.time
                    .started
                    .unwrap_or_default()
                    .total_cmp(&right.time.started.unwrap_or_default())
            })
            .map(|(index, _)| index),
        None => {
            let after = phases
                .iter()
                .rposition(|phase| phase.time.started.is_some())
                .map_or(0, |index| index + 1);
            phases
                .iter()
                .enumerate()
                .skip(after)
                .find(|(_, phase)| phase.state == WorkflowStepState::Pending)
                .map(|(index, _)| index)
                .or_else(|| phases.len().checked_sub(1))
        }
    }
}

fn usage_from_task(usage: &plasma_protocol::TaskUsage) -> SessionUsage {
    SessionUsage {
        cost: usage.cost,
        tokens: usage.tokens.clone(),
    }
}

fn large_run_warning(
    agents: u32,
    projected_tokens: u64,
    thresholds: LargeRunThresholds,
) -> Option<String> {
    let large_agents = thresholds.agents > 0 && agents >= thresholds.agents;
    let large_tokens = thresholds.tokens > 0 && projected_tokens >= thresholds.tokens;
    if !large_agents && !large_tokens {
        return None;
    }
    Some(format!(
        "large run · {agents} agents · ~{} tokens",
        compact(projected_tokens)
    ))
}

/// A compact token count: `950`, `12.4k`, `1.5M`.
pub fn compact(value: u64) -> String {
    if value >= 1_000_000 {
        return format!("{:.1}M", value as f64 / 1_000_000.0);
    }
    if value >= 1_000 {
        return format!("{:.1}k", value as f64 / 1_000.0);
    }
    value.to_string()
}

/// A token count with lowercase unit suffixes: `950`, `1k`, `92.4k`, `1.2m`.
pub fn token_count(value: u64) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    let units = [(1_000.0, "k"), (1_000_000.0, "m"), (1_000_000_000.0, "b")];
    let value = value as f64;
    for (index, (scale, suffix)) in units.iter().enumerate() {
        let scaled = (value / scale * 10.0).round() / 10.0;
        if scaled < 1_000.0 || index == units.len() - 1 {
            let text = format!("{scaled:.1}");
            return format!("{}{suffix}", text.replacen(".0", "", 1));
        }
    }
    value.to_string()
}

/// A compact elapsed time: `51s`, `3m43s`, `2h05m`, `1d03h`.
pub fn elapsed_text(milliseconds: f64) -> String {
    let seconds = (milliseconds.max(0.0) / 1000.0).floor() as u64;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m{:02}s", seconds % 60);
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h{:02}m", minutes % 60);
    }
    format!("{}d{:02}h", hours / 24, hours % 24)
}

/// A spaced duration: `0s`, `12s`, `2m 10s`, `1h 2m 3s`, `1d 2h 3m`.
pub fn duration_text(milliseconds: f64) -> String {
    let milliseconds = milliseconds.max(0.0);
    if milliseconds < 60_000.0 {
        if milliseconds == 0.0 {
            return "0s".to_string();
        }
        return format!("{}s", (milliseconds / 1000.0).floor() as u64);
    }
    let whole = milliseconds as u64;
    let mut days = whole / 86_400_000;
    let mut hours = whole % 86_400_000 / 3_600_000;
    let mut minutes = whole % 3_600_000 / 60_000;
    let mut seconds = ((whole % 60_000) as f64 / 1000.0).round() as u64;
    if seconds == 60 {
        seconds = 0;
        minutes += 1;
    }
    if minutes == 60 {
        minutes = 0;
        hours += 1;
    }
    if hours == 24 {
        hours = 0;
        days += 1;
    }
    if days > 0 {
        return format!("{days}d {hours}h {minutes}m");
    }
    if hours > 0 {
        return format!("{hours}h {minutes}m {seconds}s");
    }
    format!("{minutes}m {seconds}s")
}

/// A model's short display name: `anthropic/claude-opus-5-5` reads
/// `Opus 5.5`; any other model reads as its bare ID.
pub fn model_label(id: &str) -> String {
    let id = id.rsplit('/').next().unwrap_or(id);
    let id = id.split('#').next().unwrap_or(id);
    let parts: Vec<&str> = id.split(['-', '.', '@']).collect();
    let number = |part: &str| part.len() <= 2 && part.chars().all(|c| c.is_ascii_digit());
    if parts.first() != Some(&"claude") {
        return id.to_string();
    }
    let Some(family) = parts
        .iter()
        .position(|part| matches!(*part, "opus" | "sonnet" | "haiku" | "fable"))
    else {
        return id.to_string();
    };
    let name = parts[family];
    let name = format!("{}{}", name[..1].to_uppercase(), &name[1..]);
    let after: Vec<&str> = parts[family + 1..]
        .iter()
        .copied()
        .take_while(|part| number(part))
        .collect();
    let before: Vec<&str> = parts[1..family]
        .iter()
        .copied()
        .filter(|part| number(part))
        .collect();
    let version = if after.is_empty() { before } else { after };
    if version.is_empty() {
        return name;
    }
    format!("{name} {}", version.join("."))
}

/// A resume wait: `now`, `3m`, `1h20m`.
pub fn resume_in(now: f64, until: f64) -> String {
    let milliseconds = (until - now).max(0.0);
    if milliseconds < 60_000.0 {
        return "now".to_string();
    }
    let minutes = (milliseconds / 60_000.0).round() as u64;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    format!("{}h{:02}m", minutes / 60, minutes % 60)
}

fn calls(transcript: &Transcript, session_id: &str) -> Vec<AgentCall> {
    transcript
        .blocks(session_id, true)
        .into_iter()
        .flat_map(|block| match &block.kind {
            BlockKind::ToolRun(run) => run
                .calls
                .iter()
                .map(|call| AgentCall {
                    name: call.name.clone(),
                    detail: call.detail.clone(),
                    status: match call.status {
                        ToolStatus::Streaming | ToolStatus::Running => CallStatus::Running,
                        ToolStatus::Completed => CallStatus::Ok,
                        ToolStatus::Error => CallStatus::Error,
                    },
                    output: call.output.clone(),
                    error: call.error.clone(),
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

/// Running, queued or held: the run's unsettled agents are live.
fn running(status: WorkflowStatus) -> bool {
    matches!(
        status,
        WorkflowStatus::Running | WorkflowStatus::Waiting | WorkflowStatus::Queued
    )
}

fn is_active(status: WorkflowStatus) -> bool {
    matches!(
        status,
        WorkflowStatus::Running | WorkflowStatus::Waiting | WorkflowStatus::Paused
    )
}

pub(crate) fn workflow_finished(status: WorkflowStatus) -> bool {
    matches!(
        status,
        WorkflowStatus::Completed | WorkflowStatus::Failed | WorkflowStatus::Cancelled
    )
}

fn step_finished(state: WorkflowStepState) -> bool {
    matches!(
        state,
        WorkflowStepState::Completed
            | WorkflowStepState::Failed
            | WorkflowStepState::Cancelled
            | WorkflowStepState::Interrupted
    )
}

fn task_finished(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::TimedOut
    )
}

fn active_rank(status: WorkflowStatus) -> u8 {
    match status {
        WorkflowStatus::Running => 4,
        WorkflowStatus::Waiting => 3,
        WorkflowStatus::Paused => 2,
        WorkflowStatus::Queued => 1,
        WorkflowStatus::Failed | WorkflowStatus::Completed | WorkflowStatus::Cancelled => 0,
    }
}

fn row_state(step: &WorkflowStep, task: Option<&TaskInfo>) -> RowState {
    let from_step = step_state(step.state);
    let Some(task) = task else {
        return from_step;
    };
    // Both writes are authoritative for their entity: the newest one describes
    // the row while the step waits on the task, and the step's verdict wins once
    // it settles, also when both carry the same millisecond.
    if task.time.updated > step.time.updated
        || task.time.updated == step.time.updated && !step_finished(step.state)
    {
        return task_state(task.status);
    }
    from_step
}

fn step_state(state: WorkflowStepState) -> RowState {
    match state {
        WorkflowStepState::Pending => RowState::Pending,
        WorkflowStepState::Running => RowState::Running,
        WorkflowStepState::Waiting => RowState::Waiting,
        WorkflowStepState::Completed => RowState::Completed,
        WorkflowStepState::Failed => RowState::Failed,
        WorkflowStepState::Cancelled => RowState::Cancelled,
        WorkflowStepState::Interrupted => RowState::Interrupted,
    }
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

/// Lower case, every run of other characters one dash, trimmed; `workflow`
/// when nothing is left.
pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for value in name.to_lowercase().chars() {
        if value.is_ascii_alphanumeric() {
            slug.push(value);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        return "workflow".to_string();
    }
    slug
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_are_scoped_by_project_workflow_and_digest() {
        let mut approvals = Approvals::default();
        approvals.grant("/work/app", "review", "aaaa");
        assert!(approvals.allows("/work/app", "review", "aaaa"));
        assert!(!approvals.allows("/work/app", "review", "bbbb"));
        assert!(!approvals.allows("/work/other", "review", "aaaa"));
        assert!(approvals.revoke("/work/app", "review"));
        assert!(!approvals.allows("/work/app", "review", "aaaa"));
    }

    #[test]
    fn the_large_run_warning_respects_both_thresholds() {
        let thresholds = LargeRunThresholds::default();
        assert!(large_run_warning(24, 1_400_000, thresholds).is_none());
        assert!(large_run_warning(25, 0, thresholds).is_some());
        assert!(large_run_warning(1, 1_500_000, thresholds).is_some());
    }
}
