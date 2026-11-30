//! Subagent task snapshots and events, including resumed attachments and usage.

use plasma_protocol::{TaskInfo, TaskStatus, TokenUsage};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Cost and tokens attributed to one session.
#[derive(Debug, Clone, Default)]
pub struct SessionUsage {
    pub cost: f64,
    pub tokens: TokenUsage,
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

/// Tasks and child session usage the client has seen.
#[derive(Debug, Clone, Default)]
pub struct TaskState {
    tasks: BTreeMap<String, TaskInfo>,
    task_events: BTreeSet<String>,
    task_missed: BTreeSet<String>,
    // A delayed tree read cannot revive a disproved parent-child edge.
    detached: BTreeMap<String, BTreeSet<String>>,
    pub(crate) task_refresh_seen: BTreeSet<String>,
    usage: BTreeMap<String, SessionUsage>,
    step_usage: BTreeMap<String, StepUsage>,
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

impl TaskState {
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

    fn is_tracked_session(&self, session_id: &str) -> bool {
        self.tasks
            .values()
            .any(|task| task.session_id.as_deref() == Some(session_id))
    }

    pub(crate) fn record_step(&mut self, session_id: &str, seq: u64, tokens: Option<&TokenUsage>) {
        if !self.is_tracked_session(session_id) {
            return;
        }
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
        self.step_usage.retain(|session_id, _| {
            self.tasks
                .values()
                .any(|task| task.session_id.as_deref() == Some(session_id.as_str()))
        });
    }

    /// Record the latest session usage.
    pub fn apply_usage(&mut self, session_id: &str, cost: f64, tokens: &TokenUsage) {
        self.usage.insert(
            session_id.to_string(),
            SessionUsage {
                cost,
                tokens: tokens.clone(),
            },
        );
    }
}
