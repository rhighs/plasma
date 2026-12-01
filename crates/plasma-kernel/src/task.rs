//! Subagent tasks: a child session run on behalf of a parent. Each change is
//! a full `task.updated` snapshot on the parent's log, so replay and a
//! reconnecting client never need earlier events to render a task.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use plasma_provider::{Effort, Usage};
use plasma_store::{Event, Reader};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::OwnedSemaphorePermit;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::ends::Wait;
use crate::notify::Note;
use crate::{Error, Job, Kernel, NewSession, Result, agent, ev, id, kind, now};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub parent_id: String,
    pub session_id: String,
    #[serde(default, deserialize_with = "agent_type")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// `agent`, `shell` or `resumed`.
    #[serde(default = "agent_kind")]
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub model: Option<String>,
    pub background: bool,
    /// `pending`, `running`, `waiting`, `completed`, `failed` or `cancelled`.
    pub status: String,
    pub attempt: u32,
    pub result: Option<String>,
    pub error: Option<String>,
    /// The output file of a `shell` task.
    #[serde(default)]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    pub created: i64,
    pub updated: i64,
    pub started: Option<i64>,
    pub completed: Option<i64>,
}

fn agent_type<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|a| a != "build"))
}

pub(crate) const FOREGROUND_GRACE: Duration = Duration::from_secs(2);

fn agent_kind() -> String {
    "agent".into()
}

impl Task {
    pub fn done(&self) -> bool {
        matches!(self.status.as_str(), "completed" | "failed" | "cancelled")
    }

