//! Workflow runs: `plasma-workflow` scripts whose `agent()` calls are subagent
//! tasks of the session that started them. A run's events live under the run
//! ID; the session's log only links to it.

use std::collections::hash_map::Entry;
use std::path::Path;
use std::sync::PoisonError;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use plasma_store::{Event, NewEvent};
use plasma_workflow::{self as wf, AgentCall, AgentOut, Detail};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::notify::Note;
use crate::{AgentSpec, Error, Kernel, Result, ev, id, kind};

mod endurance;

const PARALLEL: usize = 4;

struct Flow {
    k: Kernel,
    sid: String,
}

impl Flow {
    async fn worktree(
        &self,
        call: &AgentCall,
    ) -> std::result::Result<wf::worktree::Worktree, String> {
        let dir = self
            .k
            .session(&self.sid)
            .map_err(|e| e.to_string())?
            .directory;
        let root = self.k.inner.dir.join("worktrees");
        wf::worktree::create(&root, Path::new(&dir), &call.run_id, &call.key).await
    }
}

impl wf::Runner for Flow {
    fn agent(
        &self,
        call: AgentCall,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, std::result::Result<AgentOut, String>> {
        async move {
            let wt = match call.isolation.as_deref() {
                None => None,
                Some("worktree") => Some(self.worktree(&call).await?),
                Some(other) => {
                    return Err(format!(
                        "Workflow agent isolation `{other}` is unsupported; use \"worktree\""
                    ));
                }
            };
            let prompt = match &call.schema {
                Some(s) => format!(
                    "{}\n\nReply with only a JSON object matching this JSON Schema:\n{s}",
                    call.prompt
                ),
                None => call.prompt,
            };
            let spec = AgentSpec {
                agent: call.subagent_type,
                description: call.label,
                prompt,
                model: call.model,
                call_id: None,
                dir: wt.as_ref().map(|w| w.dir.display().to_string()),
            };
            let run = async {
                let (t, token) = self
                    .k
                    .start_task(
                        &self.sid,
                        spec,
                        call.effort.as_deref(),
                        false,
                        Some(&cancel),
                        true,
                    )
                    .await?;
                let task = ev(
                    &call.run_id,
                    wf::kind::STEP_TASK,
                    json!({ "key": call.key, "task_id": t.id, "session_id": t.session_id }),
                );
                if let Err(e) = self.k.append(vec![task]).await {
                    token.cancel();
                    let _ = self.k.finish_task(t, token).await;
                    return Err(e);
                }
                self.k.finish_task(t, token).await
            };
            let r = run.await.map_err(|e| e.to_string());
            let kept = match &wt {
                Some(w) => (wf::worktree::settle(w).await != Ok(wf::worktree::Settled::Retired))
                    .then(|| w.clone()),
                None => None,
            };
            let note = |e: String| match &kept {
                Some(w) => format!(
                    "{e}\nworktree kept at {} on branch {}",
                    w.path.display(),
                    w.branch
                ),
                None => e,
            };
            let r = r.map_err(note)?;
            if r.status != "completed" {
                return Err(note(r.error.unwrap_or(r.status)));
            }
            Ok(AgentOut {
                text: r.text,
                json: None,
                task_id: Some(r.task_id),
                session_id: Some(r.session_id),
                usage: wf::Usage {
                    input: r.usage.input,
                    output: r.usage.output,
                    cost: r.cost,
                },
                worktree: kept,
            })
        }
        .boxed()
    }

    fn endurance(
        &self,
        call: wf::EnduranceCall,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, std::result::Result<Value, String>> {
        async move { endurance::invoke(Path::new("endurance"), &call, cancel).await }.boxed()
    }

    fn record(&self, evs: Vec<NewEvent>) -> BoxFuture<'_, std::result::Result<(), String>> {
        async move {
            self.k
                .append(evs)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        .boxed()
    }
}

fn attempts(history: &[Event]) -> u32 {
    let n = history
        .iter()
        .filter(|e| e.kind == wf::kind::STARTED || e.kind == wf::kind::RESUMED)
        .count();
    u32::try_from(n).unwrap_or(u32::MAX).max(1)
}

fn opted(history: &[Event]) -> bool {
    history
        .iter()
        .find(|e| e.kind == wf::kind::STARTED)
        .is_some_and(|e| e.data["cascade"] == true)
}

fn result_text(v: Value) -> String {
    match v {
        Value::String(s) => s,
        v => v.to_string(),
    }
}

/// The transcript row of a run's note: name, outcome, agents and cost.
fn run_row(history: &[Event], status: &str) -> Option<String> {
    let d = wf::fold(history)?;
    let done = d
        .steps
        .iter()
        .filter(|s| s.kind == wf::StepKind::Task && s.state == wf::StepState::Completed)
        .count();
    let cost: f64 = history
        .iter()
        .filter_map(|e| e.data.pointer("/usage/cost")?.as_f64())
        .fold(0.0, |a, c| a + c);
    let verb = if status == "completed" {
        "finished"
    } else {
        status
    };
    Some(format!(
        "cascade \u{b7} {} {verb} \u{b7} {done}/{} agents \u{b7} ${cost:.2}",
        d.run.workflow, d.run.projection.agents
    ))
}

/// The note a run's parent is owed for the state its log ends in: its
/// result, error or cancellation, or the pause a restart left it in.
pub(crate) fn run_note(history: &[Event]) -> Option<Note> {
    let run = wf::fold(history)?.run;
    let (status, body) = match run.status {
        wf::Status::Completed => ("completed", result_text(run.result.unwrap_or(Value::Null))),
        wf::Status::Failed => ("failed", run.error.unwrap_or_default()),
        wf::Status::Cancelled => ("cancelled", String::new()),
        wf::Status::Paused if run.reason.as_deref() == Some(wf::RESTARTED) => (
            "paused",
            format!(
                "{}. Finished agents are kept: call workflow with resume_from \"{}\" and the script to run the rest.",
                wf::RESTARTED,
                run.id
            ),
        ),
        _ => return None,
    };
    Some(Note {
        id: run.id,
        attempt: attempts(history),
        title: run.workflow,
        status: status.into(),
        body,
        run: true,
        cascade: opted(history),
        row: run_row(history, status),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Plain,
    Cascade,
}

impl Kernel {
    /// Built-ins, then `workflows/` in every `.plasma` layer, outermost
    /// first, plus one error per file that does not parse.
    pub fn workflow_defs(dir: &Path) -> (Vec<wf::Def>, Vec<String>) {
        let global = crate::prompt::global();
        let dirs: Vec<(std::path::PathBuf, wf::Source)> = crate::prompt::layers(dir)
            .into_iter()
            .map(|l| {
                let source = if Some(&l) == global.as_ref() {
                    wf::Source::Global
                } else {
                    wf::Source::Project
                };
                (l.join("workflows"), source)
            })
            .collect();
        wf::discover(&dirs)
    }

    pub async fn start_workflow(
        &self,
        sid: &str,
        def: wf::Def,
        input: Option<String>,
    ) -> Result<Detail> {
        self.start_workflow_with_args(sid, def, input, None).await
    }

    pub async fn start_workflow_with_args(
        &self,
        sid: &str,
        def: wf::Def,
        input: Option<String>,
        args: Option<Value>,
    ) -> Result<Detail> {
        self.launch_workflow(sid, def, input, args, Vec::new(), Mode::Plain)
            .await
    }

    /// Starts a run whose log opens with `replay`, the `(kind, data)` events
    /// of the finished calls an earlier run journaled.
    pub(crate) async fn launch_workflow(
        &self,
        sid: &str,
        def: wf::Def,
        input: Option<String>,
        args: Option<Value>,
        replay: Vec<(String, Value)>,
        mode: Mode,
    ) -> Result<Detail> {
        self.session(sid)?;
        let start = wf::Start {
            run_id: id("wfr"),
            session_id: sid.to_owned(),
            def,
            args: args
                .or_else(|| input.clone().map(Value::String))
                .unwrap_or(Value::Null),
            input,
            parallel: PARALLEL,
        };
        let link = ev(
            sid,
            kind::WORKFLOW_LINKED,
            json!({ "run_id": start.run_id }),
        );
        let mut started = wf::started(&start);
        if mode == Mode::Cascade {
            started.data["cascade"] = json!(true);
        }
        let mut evs = vec![link, started];
        evs.extend(replay.into_iter().map(|(k, d)| ev(&start.run_id, &k, d)));
        let evs = self.append(evs).await?;
        let history: Vec<Event> = evs
            .into_iter()
            .filter(|e| e.aggregate_id == start.run_id)
            .collect();
        let detail = wf::fold(&history)
            .ok_or_else(|| crate::Error::Config("the run did not start".into()))?;
        let ctl = wf::Control::default();
        self.live_workflows()
            .insert(start.run_id.clone(), ctl.clone());
        self.spawn_workflow(start, history, ctl);
        Ok(detail)
    }

    pub async fn save_workflow(
        &self,
        sid: &str,
        run_id: &str,
        name: &str,
        scope: &str,
    ) -> Result<()> {
        use std::io::Write as _;

        let invalid = crate::Error::Invalid;
        if name.is_empty()
            || name.len() > 80
            || !name.as_bytes()[0].is_ascii_alphanumeric()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(invalid("Use 1–80 letters, numbers, hyphens or underscores for the workflow name; start with a letter or number".into()));
        }
        let s = self.session(sid)?;
        let base = match scope {
            "global" => crate::prompt::global().ok_or_else(|| invalid("HOME is not set".into()))?,
            "project" => Path::new(&s.directory).join(".plasma"),
            _ => return Err(invalid("Workflow scope must be project or global".into())),
        };
        let id = run_id.to_owned();
        let h = self.query(move |r| Ok(r.aggregate(&id)?)).await?;
        let start = wf::Start::from_history(&h, PARALLEL).map_err(invalid)?;
        if start.session_id != sid {
            return Err(invalid("The workflow belongs to another session".into()));
        }
        let mut script = start.def.script;
        script.meta.name = name.into();
        let meta =
            serde_json::to_string_pretty(&script.meta).map_err(|e| invalid(e.to_string()))?;
        let source = format!("export const meta = {meta};\n{}", script.body);
        wf::parse(&source).map_err(invalid)?;
        let name = name.to_owned();
        tokio::task::spawn_blocking(move || {
            let dir = base.join("workflows");
            for path in [&base, &dir] {
                match std::fs::symlink_metadata(path) {
                    Ok(m) if !m.is_dir() => {
                        return Err(invalid(format!("Not a real directory: {}", path.display())));
                    }
                    Ok(_) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        std::fs::create_dir(path).map_err(|e| invalid(e.to_string()))?;
                    }
                    Err(e) => return Err(invalid(e.to_string())),
                }
            }
            let mut file =
                tempfile::NamedTempFile::new_in(&dir).map_err(|e| invalid(e.to_string()))?;
            file.write_all(source.as_bytes())
                .map_err(|e| invalid(e.to_string()))?;
            file.persist_noclobber(dir.join(format!("{name}.js")))
                .map_err(|e| invalid(e.to_string()))?;
            Ok(())
        })
        .await
        .map_err(|e| invalid(e.to_string()))?
    }

    pub async fn workflows(&self, sid: &str) -> Result<Vec<Detail>> {
        let sid = sid.to_owned();
        self.query(move |r| {
            let mut out = Vec::new();
            for e in r.aggregate_of(&sid, &[kind::WORKFLOW_LINKED])?.iter() {
                if let Some(d) = e.data.get("run_id").and_then(Value::as_str) {
                    out.extend(wf::fold(&r.aggregate(d)?));
                }
            }
            Ok(out)
        })
        .await
    }

    /// The newest `limit` runs of one session, or of every session, newest
    /// first. Only those runs are read from the store.
    pub async fn recent_workflows(&self, sid: Option<&str>, limit: usize) -> Result<Vec<Detail>> {
        let sid = sid.map(str::to_owned);
        self.query(move |r| {
            let mut linked = match &sid {
                Some(sid) => r.aggregate_of(sid, &[kind::WORKFLOW_LINKED])?,
                None => r.latest_with(kind::WORKFLOW_LINKED, limit)?,
            };
            linked.sort_by_key(|e| std::cmp::Reverse(e.stream_seq));
            linked.truncate(limit);
            let mut out = Vec::new();
            for e in &linked {
                if let Some(d) = e.data.get("run_id").and_then(Value::as_str) {
                    out.extend(wf::fold(&r.aggregate(d)?));
                }
            }
            Ok(out)
        })
        .await
    }

    /// Removes the worktrees the runs of a session kept.
    pub(crate) async fn drop_worktrees(&self, sid: &str) {
        let sid = sid.to_owned();
        let runs = self
            .query(move |r| {
                Ok(r.aggregate_of(&sid, &[kind::WORKFLOW_LINKED])?
                    .iter()
                    .filter_map(|e| e.data.get("run_id").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect::<Vec<_>>())
            })
            .await
            .unwrap_or_default();
        let root = self.inner.dir.join("worktrees");
        for run in runs {
            wf::worktree::remove_run(&root, &run).await;
        }
    }

    pub async fn workflow(&self, run_id: &str) -> Result<Option<Detail>> {
        let id = run_id.to_owned();
        self.query(move |r| Ok(wf::fold(&r.aggregate(&id)?))).await
    }

    /// Stops the run at its next `agent()` boundary; false when it is not live.
    pub fn pause_workflow(&self, run_id: &str) -> bool {
        self.live_workflows()
            .get(run_id)
            .map(|c| c.pause.cancel())
            .is_some()
    }

    /// Skips one running agent of a live run: the agent stops and its
    /// `agent()` call resolves to null, while its siblings keep running.
    pub async fn skip_workflow_step(&self, run_id: &str, step_id: &str) -> Result<()> {
        let ctl = self.live_workflows().get(run_id).cloned();
        let ctl = ctl.ok_or_else(|| Error::Invalid(format!("workflow {run_id} is not running")))?;
        ctl.step(step_id, wf::StepAction::Skip)
            .await
            .map_err(Error::Invalid)
    }

    /// Restarts the live workflow agent running `task_id` as a new attempt in
    /// a new child task and returns that task's id; None when no live
    /// workflow runs that task.
    pub(crate) async fn restart_workflow_task(&self, task_id: &str) -> Result<Option<String>> {
        let live: Vec<(String, wf::Control)> = self
            .live_workflows()
            .iter()
            .map(|(id, c)| (id.clone(), c.clone()))
            .collect();
        for (run_id, ctl) in live {
            let Some(step) = self.workflow(&run_id).await?.and_then(|d| {
                d.steps
                    .into_iter()
                    .find(|s| s.task_id.as_deref() == Some(task_id))
            }) else {
                continue;
            };
            let mut rx = self.subscribe();
            ctl.step(&step.id, wf::StepAction::Restart)
                .await
                .map_err(Error::Invalid)?;
            loop {
                let now = self
                    .workflow(&run_id)
                    .await?
                    .and_then(|d| d.steps.into_iter().find(|s| s.id == step.id));
                match now {
                    Some(s) if s.state != wf::StepState::Running => {
                        return Err(Error::Agent(format!(
                            "agent {} stopped before restarting",
                            step.id
                        )));
                    }
                    Some(s) if s.task_id.is_some() => return Ok(s.task_id),
                    _ => {}
                }
                if let Err(broadcast::error::RecvError::Closed) = rx.recv().await {
                    return Err(Error::Agent("the kernel stopped".into()));
                }
            }
        }
        Ok(None)
    }

    /// Cancels a live run and its agents, or ends a stopped one.
    pub async fn cancel_workflow(&self, run_id: &str) -> Result<()> {
        if let Some(c) = self.live_workflows().get(run_id) {
            c.cancel.cancel();
            return Ok(());
        }
        self.append(vec![ev(run_id, wf::kind::CANCELLED, json!({}))])
            .await?;
        Ok(())
    }

    /// Resumes a paused run, or retries a failed or cancelled one: finished
    /// `agent()` calls replay from the journal. False when the run is live.
    /// The run is claimed before its history is read, so concurrent retries
    /// start it once and the replay sees every event of the previous attempt.
    pub async fn continue_workflow(&self, run_id: &str) -> Result<bool> {
        let ctl = match self.live_workflows().entry(run_id.to_owned()) {
            Entry::Occupied(_) => return Ok(false),
            Entry::Vacant(v) => v.insert(wf::Control::default()).clone(),
        };
        let start = self.read(|r| Ok(r.aggregate(run_id)?)).and_then(|h| {
            wf::Start::from_history(&h, PARALLEL)
                .map(|s| (s, h))
                .map_err(crate::Error::Config)
        });
        let (start, history) = match start {
            Ok(v) => v,
            Err(e) => {
                self.live_workflows().remove(run_id);
                return Err(e);
            }
        };
        self.spawn_workflow(start, history, ctl);
        Ok(true)
    }

    fn spawn_workflow(&self, start: wf::Start, history: Vec<Event>, ctl: wf::Control) {
        let flow = Flow {
            k: self.clone(),
            sid: start.session_id.clone(),
        };
        let cascade = opted(&history);
        tokio::spawn(async move {
            let run_id = start.run_id.clone();
            let title = start.def.script.meta.name.clone();
            let end = wf::run(&flow, start, &history, ctl).await;
            flow.k.live_workflows().remove(&run_id);
            let id = run_id.clone();
            let h = flow
                .k
                .query(move |r| Ok(r.aggregate(&id)?))
                .await
                .unwrap_or(history);
            let attempt = attempts(&h);
            let (status, body) = match end {
                wf::End::Completed(v) => ("completed", result_text(v)),
                wf::End::Failed(e) => ("failed", e),
                wf::End::Cancelled => ("cancelled", String::new()),
                wf::End::Paused(_) => return,
            };
            flow.k.notify(
                &flow.sid,
                Note {
                    id: run_id,
                    attempt,
                    title,
                    status: status.into(),
                    body,
                    run: true,
                    cascade,
                    row: run_row(&h, status),
                },
            );
        });
    }

    fn live_workflows(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, wf::Control>> {
        self.inner
            .workflows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Pauses every run a previous process left running.
pub(crate) fn recover(store: &mut plasma_store::Store) -> Result<()> {
    let read = store.reader()?;
    let mut evs = Vec::new();
    for e in read.events_with(kind::WORKFLOW_LINKED)? {
        let Some(run_id) = e.data.get("run_id").and_then(Value::as_str) else {
            continue;
        };
        evs.extend(wf::recover(&read.aggregate(run_id)?));
    }
    if !evs.is_empty() {
        store.append(evs)?;
    }
    Ok(())
}
