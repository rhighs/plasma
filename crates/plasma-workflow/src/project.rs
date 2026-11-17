use plasma_store::Event;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Phase, kind};

/// Where a definition came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Builtin,
    Project,
    Global,
    Dynamic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Running,
    Paused,
    Failed,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Task,
    Phase,
    Log,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

/// A run in the shape of the protocol's `Workflow.Run`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    #[serde(rename = "sessionID")]
    pub session_id: String,
    pub workflow: String,
    pub source: Source,
    pub path: Option<String>,
    pub input: Option<String>,
    pub status: Status,
    pub current_step: Option<String>,
    pub reason: Option<String>,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub projection: Projection,
    pub description: Option<String>,
    pub args: Option<Value>,
    pub time: RunTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Projection {
    pub agents: u32,
    pub tokens: u64,
    pub projected_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RunTime {
    pub created: f64,
    pub updated: f64,
    pub completed: Option<f64>,
}

/// A step in the shape of the protocol's `Workflow.Step`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    #[serde(rename = "runID")]
    pub run_id: String,
    pub id: String,
    pub kind: StepKind,
    pub title: String,
    pub state: StepState,
    pub attempt: f64,
    pub input: Option<Value>,
    pub result: Option<Value>,
    pub error: Option<String>,
    #[serde(rename = "taskID")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
    pub index: Option<u32>,
    pub phase: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub time: StepTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct StepTime {
    pub created: f64,
    pub updated: f64,
    pub started: Option<f64>,
    pub completed: Option<f64>,
}

/// A run plus its ordered steps, the protocol's `Workflow.Detail`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Detail {
    pub run: Run,
    pub steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Started {
    session_id: String,
    workflow: String,
    source: Source,
    path: Option<String>,
    description: Option<String>,
    input: Option<String>,
    args: Option<Value>,
    #[serde(default)]
    phases: Vec<Phase>,
}

/// Folds a run's ordered events into its current view; `None` before `workflow.started`.
pub fn fold(events: &[Event]) -> Option<Detail> {
    let mut it = events.iter();
    let first = it.find(|e| e.kind == kind::STARTED)?;
    let s = Started::deserialize(&first.data).ok()?;
    let at = ms(first.created);
    let mut d = Detail {
        run: Run {
            id: first.aggregate_id.clone(),
            session_id: s.session_id,
            workflow: s.workflow,
            source: s.source,
            path: s.path,
            input: s.input,
            status: Status::Running,
            current_step: None,
            reason: None,
            result: None,
            error: None,
            projection: Projection {
                agents: 0,
                tokens: 0,
                projected_tokens: 0,
            },
            description: s.description,
            args: s.args,
            time: RunTime {
                created: at,
                updated: at,
                completed: None,
            },
        },
        steps: Vec::new(),
    };
    for (i, p) in s.phases.iter().enumerate() {
        let st = d.step(format!("phase:{i}"), StepKind::Phase, &p.title, at);
        st.input = p.detail.clone().map(Value::String);
    }
    for e in it {
        d.apply(e);
    }
    Some(d)
}

impl Detail {
    /// Folds the run's next event into this view.
    pub fn apply(&mut self, e: &Event) {
        let at = ms(e.created);
        self.run.time.updated = at;
        let str_of = |k: &str| e.data.get(k).and_then(Value::as_str).map(str::to_owned);
        let key = str_of("key").unwrap_or_default();
        let used = |k: &str| {
            e.data
                .pointer(&format!("/usage/{k}"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        self.run.projection.tokens += used("input") + used("output");
        self.run.projection.projected_tokens = self.run.projection.tokens;
        match e.kind.as_str() {
            kind::RESUMED => {
                self.run.status = Status::Running;
                self.run.reason = None;
                self.run.error = None;
                self.run.time.completed = None;
            }
            kind::PHASE => {
                let title = str_of("title").unwrap_or_default();
                self.finish_phase(at);
                let found = self
                    .steps
                    .iter()
                    .position(|s| s.kind == StepKind::Phase && s.title == title);
                let idx = found.unwrap_or_else(|| {
                    let n = self.steps.len();
                    self.step(format!("phase:{n}"), StepKind::Phase, &title, at);
                    n
                });
                if let Some(s) = self.steps.get_mut(idx) {
                    s.state = StepState::Running;
                    s.time.started = Some(at);
                    s.time.updated = at;
                    self.run.current_step = Some(s.id.clone());
                }
            }
            kind::LOG => {
                let n = self.steps.len();
                let s = self.step(
                    format!("log:{n}"),
                    StepKind::Log,
                    &str_of("text").unwrap_or_default(),
                    at,
                );
                s.state = StepState::Completed;
                s.time.completed = Some(at);
            }
            kind::STEP_STARTED => {
                let idx = match self
                    .steps
                    .iter()
                    .position(|s| s.kind == StepKind::Task && s.id == key)
                {
                    Some(i) => i,
                    None => {
                        self.run.projection.agents += 1;
                        let label = str_of("label").unwrap_or_default();
                        self.step(key.clone(), StepKind::Task, &label, at);
                        self.steps.len() - 1
                    }
                };
                if let Some(s) = self.steps.get_mut(idx) {
                    s.state = StepState::Running;
                    s.attempt = e.data.get("attempt").and_then(Value::as_f64).unwrap_or(1.0);
                    s.error = None;
                    s.index = e
                        .data
                        .get("index")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok());
                    s.phase = str_of("phase");
                    s.agent = str_of("agent");
                    s.model = str_of("model");
                    s.input = e
                        .data
                        .get("prompt")
                        .cloned()
                        .map(|p| serde_json::json!({ "prompt": p }));
                    s.task_id = None;
                    s.skipped = false;
                    s.time.started = Some(at);
                    s.time.updated = at;
                    s.time.completed = None;
                }
            }
            kind::STEP_TASK => {
                if let Some(s) = self.task(&key, at) {
                    s.task_id = str_of("task_id");
                }
            }
            kind::STEP_FINISHED => {
                if let Some(s) = self.task(&key, at) {
                    s.skipped = e.data.get("skipped").and_then(Value::as_bool) == Some(true);
                    s.state = if s.skipped {
                        StepState::Cancelled
                    } else {
                        StepState::Completed
                    };
                    s.result = e.data.get("value").cloned();
                    if let Some(id) = str_of("task_id") {
                        s.task_id = Some(id);
                    }
                    s.time.completed = Some(at);
                }
            }
            kind::STEP_FAILED => {
                if let Some(s) = self.task(&key, at) {
                    s.state = StepState::Failed;
                    s.error = str_of("error");
                    s.time.completed = Some(at);
                }
            }
            kind::STEP_CANCELLED => {
                if let Some(s) = self.task(&key, at) {
                    s.state = StepState::Cancelled;
                    s.time.completed = Some(at);
                }
            }
            kind::PAUSED => {
                self.run.status = Status::Paused;
                self.run.reason = str_of("reason");
                self.settle(StepState::Interrupted, at);
            }
            kind::COMPLETED => {
                self.run.status = Status::Completed;
                self.run.result = e.data.get("result").cloned();
                self.run.time.completed = Some(at);
                self.finish_phase(at);
            }
            kind::FAILED => {
                self.run.status = Status::Failed;
                self.run.error = str_of("error");
                self.run.time.completed = Some(at);
                self.settle(StepState::Interrupted, at);
            }
            kind::CANCELLED => {
                self.run.status = Status::Cancelled;
                self.run.time.completed = Some(at);
                self.settle(StepState::Cancelled, at);
            }
            _ => {}
        }
    }

    fn step(&mut self, id: String, kind: StepKind, title: &str, at: f64) -> &mut Step {
        let i = self.steps.len();
        self.steps.push(Step {
            run_id: self.run.id.clone(),
            id,
            kind,
            title: title.to_owned(),
            state: StepState::Pending,
            attempt: 1.0,
            input: None,
            result: None,
            error: None,
            task_id: None,
            skipped: false,
            index: None,
            phase: None,
            agent: None,
            model: None,
            time: StepTime {
                created: at,
                updated: at,
                started: None,
                completed: None,
            },
        });
        &mut self.steps[i]
    }

    fn task(&mut self, key: &str, at: f64) -> Option<&mut Step> {
        let s = self
            .steps
            .iter_mut()
            .find(|s| s.kind == StepKind::Task && s.id == key)?;
        s.time.updated = at;
        Some(s)
    }

    fn finish_phase(&mut self, at: f64) {
        for s in self
            .steps
            .iter_mut()
            .filter(|s| s.kind == StepKind::Phase && s.state == StepState::Running)
        {
            s.state = StepState::Completed;
            s.time.completed = Some(at);
            s.time.updated = at;
        }
    }

    fn settle(&mut self, to: StepState, at: f64) {
        for s in self
            .steps
            .iter_mut()
            .filter(|s| s.kind == StepKind::Task && s.state == StepState::Running)
        {
            s.state = to;
            s.time.updated = at;
        }
    }
}

fn ms(t: i64) -> f64 {
    t as f64
}