    /// What the parent's tool call reads while the task runs detached.
    pub(crate) fn background_note(&self) -> String {
        format!(
            "Task {} (\"{}\") is still running in the background; you will be notified when it finishes.",
            self.id, self.title
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct AgentSpec {
    /// An agent type the operator picked; `None` runs a plain subagent.
    pub agent: Option<String>,
    pub description: String,
    pub prompt: String,
    pub model: Option<String>,
    pub call_id: Option<String>,
    /// The child's working directory; the parent's when `None`.
    pub dir: Option<String>,
    /// The name teammates address on the board; the session slug otherwise.
    pub name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentResult {
    pub task_id: String,
    pub session_id: String,
    pub attempt: u32,
    /// `completed`, `failed` or `cancelled`.
    pub status: String,
    pub text: String,
    pub error: Option<String>,
    pub usage: Usage,
    pub cost: f64,
}

pub(crate) struct Live {
    pub(crate) task: Task,
    cancel: CancellationToken,
    pub(crate) bg: Option<JoinHandle<()>>,
}

/// A git worktree a writing subagent works in, so parallel writers never
/// touch the same checkout.
#[derive(Debug, Clone)]
pub(crate) struct Worktree {
    /// The worktree's root.
    pub root: String,
    /// Where the child starts: the parent's directory mapped into the worktree.
    pub dir: String,
    pub branch: String,
    /// The commit the branch starts from.
    pub base: String,
}

async fn git(dir: &str, args: &[&str]) -> std::result::Result<String, String> {
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .await
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Adds a worktree of the checkout holding `dir` under `<data>/worktrees`, on
/// a new branch `plasma/<name>-<id>` from the current `HEAD`.
pub(crate) async fn worktree(
    data: &Path,
    dir: &str,
    name: Option<&str>,
) -> std::result::Result<Worktree, String> {
    let top = git(dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| format!("workspace worktree needs a git checkout; {dir} is not in one"))?;
    let base = git(&top, &["rev-parse", "--short", "HEAD"]).await?;
    let tag = id("wt");
    let tag = tag.get(tag.len().saturating_sub(6)..).unwrap_or(&tag);
    let stem = name.unwrap_or("agent");
    let branch = format!("plasma/{stem}-{tag}");
    let root = data.join("worktrees").join(format!("{stem}-{tag}"));
    if let Some(p) = root.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let root_s = root.to_string_lossy().into_owned();
    git(
        &top,
        &["worktree", "add", "-q", "-b", &branch, &root_s, "HEAD"],
    )
    .await?;
    let rel = Path::new(dir)
        .canonicalize()
        .ok()
        .zip(Path::new(&top).canonicalize().ok())
        .and_then(|(d, t)| d.strip_prefix(&t).ok().map(Path::to_path_buf))
        .unwrap_or_default();
    let start = root.join(rel);
    Ok(Worktree {
        dir: if start.is_dir() {
            start.to_string_lossy().into_owned()
        } else {
            root_s.clone()
        },
        root: root_s,
        branch,
        base,
    })
}

/// The newest snapshot of each task in `evs`, oldest task first.
pub fn fold(evs: &[Event]) -> Vec<Task> {
    let mut out: Vec<Task> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for t in evs
        .iter()
        .filter(|e| e.kind == kind::TASK_UPDATED)
        .filter_map(|e| Task::deserialize(e.data.get("task")?).ok())
    {
        match at.get(&t.id) {
            Some(&i) => out[i] = t,
            None => {
                at.insert(t.id.clone(), out.len());
                out.push(t);
            }
        }
    }
    out
}

/// The resumed tasks not yet done, across every parent. Only the snapshots of
/// resumed tasks are decoded.
pub fn attached(r: &Reader) -> plasma_store::Result<Vec<Task>> {
    let evs = r.events_where(kind::TASK_UPDATED, "$.task.kind", "resumed")?;
    Ok(fold(&evs).into_iter().filter(|t| !t.done()).collect())
}

pub(crate) fn snapshot(t: &Task) -> plasma_store::NewEvent {
    ev(&t.parent_id, kind::TASK_UPDATED, json!({ "task": t }))
}

impl Kernel {
    pub async fn tasks(&self, parent: &str) -> Result<Vec<Task>> {
        let parent = parent.to_owned();
        self.query(move |r| Ok(fold(&r.aggregate_of(&parent, &[kind::TASK_UPDATED])?)))
            .await
    }

    pub async fn task(&self, task_id: &str) -> Result<Option<Task>> {
        if let Some(l) = self.live_tasks().get(task_id) {
            return Ok(Some(l.task.clone()));
        }
        let task_id = task_id.to_owned();
        self.query(move |r| {
            let evs = r.events_where(kind::TASK_UPDATED, "$.task.id", &task_id)?;
            Ok(fold(&evs).into_iter().next())
        })
        .await
    }

    /// Returns false when the task is not running.
    pub fn cancel_task(&self, task_id: &str) -> bool {
        let child = {
            let live = self.live_tasks();
            let Some(l) = live.get(task_id) else {
                return false;
            };
            l.cancel.cancel();
            (!l.task.session_id.is_empty()).then(|| l.task.session_id.clone())
        };
        if let Some(child) = child {
            self.cancel_children(&child);
        }
        true
    }

    /// Runs a finished task again in its child session, in the background.
    pub async fn restart_task(&self, task_id: &str) -> Result<Task> {
        let mut t = self
            .task(task_id)
            .await?
            .ok_or_else(|| Error::Agent(format!("unknown task {task_id}")))?;
        if t.kind == "shell" {
            return Err(Error::Agent("a shell task cannot be restarted".into()));
        }
        if t.kind == "resumed" {
            return Err(Error::Agent("a resumed task cannot be restarted".into()));
        }
        if !t.done() {
            return Err(Error::Busy(t.session_id));
        }
        let now = now();
        t.attempt += 1;
        t.status = "running".into();
        t.background = true;
        t.result = None;
        t.error = None;
        t.started = Some(now);
        t.completed = None;
        t.updated = now;
        let token = CancellationToken::new();
        self.track(&t, &token);
        if let Err(e) = self.save(&t).await {
            self.live_tasks().remove(&t.id);
            return Err(e);
        }
        self.background(t.clone(), token);
        Ok(t)
    }

    /// The `agent` tool: a plain subagent.
    pub(crate) async fn agent_tool(
        &self,
        parent: &str,
        call_id: &str,
        input: &Value,
        cancel: &CancellationToken,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        let str_of = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_owned);
        let spec = AgentSpec {
            agent: None,
            description: str_of("description").unwrap_or_default(),
            prompt: str_of("prompt")
                .ok_or_else(|| plasma_tools::Error::Args("prompt is required".into()))?,
            model: match input.get("model") {
                None | Some(Value::Null) => None,
                Some(Value::String(tier))
                    if matches!(tier.as_str(), "fast" | "strong" | "inherit") =>
                {
                    match tier.as_str() {
                        "fast" => self.inner.cfg.fast_model.clone(),
                        "strong" => self.inner.cfg.strong_model.clone(),
                        _ => None,
                    }
                }
                Some(Value::String(requested)) => {
                    let base = if let Some((base, effort)) = requested.split_once('#') {
                        effort
                            .parse::<Effort>()
                            .map_err(plasma_tools::Error::Args)?;
                        base
                    } else {
                        requested.as_str()
                    };
                    let Some((provider, _)) = base
                        .split_once('/')
                        .filter(|(provider, model)| !provider.is_empty() && !model.is_empty())
                    else {
                        return Err(plasma_tools::Error::Args(format!(
                            "unsupported model or tier `{requested}`: use `<provider>/<model>` or omit model to inherit the parent"
                        )));
                    };
                    // Only model-issued overrides may fall back for an unknown provider.
                    self.inner
                        .providers
                        .read()
                        .unwrap_or_else(PoisonError::into_inner)
                        .iter()
                        .any(|configured| configured.name == provider)
                        .then(|| requested.clone())
                }
                Some(_) => return Err(plasma_tools::Error::Args("model must be a string".into())),
            },
            call_id: Some(call_id.to_owned()),
            dir: None,
            name: str_of("name")
                .map(|n| n.trim().trim_start_matches('@').to_owned())
                .filter(|n| {
                    !n.is_empty()
                        && n.len() <= 40
                        && n.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                }),
        };
        let bg = input.get("run_in_background").and_then(Value::as_bool) == Some(true);
        let mut spec = spec;
        let isolated = match input.get("workspace").and_then(Value::as_str) {
            None | Some("inherit") => None,
            Some("worktree") => {
                let p = self
                    .session(parent)
                    .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
                let w = worktree(&self.inner.dir, &p.directory, spec.name.as_deref())
                    .await
                    .map_err(plasma_tools::Error::Failed)?;
                spec.dir = Some(w.dir.clone());
                Some(w)
            }
            Some(other) => {
                return Err(plasma_tools::Error::Args(format!(
                    "unknown workspace `{other}`: use inherit or worktree"
                )));
            }
        };
        let mut out = self.delegate(parent, spec, bg, cancel).await;
        if let (Some(w), Ok(o)) = (&isolated, &mut out) {
            o.text = format!(
                "[worktree {} on branch {}; review with `git -C {} diff {}...{}`, then merge or `git worktree remove` it]\n\n{}",
                w.root, w.branch, w.root, w.base, w.branch, o.text
            );
        }
        out
    }

    /// Runs a subagent as a tool call. A failed or cancelled child is the
    /// call's error.
    pub(crate) async fn delegate(
        &self,
        parent: &str,
        spec: AgentSpec,
        bg: bool,
        cancel: &CancellationToken,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        let fail = |e: Error| plasma_tools::Error::Failed(e.to_string());
        let output = |text| plasma_tools::Output {
            text,
            ..plasma_tools::Output::default()
        };
        if bg {
            let (t, token) = self
                .start_task(parent, spec, None, true)
                .await
                .map_err(fail)?;
            let text = format!(
                "Started \"{}\" in the background; you will be notified when it finishes.",
                t.title
            );
            self.background(t, token);
            return Ok(output(text));
        }
        let (t, token) = self
            .start_task(parent, spec, None, false)
            .await
            .map_err(fail)?;
        let k = self.clone();
        let child = t.clone();
        let child_token = token.clone();
        let mut run = Box::pin(async move { k.finish_task(child, child_token).await });
        let r = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                token.cancel();
                run.await
            }
            r = &mut run => r,
            () = tokio::time::sleep(FOREGROUND_GRACE) => {
                if let Some((t, saved)) = self.detach(&t.id).await {
                    let text = t.background_note();
                    if saved.is_err() {
                        token.cancel();
                    }
                    self.finish_background(t, run);
                    saved.map_err(fail)?;
                    return Ok(output(text));
                }
                run.await
            }
        }
        .map_err(fail)?;
        match r.status.as_str() {
            "completed" => Ok(output(r.text)),
            "cancelled" => Err(plasma_tools::Error::Cancelled),
            _ => Err(plasma_tools::Error::Failed(r.error.unwrap_or(r.text))),
        }
    }

    /// Turns a running foreground task into a background one and records it,
    /// unless it settled first.
    async fn detach(&self, id: &str) -> Option<(Task, Result<()>)> {
        let _snap = self.inner.snap.lock().await;
        let t = self.live_tasks().get_mut(id).map(|l| {
            l.task.background = true;
            l.task.updated = now();
            l.task.clone()
        })?;
        let saved = self.append(vec![snapshot(&t)]).await.map(drop);
        Some((t, saved))
    }

    /// Marks the task running in `child` as waiting on the operator, or back
    /// to running.
    pub(crate) async fn task_waiting(&self, child: &str, waiting: bool) {
        let _snap = self.inner.snap.lock().await;
        if !waiting && self.asks().values().any(|p| p.sid == child) {
            return;
        }
        let snapshots = self
            .live_tasks()
            .values_mut()
            .filter(|l| {
                l.task.session_id == child
                    && matches!(l.task.status.as_str(), "running" | "waiting")
            })
            .map(|l| {
                l.task.status = if waiting { "waiting" } else { "running" }.into();
                l.task.updated = now();
                snapshot(&l.task)
            })
            .collect::<Vec<_>>();
        if !snapshots.is_empty() {
            let _ = self.append(snapshots).await;
        }
    }

    /// Cancels every running task under `parent`, foreground or background,
    /// including nested tasks (such as background shells) owned by child sessions.
    pub(crate) fn cancel_children(&self, parent: &str) {
        let live = self.live_tasks();
        let mut queue = VecDeque::new();
        let mut seen = HashSet::new();
        queue.push_back(parent.to_owned());
        seen.insert(parent.to_owned());
        while let Some(owner) = queue.pop_front() {
            for l in live.values().filter(|l| l.task.parent_id == owner) {
                l.cancel.cancel();
                if !l.task.session_id.is_empty() && seen.insert(l.task.session_id.clone()) {
                    queue.push_back(l.task.session_id.clone());
                }
            }
        }
    }

    /// Stops background waiters without recording an outcome, so the next
    /// start marks their tasks interrupted, and awaits their cancellation so
    /// child shell process groups are reaped before shutdown returns.
    pub(crate) async fn abort_tasks(&self) {
        let handles: Vec<_> = {
            let mut live = self.live_tasks();
            let mut handles = Vec::new();
            for l in live.values_mut() {
                if let Some(h) = l.bg.take() {
                    h.abort();
                    handles.push(h);
                }
            }
            handles
        };
        for h in handles {
            let _ = h.await;
        }
        for l in self.live_tasks().values() {
            l.cancel.cancel();
        }
    }

    pub(crate) async fn start_task(
        &self,
        parent: &str,
        spec: AgentSpec,
        effort: Option<&str>,
        background: bool,
    ) -> Result<(Task, CancellationToken)> {
        let p = self.session(parent)?;
        let defs = self.agent_defs(Path::new(&p.directory));
        let def = spec
            .agent
            .as_deref()
            .map(|a| {
                agent::find(&defs, a)
                    .ok_or_else(|| Error::Agent(format!("unknown agent type `{a}`")))
            })
            .transpose()?;
        if let Some(model) = &spec.model
            && !model.contains('/')
        {
            return Err(Error::NoModel(format!(
                "unsupported model or tier `{model}`: use a configured `<provider>/<model>`"
            )));
        }
        let mut model = spec
            .model
            .clone()
            .or_else(|| {
                def.and_then(|d| d.model.clone())
                    .filter(|m| m.contains('/'))
            })
            .or(self.selected_for(&p)?);
        if let Some(effort) = effort {
            let selected = model
                .as_deref()
                .or(self.inner.cfg.model.as_deref())
                .ok_or_else(|| Error::NoModel("no model selected for agent effort".into()))?;
            let selected = self.describe_model(selected)?;
            model = Some(format!("{}#{effort}", selected.full));
        }
        if (effort.is_some() || spec.model.as_ref().is_some_and(|m| m.contains('#')))
            && let Some(model) = &model
        {
            let selected = self.describe_model(model)?;
            let levels = selected.provider.levels(&selected.id);
            if !levels.efforts.contains(&selected.effort) {
                return Err(Error::NoModel(format!(
                    "{} does not support effort `{}`",
                    selected.full, selected.effort
                )));
            }
        }
        let child = self
            .create(NewSession {
                title: spec.description.clone(),
                directory: spec.dir.clone().unwrap_or(p.directory),
                model: model.clone(),
                agent: def.map(|d| d.name.clone()),
                parent_id: Some(parent.to_owned()),
            })
            .await?;
        let now = now();
        let queued = self.inner.cfg.max_agents.is_some();
        let t = Task {
            id: id("task"),
            parent_id: parent.to_owned(),
            slug: spec.name.clone().or(self.session(&child)?.slug),
            session_id: child,
            agent: def.map(|d| d.name.clone()),
            kind: agent_kind(),
            title: spec.description,
            prompt: spec.prompt,
            model,
            background,
            status: if queued { "pending" } else { "running" }.into(),
            attempt: 1,
            result: None,
            error: None,
            log: None,
            call_id: spec.call_id,
            created: now,
            updated: now,
            started: (!queued).then_some(now),
            completed: None,
        };
        let token = CancellationToken::new();
        self.save(&t).await?;
        self.track(&t, &token);
        Ok((t, token))
    }

    pub(crate) async fn finish_task(
        &self,
        t: Task,
        token: CancellationToken,
    ) -> Result<AgentResult> {
        let rid = if t.kind == "resumed" {
            format!("resume:{}", t.id)
        } else {
            format!("task:{}:{}", t.id, t.attempt)
        };
        let (sid, prompt) = (t.session_id.clone(), t.prompt.clone());
        let turn = async {
            let end = self.inner.ends.wait(&sid, Some(&rid));
            self.prompt(&sid, &rid, &prompt).await?;
            self.wait_turn(&sid, end, &token).await
        };
        self.in_slot(t, &token, turn).await
    }

    /// Runs `turn`, the child's turn, once a place is free, and settles the
    /// task before the place is given up.
    async fn in_slot(
        &self,
        t: Task,
        token: &CancellationToken,
        turn: impl Future<Output = Result<String>>,
    ) -> Result<AgentResult> {
        let (_slot, res) = if t.kind == "resumed" {
            (None, turn.await)
        } else {
            match self.slot(&t.id, token).await {
                Ok(Some(slot)) => (Some(slot), turn.await),
                Ok(None) => (None, Ok("interrupted".to_owned())),
                Err(e) => (None, Err(e)),
            }
        };
        self.settle(t, res).await
    }

    /// A place among the children that run at once, `None` when `token` is
    /// cancelled first. The task reads `pending` until it has one.
    async fn slot(
        &self,
        task_id: &str,
        token: &CancellationToken,
    ) -> Result<Option<OwnedSemaphorePermit>> {
        if token.is_cancelled() {
            return Ok(None);
        }
        let slots = Arc::clone(&self.inner.slots);
        let slot = match Arc::clone(&slots).try_acquire_owned() {
            Ok(slot) => slot,
            Err(_) => {
                self.mark(task_id, "pending").await?;
                tokio::select! {
                    biased;
                    () = token.cancelled() => return Ok(None),
                    slot = slots.acquire_owned() => slot.map_err(|_| Error::Stopped)?,
                }
            }
        };
        self.mark(task_id, "running").await?;
        Ok(Some(slot))
    }

    /// Records `status` on the live task, keeping what the parent's call set
    /// on it meanwhile. Nothing is written when it already reads so.
    async fn mark(&self, task_id: &str, status: &str) -> Result<()> {
        let _snap = self.inner.snap.lock().await;
        let snap = self
            .live_tasks()
            .get_mut(task_id)
            .filter(|l| l.task.status != status)
            .map(|l| {
                let now = now();
                l.task.status = status.into();
                l.task.started = (status == "running").then_some(now);
                l.task.updated = now;
                snapshot(&l.task)
            });
        if let Some(snap) = snap {
            self.append(vec![snap]).await?;
        }
        Ok(())
    }

    /// Carries on, in the background, a task a restart interrupted: its child
    /// continues the interrupted turn and the parent is notified at the end.
    pub(crate) fn resume_task(&self, mut t: Task) {
        t.status = "running".into();
        t.background = true;
        t.error = None;
        t.updated = now();
        let token = CancellationToken::new();
        self.track(&t, &token);
        let k = self.clone();
        let child = t.clone();
        self.finish_background(t, async move { k.continue_task(child, token).await });
    }

    async fn continue_task(&self, mut t: Task, token: CancellationToken) -> Result<AgentResult> {
        let c = t.session_id.clone();
        let turns = self
            .query(move |r| Ok(r.aggregate_of(&c, &[kind::TURN_STARTED, kind::TURN_FINISHED])?))
            .await?;
        let resumed = t.kind == "resumed";
        let rid = if resumed {
            format!("resume:{}", t.id)
        } else {
            format!("task:{}:{}", t.id, t.attempt)
        };
        let ran = turns
            .iter()
            .any(|e| e.kind == kind::TURN_STARTED && e.data["request_id"] == rid.as_str());
        let Some(last) = turns.last().filter(|_| ran) else {
            if !resumed {
                t.attempt += 1;
            }
            self.save(&t).await?;
            return self.finish_task(t, token).await;
        };
        self.save(&t).await?;
        if last.kind == kind::TURN_FINISHED && last.data["by"] != "restart" {
            return self.settle(t, Ok(reason(last))).await;
        }
        let sid = t.session_id.clone();
        let turn = async {
            let end = self.inner.ends.wait(&sid, None);
            self.admit(&sid, Job::default())?;
            self.wait_turn(&sid, end, &token).await
        };
        self.in_slot(t, &token, turn).await
    }

    async fn settle(&self, t: Task, res: Result<String>) -> Result<AgentResult> {
        if !t.session_id.is_empty() {
            self.cancel_children(&t.session_id);
        }
        let mut t = self.live_tasks().get(&t.id).map_or(t, |l| l.task.clone());
        let text = self.final_text(&t.session_id).await;
        let (status, error) = match res {
            Ok(r) if r == "interrupted" => ("cancelled", None),
            Ok(r) if r == "failed" || r == "denied" => {
                let error = self
                    .last_error(&t.session_id)
                    .unwrap_or_else(|e| format!("Could not read the agent's failure: {e}"));
                ("failed", Some(error))
            }
            Ok(_) => match &text {
                Ok(_) => ("completed", None),
                Err(e) => (
                    "failed",
                    Some(format!("Could not read the agent's answer: {e}")),
                ),
            },
            Err(e) => ("failed", Some(e.to_string())),
        };
        let text = text.unwrap_or_default();
        let now = now();
        t.status = status.into();
        t.error.clone_from(&error);
        t.result = (status == "completed").then(|| text.clone());
        t.completed = Some(now);
        t.updated = now;
        self.save(&t).await?;
        let (usage, cost) = self.usage(&t.session_id).await.unwrap_or_default();
        Ok(AgentResult {
            task_id: t.id,
            session_id: t.session_id,
            attempt: t.attempt,
            status: status.into(),
            text,
            error,
            usage,
            cost,
        })
    }

    /// Waits for the child's turn to end and returns its reason. `end` was
    /// registered before the turn was admitted, so it follows the child's
    /// first turn end after that. A cancel stops the child and still waits for
    /// a running turn to record its end. A turn the store could not record
    /// fails the wait only when the request `end` follows started it.
    async fn wait_turn(
        &self,
        child: &str,
        mut end: Wait,
        token: &CancellationToken,
    ) -> Result<String> {
        let mut stopping = false;
        loop {
            tokio::select! {
                () = token.cancelled(), if !stopping => {
                    stopping = true;
                    if !self.stop(child) {
                        return Ok("interrupted".into());
                    }
                }
                res = &mut end.rx => {
                    return match res {
                        Ok(Ok(reason)) => Ok(reason),
                        Ok(Err(msg)) => Err(Error::Agent(msg)),
                        Err(_) => Err(Error::Stopped),
                    };
                }
            }
        }
    }

    /// Drops the child's queue and cancels its turn and any nested tasks.
    /// True when a turn is running and will still record its end.
    fn stop(&self, child: &str) -> bool {
        let running = {
            let mut runs = self.runs();
            let Some(r) = runs.get_mut(child) else {
                drop(runs);
                self.cancel_children(child);
                return false;
            };
            let pending = !r.queue.is_empty();
            r.queue.clear();
            if let Some(c) = r.cancel.take() {
                c.cancel();
                true
            } else {
                !pending && r.task.is_some()
            }
        };
        // Close the turn token under `runs` before sweeping nested live tasks
        // so a background shell handoff cannot slip past cancellation.
        self.cancel_children(child);
        running
    }

    fn background(&self, t: Task, token: CancellationToken) {
        let k = self.clone();
        let child = t.clone();
        self.finish_background(t, async move { k.finish_task(child, token).await });
    }

    fn finish_background(
        &self,
        t: Task,
        run: impl Future<Output = Result<AgentResult>> + Send + 'static,
    ) {
        let k = self.clone();
        let id = t.id.clone();
        let h = tokio::spawn(async move {
            let res = run.await;
            if t.kind == "resumed" {
                return;
            }
            let (attempt, status, body) = match res {
                Ok(r) if r.status == "completed" => (r.attempt, r.status, r.text),
                Ok(r) => (r.attempt, r.status, r.error.unwrap_or(r.text)),
                Err(e) => (t.attempt, "failed".into(), e.to_string()),
            };
            k.notify(
                &t.parent_id,
                Note {
                    id: t.id.clone(),
                    attempt,
                    title: t.title.clone(),
                    status,
                    body,
                    row: None,
                },
            );
        });
        self.track_waiter(&id, h);
    }

    pub(crate) fn track_waiter(&self, id: &str, h: JoinHandle<()>) {
        if let Some(l) = self.live_tasks().get_mut(id) {
            l.bg = Some(h);
        }
    }

    pub(crate) fn has_bg(&self, sid: &str) -> bool {
        self.live_tasks()
            .values()
            .any(|l| l.task.parent_id == sid && l.task.background && !l.task.done())
    }

    pub(crate) fn track(&self, t: &Task, token: &CancellationToken) {
        self.live_tasks().insert(
            t.id.clone(),
            Live {
                task: t.clone(),
                cancel: token.clone(),
                bg: None,
            },
        );
    }

    /// Appends the snapshot; a finished task leaves the running set.
    pub(crate) async fn save(&self, t: &Task) -> Result<()> {
        let _snap = self.inner.snap.lock().await;
        {
            let mut live = self.live_tasks();
            if t.done() {
                live.remove(&t.id);
            } else if let Some(l) = live.get_mut(&t.id) {
                l.task = t.clone();
            }
        }
        self.append(vec![snapshot(t)]).await?;
        Ok(())
    }

    async fn final_text(&self, sid: &str) -> Result<String> {
        let sid = sid.to_owned();
        self.query(move |r| Ok(r.final_text(&sid)?.unwrap_or_default()))
            .await
    }

    fn last_error(&self, sid: &str) -> Result<String> {
        Ok(self
            .read(|r| Ok(r.aggregate_of(sid, &[kind::STEP_FAILED, kind::TURN_FINISHED])?))?
            .iter()
            .rev()
            .find_map(|e| e.data.get("error")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| "the agent failed".into()))
    }

    async fn usage(&self, sid: &str) -> Result<(Usage, f64)> {
        let sid = sid.to_owned();
        let evs = self
            .query(move |r| Ok(r.aggregate_of(&sid, &[kind::STEP_FINISHED])?))
            .await?;
        let mut u = Usage::default();
        let mut cost = 0.0;
        for e in evs {
            let n = |k: &str| {
                e.data
                    .pointer(&format!("/usage/{k}"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            };
            u.input += n("input");
            u.output += n("output");
            u.cache_read += n("cache_read");
            u.cache_write += n("cache_write");
            u.reasoning += n("reasoning");
            cost += e.data.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
        }
        Ok((u, cost))
    }
}

pub(crate) fn reason(e: &Event) -> String {
    e.data
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("stop")
        .to_owned()
}

/// Cancels the unfinished tasks a restart cannot carry on and returns the
/// subagents to resume. A shell's process is gone. Each resumed task answers its
/// parent's still-running `agent` call, so the retried parent turn does not
/// dispatch a duplicate.
pub(crate) fn recover(store: &mut plasma_store::Store) -> Result<Vec<Task>> {
    let read = store.reader()?;
    let now = now();
    let mut evs = Vec::new();
    let mut resume = Vec::new();
    let mut candidates: Vec<String> = read
        .recovery()?
        .into_iter()
        .filter(|(sid, rec)| rec.has_open_tasks && !store.is_session_active(sid))
        .map(|(sid, _)| sid)
        .collect();
    candidates.sort();
    for sid in candidates {
        let log = read.aggregate_of(&sid, &[kind::TASK_UPDATED])?;
        for mut t in fold(&log).into_iter().filter(|t| !t.done()) {
            if store.is_session_active(&t.parent_id)
                || (!t.session_id.is_empty() && store.is_session_active(&t.session_id))
            {
                continue;
            }
            if t.kind != "shell" && !t.session_id.is_empty() {
                resume.push(t);
                continue;
            }
            t.status = "cancelled".into();
            t.error = Some("The server restarted while the task ran".into());
            t.completed = Some(now);
            t.updated = now;
            evs.push(snapshot(&t));
        }
    }
    if !evs.is_empty() {
        store.append(evs)?;
    }
    answer_pending_calls(store, &resume)?;
    Ok(resume)
}

/// Completes the parent's `agent` tool parts a restart left running with the
/// resumed tasks, so the retried parent turn reads an answer instead of an
/// interruption and does not start the subagents again. A task answers the
/// call that spawned it; one recorded without a call (before tasks carried
/// it) answers a pending call with its prompt.
fn answer_pending_calls(store: &mut plasma_store::Store, resume: &[Task]) -> Result<()> {
    let mut by_parent: BTreeMap<&str, Vec<&Task>> = BTreeMap::new();
    for t in resume {
        by_parent.entry(&t.parent_id).or_default().push(t);
    }
    let read = store.reader()?;
    let mut evs = Vec::new();
    for (parent, tasks) in by_parent {
        let msgs = read.messages(parent)?.val;
        let mut pending: Vec<(&str, &plasma_store::Part)> = msgs
            .iter()
            .flat_map(|m| m.parts.iter().map(|p| (m.id.as_str(), p)))
            .filter(|(_, p)| {
                p.kind == "tool"
                    && p.data["name"] == "agent"
                    && matches!(p.data["status"].as_str(), Some("pending" | "running"))
            })
            .collect();
        for t in tasks {
            let at = pending.iter().rposition(|(_, p)| match &t.call_id {
                Some(c) => call_of(p) == c,
                None => p.data["input"]["prompt"] == t.prompt.as_str(),
            });
            let Some((mid, p)) = at.map(|i| pending.remove(i)) else {
                continue;
            };
            let mut data = json!({
                "call_id": call_of(p),
                "name": "agent",
                "input": p.data["input"],
                "status": "completed",
                "output": t.background_note(),
            });
            if let Some(extra) = p.data.get("extra") {
                data["extra"] = extra.clone();
            }
            evs.push(ev(
                parent,
                kind::MESSAGE_PART_UPDATED,
                json!({ "message_id": mid, "id": p.id, "kind": "tool", "data": data }),
            ));
        }
    }
    if !evs.is_empty() {
        store.append(evs)?;
    }
    Ok(())
}

fn call_of(p: &plasma_store::Part) -> &str {
    p.data["call_id"]
        .as_str()
        .unwrap_or_else(|| p.id.strip_prefix("tool:").unwrap_or(&p.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    async fn open(dir: &Path) -> std::result::Result<(Kernel, String), Box<dyn std::error::Error>> {
        let k = Kernel::open(dir, Config::new(Vec::new(), dir.join("cred")))?;
        let sid = k
            .create(NewSession {
                title: "t".into(),
                directory: dir.display().to_string(),
                ..NewSession::default()
            })
            .await?;
        Ok((k, sid))
    }

    #[tokio::test]
    async fn a_cancelled_task_does_not_take_a_free_slot() -> Test {
        let tmp = tempfile::tempdir()?;
        let (k, _) = open(&tmp.path().join("data")).await?;
        let token = CancellationToken::new();
        token.cancel();
        assert!(k.slot("task", &token).await?.is_none());
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_detach_never_records_running_after_the_task_settled() -> Test {
        let tmp = tempfile::tempdir()?;
        let (k, sid) = open(&tmp.path().join("data")).await?;
        for i in 0..300 {
            let now = now();
            let mut t = Task {
                id: format!("task_{i}"),
                parent_id: sid.clone(),
                session_id: String::new(),
                agent: None,
                slug: None,
                kind: agent_kind(),
                title: "t".into(),
                prompt: "p".into(),
                model: None,
                background: false,
                status: "running".into(),
                attempt: 1,
                result: None,
                error: None,
                log: None,
                call_id: None,
                created: now,
                updated: now,
                started: Some(now),
                completed: None,
            };
            k.save(&t).await?;
            k.track(&t, &CancellationToken::new());
            t.status = "completed".into();
            t.completed = Some(now);
            let (a, b) = (k.clone(), k.clone());
            let (id, done) = (t.id.clone(), t.clone());
            let detach = tokio::spawn(async move { a.detach(&id).await.map(|(_, r)| r) });
            let settle = tokio::spawn(async move { b.save(&done).await });
            settle.await??;
            if let Some(r) = detach.await? {
                r?;
            }
            let stored = k.task(&t.id).await?.map(|t| t.status);
            assert_eq!(stored.as_deref(), Some("completed"), "round {i}");
        }
        k.shutdown().await;
        Ok(())
    }
}

#[cfg(test)]
mod worktree_tests {
    use super::{
        AgentResult, CancellationToken, Error, Kernel, NewSession, Task, Usage, git, now, worktree,
    };

    #[tokio::test]
    async fn a_writer_gets_its_own_worktree_and_branch_at_the_parent_subdir()
    -> Result<(), Box<dyn std::error::Error>> {
        let repo = tempfile::tempdir()?;
        let data = tempfile::tempdir()?;
        let r = repo.path().to_string_lossy().into_owned();
        git(&r, &["init", "-q"]).await?;
        std::fs::create_dir_all(repo.path().join("crates/a"))?;
        std::fs::write(repo.path().join("crates/a/x.rs"), "fn x() {}\n")?;
        git(&r, &["add", "."]).await?;
        git(
            &r,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--no-verify",
                "-qm",
                "chore(test): init",
            ],
        )
        .await?;
        let sub = repo.path().join("crates/a").to_string_lossy().into_owned();
        let w = worktree(data.path(), &sub, Some("api-writer")).await?;
        assert!(w.branch.starts_with("plasma/api-writer-"), "{w:?}");
        assert!(w.dir.ends_with("crates/a"), "{w:?}");
        assert!(std::path::Path::new(&w.dir).join("x.rs").is_file());
        assert_eq!(
            git(&w.root, &["rev-parse", "--abbrev-ref", "HEAD"]).await?,
            w.branch
        );
        let other = worktree(data.path(), &sub, Some("api-writer")).await?;
        assert_ne!(other.root, w.root);
        Ok(())
    }

    #[tokio::test]
    async fn outside_a_checkout_the_worktree_is_refused() -> Result<(), Box<dyn std::error::Error>>
    {
        let plain = tempfile::tempdir()?;
        let data = tempfile::tempdir()?;
        let err = worktree(data.path(), &plain.path().to_string_lossy(), None)
            .await
            .err()
            .ok_or("expected an error")?;
        assert!(err.contains("needs a git checkout"), "{err}");
        Ok(())
    }

    #[tokio::test]
    async fn task_waiting_stays_waiting_while_another_ask_is_open()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            crate::Config::new(Vec::new(), dir.path().join("cred")),
        )?;
        let parent = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let child = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                parent_id: Some(parent.clone()),
                ..Default::default()
            })
            .await?;
        let at = now();
        let t = Task {
            id: "task_wait_par".into(),
            parent_id: parent,
            session_id: child.clone(),
            agent: None,
            slug: None,
            kind: "agent".into(),
            title: "worker".into(),
            prompt: "work".into(),
            model: None,
            background: true,
            status: "running".into(),
            attempt: 1,
            result: None,
            error: None,
            log: None,
            call_id: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
        };
        k.track(&t, &CancellationToken::new());
        k.save(&t).await?;

        let (tx1, _rx1) = tokio::sync::oneshot::channel();
        let (tx2, _rx2) = tokio::sync::oneshot::channel();
        k.asks().insert(
            "ask1".into(),
            crate::Pending {
                sid: child.clone(),
                call_id: "c1".into(),
                tx: tx1,
            },
        );
        k.asks().insert(
            "ask2".into(),
            crate::Pending {
                sid: child.clone(),
                call_id: "c2".into(),
                tx: tx2,
            },
        );
        k.task_waiting(&child, true).await;
        assert_eq!(
            k.live_tasks().get(&t.id).map(|l| l.task.status.as_str()),
            Some("waiting")
        );

        // Resolving only the first ask must keep the task waiting.
        k.asks().remove("ask1");
        k.task_waiting(&child, false).await;
        assert_eq!(
            k.live_tasks().get(&t.id).map(|l| l.task.status.as_str()),
            Some("waiting")
        );

        // Resolving the last ask flips it back to running.
        k.asks().remove("ask2");
        k.task_waiting(&child, false).await;
        assert_eq!(
            k.live_tasks().get(&t.id).map(|l| l.task.status.as_str()),
            Some("running")
        );
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn restart_task_rolls_back_live_tasks_on_save_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            crate::Config::new(Vec::new(), dir.path().join("cred")),
        )?;
        let parent = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let child = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                parent_id: Some(parent.clone()),
                ..Default::default()
            })
            .await?;
        let at = now();
        let t = Task {
            id: "task_rb".into(),
            parent_id: parent,
            session_id: child,
            agent: None,
            slug: None,
            kind: "agent".into(),
            title: "worker".into(),
            prompt: "work".into(),
            model: None,
            background: true,
            status: "completed".into(),
            attempt: 1,
            result: Some("done".into()),
            error: None,
            log: None,
            call_id: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: Some(at),
        };
        k.save(&t).await?;
        k.shutdown().await;
        let err = k.restart_task(&t.id).await;
        assert!(matches!(err, Err(Error::Stopped)), "{err:?}");
        assert!(
            !k.live_tasks().contains_key(&t.id),
            "live_tasks must be rolled back on save error"
        );
        Ok(())
    }

    #[tokio::test]
    async fn finish_background_notifies_with_settled_attempt()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            crate::Config::new(Vec::new(), dir.path().join("cred")),
        )?;
        let parent = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let at = now();
        let t = Task {
            id: "task_att".into(),
            parent_id: parent.clone(),
            session_id: "ses_child".into(),
            agent: None,
            slug: None,
            kind: "agent".into(),
            title: "worker".into(),
            prompt: "work".into(),
            model: None,
            background: true,
            status: "running".into(),
            attempt: 1,
            result: None,
            error: None,
            log: None,
            call_id: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
        };
        k.track(&t, &CancellationToken::new());
        k.finish_background(t.clone(), async move {
            Ok(AgentResult {
                task_id: t.id,
                session_id: t.session_id,
                attempt: 2,
                status: "completed".into(),
                text: "done".into(),
                error: None,
                usage: Usage::default(),
                cost: 0.0,
            })
        });
        let bg = k.live_tasks().get_mut("task_att").and_then(|l| l.bg.take());
        if let Some(h) = bg {
            let _ = h.await;
        }
        assert_eq!(k.pending_attempts(&parent), vec![("task_att".into(), 2)]);
        k.shutdown().await;
        Ok(())
    }
}
