use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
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
use crate::{
    Admission, Error, Job, Kernel, NewSession, Result, agent, ev, id, kind, now, session_id,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskWorktree {
    pub repo: String,
    pub root: String,
    pub branch: String,
    pub base: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub parent_id: String,
    pub session_id: String,
    #[serde(default, deserialize_with = "agent_type")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default = "agent_kind")]
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub model: Option<String>,
    pub background: bool,
    pub status: String,
    pub attempt: u32,
    pub result: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<TaskWorktree>,
    pub created: i64,
    pub updated: i64,
    pub started: Option<i64>,
    pub completed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<String>,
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

fn free_name(base: String, taken: &HashSet<String>) -> String {
    if !taken.contains(&base.to_lowercase()) {
        return base;
    }
    let mut n = 2;
    loop {
        let name = format!("{base}-{n}");
        if !taken.contains(&name.to_lowercase()) {
            return name;
        }
        n += 1;
    }
}

impl Task {
    pub fn done(&self) -> bool {
        matches!(self.status.as_str(), "completed" | "failed" | "cancelled")
    }

    pub(crate) fn background_note(&self) -> String {
        let slug = self
            .slug
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or_else(String::new, |s| format!(", @{s}"));
        format!(
            "Task {} (\"{}\"{slug}) is still running in the background; you will be notified when it finishes.",
            self.id, self.title
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct AgentSpec {
    pub agent: Option<String>,
    pub description: String,
    pub prompt: String,
    pub model: Option<String>,
    pub call_id: Option<String>,
    pub dir: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentResult {
    pub task_id: String,
    pub session_id: String,
    pub attempt: u32,
    pub status: String,
    pub text: String,
    pub error: Option<String>,
    pub usage: Usage,
    pub cost: f64,
    pub stats: Option<String>,
}

pub(crate) struct Live {
    pub(crate) task: Task,
    cancel: CancellationToken,
    pub(crate) bg: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Worktree {
    pub repo: String,
    pub root: String,
    pub dir: String,
    pub branch: String,
    pub base: String,
}

pub fn git_stdout(stdout: Vec<u8>) -> std::result::Result<String, String> {
    let mut text = String::from_utf8(stdout).map_err(|_| "git output is not UTF-8")?;
    if text.ends_with('\n') {
        text.pop();
        #[cfg(windows)]
        if text.ends_with('\r') {
            text.pop();
        }
    }
    Ok(text)
}

const GIT_TIMEOUT: Duration = Duration::from_secs(120);

async fn git(dir: &str, args: &[&str]) -> std::result::Result<String, String> {
    let run = tokio::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(GIT_TIMEOUT, run)
        .await
        .map_err(|_| {
            format!(
                "git {} timed out after {}s",
                args.join(" "),
                GIT_TIMEOUT.as_secs()
            )
        })?
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    git_stdout(out.stdout)
}

pub(crate) struct WorktreePlan {
    repo: String,
    dir: String,
    root: String,
    branch: String,
    base: String,
}

fn plain_path(p: &Path) -> String {
    plasma_tools::strip_windows_verbatim(p.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

async fn plan_worktree(
    data: &Path,
    dir: &str,
    name: Option<&str>,
) -> std::result::Result<WorktreePlan, String> {
    let id = session_id().map_err(|e| e.to_string())?;
    plan_tagged_worktree(data, dir, name, id.get(..8).unwrap_or(&id)).await
}

async fn plan_tagged_worktree(
    data: &Path,
    dir: &str,
    name: Option<&str>,
    tag: &str,
) -> std::result::Result<WorktreePlan, String> {
    let top = git(dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| format!("workspace worktree needs a git checkout; {dir} is not in one"))?;
    let base = git(&top, &["rev-parse", "HEAD"]).await?;
    let stem = name.unwrap_or("agent");
    let branch = format!("plasma/{stem}-{tag}");
    let root = data.join("worktrees").join(format!("{stem}-{tag}"));
    if let Some(p) = root.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let root_s = plain_path(&root);
    if root.symlink_metadata().is_ok() {
        return Err(format!("worktree path {root_s} already exists"));
    }
    let head = format!("refs/heads/{branch}");
    if !git(&top, &["for-each-ref", &head]).await?.is_empty() {
        return Err(format!("worktree branch {branch} already exists"));
    }
    let rel = Path::new(dir)
        .canonicalize()
        .ok()
        .zip(Path::new(&top).canonicalize().ok())
        .and_then(|(d, t)| d.strip_prefix(&t).ok().map(Path::to_path_buf))
        .unwrap_or_default();
    let start = root.join(rel);
    Ok(WorktreePlan {
        repo: top,
        dir: start.to_string_lossy().into_owned(),
        root: root_s,
        branch,
        base,
    })
}

async fn create_worktree(plan: WorktreePlan) -> std::result::Result<Worktree, String> {
    git(
        &plan.repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &plan.branch,
            &plan.root,
            &plan.base,
        ],
    )
    .await?;
    let start = Path::new(&plan.dir);
    Ok(Worktree {
        repo: plan.repo,
        dir: if start.is_dir() {
            plan.dir
        } else {
            plan.root.clone()
        },
        root: plan.root,
        branch: plan.branch,
        base: plan.base,
    })
}

#[cfg(test)]
pub(crate) async fn worktree(
    data: &Path,
    dir: &str,
    name: Option<&str>,
) -> std::result::Result<Worktree, String> {
    let plan = plan_worktree(data, dir, name).await?;
    create_worktree(plan).await
}

async fn remove_worktree(repo: &str, root: &str, branch: &str) -> bool {
    let removed = match git(repo, &["worktree", "remove", "--force", root]).await {
        Ok(_) => true,
        Err(e) => {
            log::warn!("could not remove worktree {root}: {e}");
            false
        }
    };
    if let Err(e) = git(repo, &["worktree", "prune"]).await {
        log::warn!("could not prune worktrees in {repo}: {e}");
    }
    if removed && let Err(e) = git(repo, &["branch", "-D", branch]).await {
        log::warn!("could not delete worktree branch {branch}: {e}");
    }
    removed
}

async fn worktree_is_unmodified(w: &TaskWorktree) -> bool {
    let Ok(status) = git(&w.root, &["status", "--porcelain"]).await else {
        return false;
    };
    if !status.is_empty() {
        return false;
    }
    let Ok(head_ref) = git(&w.root, &["symbolic-ref", "-q", "HEAD"]).await else {
        return false;
    };
    if head_ref.trim() != format!("refs/heads/{}", w.branch) {
        return false;
    }
    let Ok(head_sha) = git(&w.root, &["rev-parse", "HEAD"]).await else {
        return false;
    };
    let Ok(base_sha) = git(&w.root, &["rev-parse", &w.base]).await else {
        return false;
    };
    if head_sha.trim() != base_sha.trim() {
        return false;
    }
    let range = format!("{}..{}", w.base, w.branch);
    let Ok(count) = git(&w.root, &["rev-list", "--count", &range]).await else {
        return false;
    };
    count.trim() == "0"
}

fn worktree_note(root: &str, branch: &str, base: &str) -> String {
    format!(
        "[worktree {root} on branch {branch}; review with `git -C {root} add -AN && git -C {root} diff {base}`; uncommitted work is not on the branch, so commit it there and merge, or apply that diff, before `git worktree remove`]"
    )
}

fn canonicalize_loose(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(cur) {
            let mut out = real;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = cur.file_name() else {
            return path.to_path_buf();
        };
        tail.push(name.to_os_string());
        match cur.parent() {
            Some(p) if !p.as_os_str().is_empty() => cur = p,
            _ => return path.to_path_buf(),
        }
    }
}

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

pub fn attached(r: &Reader) -> plasma_store::Result<Vec<Task>> {
    let evs = r.events_where(kind::TASK_UPDATED, "$.task.kind", "resumed")?;
    let mut out = Vec::new();
    for t in fold(&evs) {
        if !t.done() && r.session(&t.parent_id)?.val.is_some() {
            out.push(t);
        }
    }
    Ok(out)
}

pub(crate) fn agent_completion_note(t: &Task) -> Note {
    let mut body = if t.status == "completed" {
        t.result.clone().unwrap_or_default()
    } else {
        t.error
            .clone()
            .or_else(|| t.result.clone())
            .unwrap_or_default()
    };
    if t.status == "completed"
        && let Some(ref w) = t.worktree
    {
        body = format!("{}\n\n{body}", worktree_note(&w.root, &w.branch, &w.base));
    }
    Note {
        id: t.id.clone(),
        attempt: t.attempt,
        title: t.title.clone(),
        status: t.status.clone(),
        body: with_stats(body, t.stats.as_deref()),
        row: None,
    }
}

fn with_stats(text: String, stats: Option<&str>) -> String {
    match stats {
        Some(s) if !s.is_empty() => format!("{text}\n\n{s}"),
        _ => text,
    }
}

pub(crate) fn run_stats(t: &Task, usage: &Usage, cost: f64) -> String {
    let mut parts = Vec::new();
    if let Some(m) = t.model.as_deref().filter(|m| !m.is_empty()) {
        parts.push(format!("model {m}"));
    }
    let start = t.started.unwrap_or(t.created);
    if let Some(end) = t.completed.filter(|&end| end >= start) {
        parts.push(duration(end - start));
    }
    let input = usage.input + usage.cache_read + usage.cache_write;
    parts.push(format!(
        "{} in / {} out",
        tokens(input),
        tokens(usage.output)
    ));
    if cost >= 0.005 {
        parts.push(format!("${cost:.2}"));
    } else if cost > 0.0 {
        parts.push("<$0.01".into());
    }
    format!("[run: {}]", parts.join(", "))
}

fn duration(ms: i64) -> String {
    let secs = ms / 1000;
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{:.1}k", n as f64 / 1000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

pub(crate) fn snapshot(t: &Task) -> plasma_store::NewEvent {
    ev(&t.parent_id, kind::TASK_UPDATED, json!({ "task": t }))
}

impl Kernel {
    pub(crate) fn worktree_root(&self, dir: &Path) -> Option<PathBuf> {
        let base = canonicalize_loose(&self.inner.dir.join("worktrees"));
        let real = canonicalize_loose(dir);
        let rel = real.strip_prefix(&base).ok()?;
        match rel.components().next()? {
            Component::Normal(name) => Some(base.join(name)),
            _ => None,
        }
    }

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

    pub async fn restart_task(&self, task_id: &str) -> Result<Task> {
        self.require_host("subagents")?;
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
        self.session(&t.parent_id)?;
        self.session(&t.session_id)?;
        if self.running(&t.session_id) {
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
        {
            let mut live = self.live_tasks();
            match live.entry(t.id.clone()) {
                std::collections::hash_map::Entry::Occupied(_) => {
                    return Err(Error::Busy(t.session_id));
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(Live {
                        task: t.clone(),
                        cancel: token.clone(),
                        bg: None,
                    });
                }
            }
        }
        self.sync_task_lock(&t.parent_id);
        self.sync_task_lock(&t.session_id);
        if let Err(e) = self.save(&t).await {
            self.live_tasks().remove(&t.id);
            self.sync_task_lock(&t.parent_id);
            self.sync_task_lock(&t.session_id);
            return Err(e);
        }
        self.background(t.clone(), token, None);
        Ok(t)
    }

    pub(crate) async fn agent_tool(
        &self,
        parent: &str,
        call_id: &str,
        input: &Value,
        cancel: &CancellationToken,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        if self.inner.cfg.docker_child {
            return Err(plasma_tools::Error::Denied(
                "Docker workers cannot delegate".into(),
            ));
        }
        let action = match input.get("action") {
            None | Some(Value::Null) => "spawn",
            Some(Value::String(s)) => s.as_str(),
            Some(_) => return Err(plasma_tools::Error::Args("action must be a string".into())),
        };
        match action {
            "spawn" => self.agent_spawn(parent, call_id, input, cancel).await,
            "models" => self.agent_models(parent).await,
            "set_model" => self.agent_set_model(parent, input).await,
            "stop" => self.agent_stop(parent, input).await,
            "compact" => {
                self.request_compact(parent);
                Ok(plasma_tools::Output {
                    text: "Compacting session context after this step.".into(),
                    ..plasma_tools::Output::default()
                })
            }
            other => Err(plasma_tools::Error::Args(format!(
                "unknown action `{other}`: use spawn, models, set_model, stop, or compact"
            ))),
        }
    }

    fn available_models_hint(&self) -> String {
        let models = self.configured_models();
        if !models.is_empty() {
            return models.join(", ");
        }
        let providers: Vec<String> = self
            .providers()
            .into_iter()
            .map(|p| format!("{}/*", p.name))
            .collect();
        if providers.is_empty() {
            "none configured".into()
        } else {
            providers.join(", ")
        }
    }

    fn resolve_agent_model(
        &self,
        requested: &str,
        allow_inherit: bool,
    ) -> std::result::Result<Option<String>, plasma_tools::Error> {
        let requested = requested.trim();
        if requested.is_empty() {
            return Err(plasma_tools::Error::Args("model must not be empty".into()));
        }
        if requested == "inherit" {
            return if allow_inherit {
                Ok(None)
            } else {
                Err(plasma_tools::Error::Args(format!(
                    "model `inherit` requires a subagent target; available models: {}",
                    self.available_models_hint()
                )))
            };
        }
        let requested = match requested {
            "fast" => match &self.inner.cfg.fast_model {
                Some(m) => m.as_str(),
                None if allow_inherit => return Ok(None),
                None => {
                    return Err(plasma_tools::Error::Args(format!(
                        "tier `fast` is not configured; available models: {}",
                        self.available_models_hint()
                    )));
                }
            },
            "strong" => match &self.inner.cfg.strong_model {
                Some(m) => m.as_str(),
                None if allow_inherit => return Ok(None),
                None => {
                    return Err(plasma_tools::Error::Args(format!(
                        "tier `strong` is not configured; available models: {}",
                        self.available_models_hint()
                    )));
                }
            },
            other => other,
        };
        let (base, effort) = match requested.split_once('#') {
            Some((b, e)) => (
                b,
                Some(e.parse::<Effort>().map_err(plasma_tools::Error::Args)?),
            ),
            None => (requested, None),
        };
        let providers = self.providers();
        let qualified = base.split_once('/');
        if qualified.is_some_and(|(p, m)| p.is_empty() || m.is_empty()) {
            return Err(plasma_tools::Error::Args(format!(
                "invalid model `{requested}`; available models: {}",
                self.available_models_hint()
            )));
        }
        let (provider, model_id) = if let Some((p, mid)) = qualified.and_then(|(name, mid)| {
            providers
                .iter()
                .find(|p| p.name == name)
                .map(|p| (p.clone(), mid))
        }) {
            (p, mid.to_owned())
        } else {
            let mut matches: Vec<_> = providers
                .into_iter()
                .filter(|p| p.model_ids().iter().any(|id| id == base))
                .collect();
            match matches.len() {
                1 => (matches.remove(0), base.to_owned()),
                0 => {
                    if let Some((name, _)) = qualified {
                        return Err(plasma_tools::Error::Args(format!(
                            "unknown provider `{name}` in `{requested}`; available models: {}",
                            self.available_models_hint()
                        )));
                    }
                    return Err(plasma_tools::Error::Args(format!(
                        "unknown model `{requested}`; available models: {}",
                        self.available_models_hint()
                    )));
                }
                _ => {
                    let choices: Vec<String> = matches
                        .iter()
                        .map(|p| format!("{}/{base}", p.name))
                        .collect();
                    return Err(plasma_tools::Error::Args(format!(
                        "ambiguous model `{base}`; specify one of: {}",
                        choices.join(", ")
                    )));
                }
            }
        };
        if let Some(ref e) = effort {
            let levels = provider.levels(&model_id);
            let listed = provider.models.iter().any(|m| m.id == model_id);
            if (!levels.efforts.is_empty() || listed) && !levels.efforts.contains(e) {
                let offered: Vec<&str> = levels.efforts.iter().map(Effort::as_str).collect();
                let msg = if offered.is_empty() {
                    format!("{}/{model_id} does not support effort `{e}`", provider.name)
                } else {
                    format!(
                        "{}/{model_id} does not support effort `{e}`; offered: {}",
                        provider.name,
                        offered.join(", ")
                    )
                };
                return Err(plasma_tools::Error::Args(msg));
            }
        }
        let full = format!("{}/{model_id}", provider.name);
        Ok(Some(match effort {
            Some(e) => format!("{full}#{e}"),
            None => full,
        }))
    }

    async fn agent_spawn(
        &self,
        parent: &str,
        call_id: &str,
        input: &Value,
        cancel: &CancellationToken,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        let str_of = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_owned);
        let model = match input.get("model") {
            None | Some(Value::Null) => None,
            Some(Value::String(requested)) => self.resolve_agent_model(requested, true)?,
            Some(_) => return Err(plasma_tools::Error::Args("model must be a string".into())),
        };
        let name = match input.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                let trimmed = raw.trim().trim_start_matches('@');
                if trimmed.is_empty() {
                    None
                } else if trimmed.len() <= 40
                    && trimmed
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    Some(trimmed.to_owned())
                } else {
                    return Err(plasma_tools::Error::Args(format!(
                        "invalid subagent name `{raw}`: use 1-40 ASCII letters, digits, '-' or '_'"
                    )));
                }
            }
            Some(_) => return Err(plasma_tools::Error::Args("name must be a string".into())),
        };
        let spec = AgentSpec {
            agent: str_of("agent")
                .map(|a| a.trim().to_owned())
                .filter(|a| !a.is_empty()),
            description: str_of("description").unwrap_or_default(),
            prompt: str_of("prompt")
                .ok_or_else(|| plasma_tools::Error::Args("prompt is required".into()))?,
            model,
            call_id: Some(call_id.to_owned()),
            dir: None,
            name,
        };
        let bg = input.get("run_in_background").and_then(Value::as_bool) == Some(true);
        let isolate = match input.get("workspace").and_then(Value::as_str) {
            None | Some("inherit") => false,
            Some("worktree") => true,
            Some(other) => {
                return Err(plasma_tools::Error::Args(format!(
                    "unknown workspace `{other}`: use inherit or worktree"
                )));
            }
        };
        match input.get("isolation") {
            None | Some(Value::Null) => {}
            Some(Value::String(mode)) if mode == "inherit" => {}
            Some(Value::String(mode)) if mode == "docker" => {
                self.require_host("dedicated Docker workers")
                    .map_err(|e| plasma_tools::Error::Args(e.to_string()))?;
                if bg || isolate || spec.agent.is_some() || spec.name.is_some() {
                    return Err(plasma_tools::Error::Args("Docker workers run in the foreground without worktrees, names or agent profiles".into()));
                }
                return self
                    .docker_child(parent, &spec.description, &spec.prompt, spec.model, cancel)
                    .await;
            }
            _ => {
                return Err(plasma_tools::Error::Args(
                    "isolation must be inherit or docker".into(),
                ));
            }
        }
        self.delegate(parent, spec, bg, isolate, cancel).await
    }

    async fn agent_models(
        &self,
        parent: &str,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        let s = self
            .session(parent)
            .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
        let current = self
            .selected_for(&s)
            .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?
            .unwrap_or_else(|| "none".into());
        let mut lines = vec![format!("current: {current}")];
        let tiers = [
            ("fast", self.inner.cfg.fast_model.as_deref()),
            ("strong", self.inner.cfg.strong_model.as_deref()),
        ];
        for (tier, m) in tiers {
            lines.push(format!("{tier}: {}", m.unwrap_or("not set (uses current)")));
        }
        lines.push("models (price in $ per 1M tokens in/out):".into());
        let providers = self.providers();
        if providers.is_empty() {
            lines.push("- (none configured)".into());
        } else {
            for p in &providers {
                let ids = p.model_ids();
                if ids.is_empty() {
                    lines.push(format!("- {}/* (custom models accepted)", p.name));
                    continue;
                }
                for id in &ids {
                    let spec = p.spec(id);
                    let mut meta = Vec::new();
                    if let Some(ctx) = spec.context {
                        if ctx >= 1_000_000 && ctx % 1_000_000 == 0 {
                            meta.push(format!("ctx={}M", ctx / 1_000_000));
                        } else if ctx >= 1000 {
                            meta.push(format!("ctx={}k", ctx / 1000));
                        } else {
                            meta.push(format!("ctx={ctx}"));
                        }
                    }
                    if !spec.levels.efforts.is_empty() {
                        let effs: Vec<&str> =
                            spec.levels.efforts.iter().map(Effort::as_str).collect();
                        meta.push(format!("efforts={}", effs.join(",")));
                    }
                    if let Some(price) = p.price(id) {
                        meta.push(if price.input == 0.0 && price.output == 0.0 {
                            "price=plan".into()
                        } else {
                            format!("price={}/{}", price.input, price.output)
                        });
                    }
                    let full = format!("{}/{}", p.name, id);
                    for (tier, m) in tiers {
                        if m.is_some_and(|m| m.split('#').next() == Some(full.as_str())) {
                            meta.push(tier.into());
                        }
                    }
                    if meta.is_empty() {
                        lines.push(format!("- {}/{}", p.name, id));
                    } else {
                        lines.push(format!("- {}/{} ({})", p.name, id, meta.join(", ")));
                    }
                }
            }
        }
        let mut tasks = self
            .tasks(parent)
            .await
            .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
        {
            let live = self.live_tasks();
            for t in &mut tasks {
                if let Some(l) = live.get(&t.id) {
                    *t = l.task.clone();
                }
            }
        }
        let subagents: Vec<Task> = tasks.into_iter().filter(|t| t.kind != "shell").collect();
        if !subagents.is_empty() {
            lines.push("subagents:".into());
            let active: Vec<&Task> = subagents.iter().filter(|t| !t.done()).collect();
            let recent: Vec<&Task> = subagents
                .iter()
                .rev()
                .filter(|t| t.done())
                .take(10)
                .collect();
            for t in active.into_iter().chain(recent) {
                let name = t.slug.as_deref().unwrap_or(&t.title);
                let model = t.model.as_deref().unwrap_or(&current);
                let stats = t
                    .stats
                    .as_deref()
                    .map_or_else(String::new, |s| format!(" {s}"));
                lines.push(format!(
                    "- {name} (task_id={}, status={}, model={model}){stats}",
                    t.id, t.status
                ));
            }
        }
        Ok(plasma_tools::Output {
            text: lines.join("\n"),
            ..plasma_tools::Output::default()
        })
    }

    async fn subagent_target(
        &self,
        parent: &str,
        target: &str,
    ) -> std::result::Result<Task, plasma_tools::Error> {
        let matched = self
            .find_subagent_task(parent, target.trim_start_matches('@'))
            .await
            .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
        if let Some(task) = matched {
            return Ok(task);
        }
        let known: Vec<String> = self
            .tasks(parent)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|t| t.kind != "shell")
            .map(|t| {
                let name = t.slug.as_deref().unwrap_or(&t.title);
                format!("{name} ({})", t.id)
            })
            .collect();
        let suffix = if known.is_empty() {
            "no subagents exist in this session".into()
        } else {
            format!("known subagents: {}", known.join(", "))
        };
        Err(plasma_tools::Error::Args(format!(
            "unknown subagent target `{target}`; {suffix}"
        )))
    }

    async fn agent_stop(
        &self,
        parent: &str,
        input: &Value,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        let target = input
            .get("target")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("self"))
            .ok_or_else(|| {
                plasma_tools::Error::Args("stop needs target: a subagent name or task id".into())
            })?;
        let task = self.subagent_target(parent, target).await?;
        let name = task.slug.as_deref().unwrap_or(&task.title).to_owned();
        if task.done() || !self.cancel_task(&task.id) {
            return Err(plasma_tools::Error::Args(format!(
                "subagent {name} ({}) is not running; status={}",
                task.id, task.status
            )));
        }
        Ok(plasma_tools::Output {
            text: format!("Stopping subagent {name} ({}).", task.id),
            ..plasma_tools::Output::default()
        })
    }

    async fn agent_set_model(
        &self,
        parent: &str,
        input: &Value,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        let requested = input
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| plasma_tools::Error::Args("model is required for set_model".into()))?;
        let target = match input.get("target") {
            None | Some(Value::Null) => "self",
            Some(Value::String(s)) if s.trim().is_empty() => "self",
            Some(Value::String(s)) => s.trim(),
            Some(_) => return Err(plasma_tools::Error::Args("target must be a string".into())),
        };
        let is_self = target.eq_ignore_ascii_case("self");
        let resolved = match self.resolve_agent_model(requested, !is_self)? {
            Some(m) => m,
            None => {
                let p = self
                    .session(parent)
                    .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
                self.selected_for(&p)
                    .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?
                    .ok_or_else(|| {
                        plasma_tools::Error::Args(format!(
                            "parent has no model to inherit; available models: {}",
                            self.available_models_hint()
                        ))
                    })?
            }
        };
        self.resolve(&resolved)
            .await
            .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;

        if is_self {
            let s = self
                .session(parent)
                .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
            let old = self
                .selected_for(&s)
                .ok()
                .flatten()
                .unwrap_or_else(|| "none".into());
            self.append(vec![ev(
                parent,
                kind::SESSION_UPDATED,
                json!({ "model": resolved }),
            )])
            .await
            .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
            if let Some(run) = self.runs().get_mut(parent) {
                run.model = None;
            }
            return Ok(plasma_tools::Output {
                text: format!("Switched self model from {old} to {resolved} (active next step)."),
                ..plasma_tools::Output::default()
            });
        }

        let task = self.subagent_target(parent, target).await?;

        let child_sid = task.session_id.clone();
        let old = self
            .session(&child_sid)
            .ok()
            .and_then(|s| self.selected_for(&s).ok().flatten())
            .or_else(|| task.model.clone())
            .unwrap_or_else(|| "none".into());
        let label = task.slug.as_deref().unwrap_or(&task.title).to_owned();
        let task_id = task.id.clone();
        {
            let _snap = self.inner.snap.lock().await;
            let now_ms = now();
            let mut updated_task = self
                .live_tasks()
                .get(&task_id)
                .map_or(task, |l| l.task.clone());
            updated_task.model = Some(resolved.clone());
            updated_task.updated = now_ms;
            self.append(vec![
                ev(
                    &child_sid,
                    kind::SESSION_UPDATED,
                    json!({ "model": resolved }),
                ),
                snapshot(&updated_task),
            ])
            .await
            .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
            if let Some(l) = self.live_tasks().get_mut(&task_id) {
                l.task.model = Some(resolved.clone());
                l.task.updated = now_ms;
            }
            if let Some(run) = self.runs().get_mut(&child_sid) {
                run.model = None;
            }
        }
        Ok(plasma_tools::Output {
            text: format!(
                "Switched subagent {label} ({task_id}) model from {old} to {resolved} (active next step)."
            ),
            ..plasma_tools::Output::default()
        })
    }

    async fn find_subagent_task(&self, parent: &str, target: &str) -> Result<Option<Task>> {
        let matches = |t: &Task, exact: bool| -> bool {
            if t.id == target || t.session_id == target {
                return true;
            }
            let slug = t.slug.as_deref().unwrap_or_default();
            if exact {
                slug == target || t.title == target
            } else {
                slug.eq_ignore_ascii_case(target) || t.title.eq_ignore_ascii_case(target)
            }
        };
        {
            let live = self.live_tasks();
            let mut active: Vec<Task> = live
                .values()
                .filter(|l| l.task.parent_id == parent && l.task.kind != "shell")
                .map(|l| l.task.clone())
                .collect();
            active.sort_by_key(|t| t.created);
            if let Some(t) = active.iter().rev().find(|t| matches(t, true)) {
                return Ok(Some(t.clone()));
            }
            if let Some(t) = active.iter().rev().find(|t| matches(t, false)) {
                return Ok(Some(t.clone()));
            }
        }
        let tasks: Vec<Task> = self
            .tasks(parent)
            .await?
            .into_iter()
            .filter(|t| t.kind != "shell")
            .collect();
        if let Some(t) = tasks.iter().rev().find(|t| matches(t, true)) {
            return Ok(Some(t.clone()));
        }
        Ok(tasks.into_iter().rev().find(|t| matches(t, false)))
    }

    pub(crate) async fn delegate(
        &self,
        parent: &str,
        spec: AgentSpec,
        bg: bool,
        isolate: bool,
        cancel: &CancellationToken,
    ) -> std::result::Result<plasma_tools::Output, plasma_tools::Error> {
        let fail = |e: Error| plasma_tools::Error::Failed(e.to_string());
        let with_wt = |mut text: String, wt: Option<&Worktree>| {
            if let Some(w) = wt {
                text = format!("{}\n\n{text}", worktree_note(&w.root, &w.branch, &w.base));
            }
            plasma_tools::Output {
                text,
                ..plasma_tools::Output::default()
            }
        };
        if bg {
            if cancel.is_cancelled() {
                return Err(plasma_tools::Error::Cancelled);
            }
            let (t, token, wt, permit) = self
                .start_task(parent, spec, None, true, isolate, Some(cancel))
                .await
                .map_err(|e| match e {
                    Error::Agent(ref m) if m == "cancelled" => plasma_tools::Error::Cancelled,
                    other => fail(other),
                })?;
            let slug = t
                .slug
                .as_deref()
                .filter(|s| !s.is_empty())
                .map_or_else(String::new, |s| format!(" (@{s})"));
            let text = format!(
                "Started \"{}\" in the background as task {}{slug}; you will be notified when it finishes.",
                t.title, t.id
            );
            self.background(t, token, permit);
            return Ok(with_wt(text, wt.as_ref()));
        }
        if cancel.is_cancelled() {
            return Err(plasma_tools::Error::Cancelled);
        }
        let (t, token, wt, permit) = self
            .start_task(parent, spec, None, false, isolate, Some(cancel))
            .await
            .map_err(|e| match e {
                Error::Agent(ref m) if m == "cancelled" => plasma_tools::Error::Cancelled,
                other => fail(other),
            })?;
        struct DelegateGuard {
            k: Kernel,
            task_id: String,
            parent_id: String,
            child_id: String,
            token: CancellationToken,
            armed: bool,
        }
        impl Drop for DelegateGuard {
            fn drop(&mut self) {
                if self.armed {
                    self.token.cancel();
                    self.k.live_tasks().remove(&self.task_id);
                    self.k.sync_task_lock(&self.parent_id);
                    self.k.sync_task_lock(&self.child_id);
                }
            }
        }
        let mut guard = DelegateGuard {
            k: self.clone(),
            task_id: t.id.clone(),
            parent_id: t.parent_id.clone(),
            child_id: t.session_id.clone(),
            token: token.clone(),
            armed: true,
        };
        let k = self.clone();
        let child = t.clone();
        let child_token = token.clone();
        let mut run = Box::pin(async move { k.finish_task(child, child_token, permit).await });
        let r = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                token.cancel();
                run.await
            }
            r = &mut run => r,
            () = tokio::time::sleep(FOREGROUND_GRACE) => {
                if let Some((t, saved)) = self.detach(&t.id, cancel).await {
                    if cancel.is_cancelled() {
                        token.cancel();
                        let _ = run.await;
                        guard.armed = false;
                        return Err(plasma_tools::Error::Cancelled);
                    }
                    let text = t.background_note();
                    if saved.is_err() {
                        token.cancel();
                    }
                    guard.armed = false;
                    self.finish_background(t, run);
                    saved.map_err(fail)?;
                    return Ok(with_wt(text, wt.as_ref()));
                }
                if cancel.is_cancelled() {
                    token.cancel();
                    run.await
                } else {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => {
                            token.cancel();
                            run.await
                        }
                        r = &mut run => r,
                    }
                }
            }
        }
        .map_err(|e| {
            guard.armed = false;
            fail(e)
        })?;
        guard.armed = false;
        match r.status.as_str() {
            "completed" => Ok(with_wt(with_stats(r.text, r.stats.as_deref()), wt.as_ref())),
            "cancelled" => Err(plasma_tools::Error::Cancelled),
            _ => Err(plasma_tools::Error::Failed(with_stats(
                r.error.unwrap_or(r.text),
                r.stats.as_deref(),
            ))),
        }
    }

    async fn detach(&self, id: &str, cancel: &CancellationToken) -> Option<(Task, Result<()>)> {
        let _snap = self.inner.snap.lock().await;
        if cancel.is_cancelled() {
            return None;
        }
        let mut detached = self.live_tasks().get(id).map(|l| l.task.clone())?;
        let updated = now();
        detached.background = true;
        detached.updated = updated;
        let saved = self.append(vec![snapshot(&detached)]).await.map(drop);
        if saved.is_ok()
            && !cancel.is_cancelled()
            && let Some(l) = self.live_tasks().get_mut(id)
        {
            l.task.background = true;
            l.task.updated = updated;
        }
        Some((detached, saved))
    }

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

    pub(crate) fn cancel_session_task(&self, sid: &str) -> bool {
        let live = self.live_tasks();
        let mut hit = false;
        for l in live.values().filter(|l| l.task.session_id == sid) {
            l.cancel.cancel();
            hit = true;
        }
        hit
    }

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
        isolate: bool,
        cancel: Option<&CancellationToken>,
    ) -> Result<(
        Task,
        CancellationToken,
        Option<Worktree>,
        Option<OwnedSemaphorePermit>,
    )> {
        if isolate {
            self.require_host("host worktrees")?;
        }
        let p = self.session(parent)?;
        let team = self.team(&self.tree_root(parent)?).await?;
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
            let listed = selected.provider.models.iter().any(|m| m.id == selected.id);
            if (!levels.efforts.is_empty() || listed) && !levels.efforts.contains(&selected.effort)
            {
                return Err(Error::NoModel(format!(
                    "{} does not support effort `{}`",
                    selected.full, selected.effort
                )));
            }
        }
        let wt = if isolate {
            let plan = if let Some(cancel) = cancel {
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(Error::Agent("cancelled".into())),
                    res = plan_worktree(&self.inner.dir, &p.directory, spec.name.as_deref()) => {
                        res.map_err(Error::Agent)?
                    }
                }
            } else {
                plan_worktree(&self.inner.dir, &p.directory, spec.name.as_deref())
                    .await
                    .map_err(Error::Agent)?
            };
            let cleanup = (plan.repo.clone(), plan.root.clone(), plan.branch.clone());
            let created = {
                let create = create_worktree(plan);
                if let Some(cancel) = cancel {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => None,
                        res = create => Some(res),
                    }
                } else {
                    Some(create.await)
                }
            };
            let w = match created {
                Some(Ok(w)) if !cancel.is_some_and(CancellationToken::is_cancelled) => w,
                Some(Ok(w)) => {
                    remove_worktree(&w.repo, &w.root, &w.branch).await;
                    return Err(Error::Agent("cancelled".into()));
                }
                Some(Err(e)) => {
                    remove_worktree(&cleanup.0, &cleanup.1, &cleanup.2).await;
                    return Err(Error::Agent(e));
                }
                None => {
                    remove_worktree(&cleanup.0, &cleanup.1, &cleanup.2).await;
                    return Err(Error::Agent("cancelled".into()));
                }
            };
            Some(w)
        } else {
            None
        };
        let directory = wt
            .as_ref()
            .map(|w| w.dir.clone())
            .or(spec.dir.clone())
            .unwrap_or(p.directory);
        let child = match self
            .create(NewSession {
                title: spec.description.clone(),
                directory,
                model: model.clone(),
                agent: def.map(|d| d.name.clone()),
                parent_id: Some(parent.to_owned()),
            })
            .await
        {
            Ok(child) => child,
            Err(e) => {
                if let Some(w) = &wt {
                    remove_worktree(&w.repo, &w.root, &w.branch).await;
                }
                return Err(e);
            }
        };
        let now = now();
        let permit = if self.inner.cfg.max_agents.is_some() {
            Arc::clone(&self.inner.slots).try_acquire_owned().ok()
        } else {
            None
        };
        let queued = self.inner.cfg.max_agents.is_some() && permit.is_none();
        let slug = spec
            .name
            .clone()
            .or_else(|| self.session(&child).ok().and_then(|s| s.slug));
        let task_wt = wt.as_ref().map(|w| TaskWorktree {
            repo: w.repo.clone(),
            root: w.root.clone(),
            branch: w.branch.clone(),
            base: w.base.clone(),
        });
        let mut t = Task {
            id: id("task"),
            parent_id: parent.to_owned(),
            slug,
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
            worktree: task_wt,
            created: now,
            updated: now,
            started: (!queued).then_some(now),
            completed: None,
            stats: None,
        };
        let token = CancellationToken::new();
        self.track_named(&mut t, &team, &token);
        let parent_cancelled = cancel.is_some_and(CancellationToken::is_cancelled)
            || token.is_cancelled()
            || self.runs().get(parent).is_some_and(|r| {
                r.deleting
                    || (cancel.is_some()
                        && r.cancel
                            .as_ref()
                            .is_none_or(CancellationToken::is_cancelled))
            });
        if parent_cancelled {
            token.cancel();
            self.live_tasks().remove(&t.id);
            self.sync_task_lock(parent);
            self.sync_task_lock(&t.session_id);
            if let Some(w) = &wt {
                remove_worktree(&w.repo, &w.root, &w.branch).await;
            }
            return Err(Error::Agent("cancelled".into()));
        }
        if let Err(e) = self.save(&t).await {
            token.cancel();
            self.live_tasks().remove(&t.id);
            self.sync_task_lock(parent);
            self.sync_task_lock(&t.session_id);
            if let Some(w) = &wt {
                remove_worktree(&w.repo, &w.root, &w.branch).await;
            }
            return Err(e);
        }
        Ok((t, token, wt, permit))
    }

    async fn recorded_turn_reason(&self, sid: &str, rid: &str) -> Result<Option<String>> {
        let (sid, rid) = (sid.to_owned(), rid.to_owned());
        self.query(move |r| {
            let evs = r.aggregate_of(&sid, &[kind::TURN_STARTED, kind::TURN_FINISHED])?;
            let started_turn = evs
                .iter()
                .rev()
                .find(|e| e.kind == kind::TURN_STARTED && e.data["request_id"] == rid.as_str())
                .and_then(|e| e.data["turn_id"].as_str());
            let end = evs.iter().rev().find(|e| {
                e.kind == kind::TURN_FINISHED
                    && (e.data["request_id"] == rid.as_str()
                        || started_turn.is_some_and(|tid| e.data["turn_id"] == tid))
            });
            Ok(end.map(reason))
        })
        .await
    }

    async fn finish_task(
        &self,
        t: Task,
        token: CancellationToken,
        permit: Option<OwnedSemaphorePermit>,
    ) -> Result<AgentResult> {
        let rid = if t.kind == "resumed" {
            format!("resume:{}", t.id)
        } else {
            format!("task:{}:{}", t.id, t.attempt)
        };
        let (sid, prompt) = (t.session_id.clone(), t.prompt.clone());
        let turn = async {
            let end = self.inner.ends.wait(&sid, Some(&rid));
            let admission = self
                .enqueue(&sid, &rid, &prompt, Job::default(), true)
                .await?;
            if admission == Admission::Duplicate {
                if let Some(reason) = self.recorded_turn_reason(&sid, &rid).await? {
                    return Ok(reason);
                }
                if !self.running(&sid) {
                    return Err(Error::Agent(format!(
                        "duplicate task prompt {rid} has no active turn"
                    )));
                }
            }
            self.wait_turn(&sid, Some(&rid), end, &token).await
        };
        self.in_slot(t, &token, permit, turn).await
    }

    async fn in_slot(
        &self,
        t: Task,
        token: &CancellationToken,
        permit: Option<OwnedSemaphorePermit>,
        turn: impl Future<Output = Result<String>>,
    ) -> Result<AgentResult> {
        let (_slot, res) = if t.kind == "resumed" {
            (permit, turn.await)
        } else if let Some(slot) = permit {
            if token.is_cancelled() {
                drop(slot);
                (None, Ok("interrupted".to_owned()))
            } else {
                (Some(slot), turn.await)
            }
        } else {
            match self.slot(&t.id, token).await {
                Ok(Some(slot)) => (Some(slot), turn.await),
                Ok(None) => (None, Ok("interrupted".to_owned())),
                Err(e) => (None, Err(e)),
            }
        };
        self.settle(t, res).await
    }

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

    async fn mark(&self, task_id: &str, status: &str) -> Result<()> {
        let _snap = self.inner.snap.lock().await;
        let updated = now();
        let next = self
            .live_tasks()
            .get(task_id)
            .filter(|l| l.task.status != status)
            .map(|l| {
                let mut t = l.task.clone();
                t.status = status.into();
                t.started = (status == "running").then_some(updated);
                t.updated = updated;
                t
            });
        if let Some(t) = next {
            self.append(vec![snapshot(&t)]).await?;
            if let Some(l) = self.live_tasks().get_mut(task_id) {
                l.task.status = t.status;
                l.task.started = t.started;
                l.task.updated = t.updated;
            }
        }
        Ok(())
    }

    pub(crate) fn resume_task(&self, mut t: Task) {
        let at = now();
        t.status = "running".into();
        t.background = true;
        t.error = None;
        t.started = t.started.or(Some(at));
        t.updated = at;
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
            return self.finish_task(t, token, None).await;
        };
        self.save(&t).await?;
        if last.kind == kind::TURN_FINISHED
            && (last.data["by"] != "restart" || last.data["retryable"] == false)
        {
            return self.settle(t, Ok(reason(last))).await;
        }
        let sid = t.session_id.clone();
        let turn = async {
            let end = self.inner.ends.wait(&sid, None);
            self.admit(&sid, Job::default())?;
            self.wait_turn(&sid, None, end, &token).await
        };
        self.in_slot(t, &token, None, turn).await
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
                    .await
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
        if status != "completed"
            && let Some(ref w) = t.worktree
            && worktree_is_unmodified(w).await
            && remove_worktree(&w.repo, &w.root, &w.branch).await
        {
            t.worktree = None;
        }
        let now = now();
        t.status = status.into();
        t.error.clone_from(&error);
        t.result = (status == "completed").then(|| text.clone());
        t.completed = Some(now);
        t.updated = now;
        let (usage, cost) = self.usage(&t.session_id).await.unwrap_or_default();
        let open = self.todo_release(&t).await.unwrap_or_else(|e| {
            log::warn!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "todo.release_failed", "task_id": t.id, "error": e.to_string()}));
            None
        });
        let stats = run_stats(&t, &usage, cost);
        t.stats = Some(match open {
            Some(open) => format!("{stats}\n{open}"),
            None => stats,
        });
        self.save_and_notify(&t, |persisted| {
            (persisted.background && persisted.kind != "resumed")
                .then(|| agent_completion_note(persisted))
        })
        .await?;
        Ok(AgentResult {
            task_id: t.id,
            session_id: t.session_id,
            attempt: t.attempt,
            status: status.into(),
            text,
            error,
            usage,
            cost,
            stats: t.stats,
        })
    }

    pub(super) async fn wait_turn(
        &self,
        child: &str,
        rid: Option<&str>,
        mut end: Wait,
        token: &CancellationToken,
    ) -> Result<String> {
        let mut stopping = false;
        loop {
            tokio::select! {
                () = token.cancelled(), if !stopping => {
                    stopping = true;
                    if !self.stop(child, rid).await {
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

    async fn stop(&self, child: &str, rid: Option<&str>) -> bool {
        let (running, dropped) = {
            let mut runs = self.runs();
            let Some(r) = runs.get_mut(child) else {
                drop(runs);
                self.cancel_children(child);
                return false;
            };
            let had_queued = !r.queue.is_empty();
            let dropped: Vec<String> = r.queue.drain(..).filter_map(|j| j.request_id).collect();
            let cancelled_active = if let Some(c) = r.cancel.take() {
                c.cancel();
                true
            } else {
                false
            };
            let running = match rid {
                Some(expected) => {
                    let our_queued = dropped.iter().any(|id| id == expected);
                    let our_active = r.active_request_id.as_deref() == Some(expected);
                    !our_queued && our_active && (cancelled_active || r.task.is_some())
                }
                None => cancelled_active || (!had_queued && r.task.is_some()),
            };
            (running, dropped)
        };
        self.cancel_children(child);
        if !dropped.is_empty() {
            let evs = dropped
                .iter()
                .map(|id| ev(child, kind::PROMPT_CANCELLED, json!({ "request_id": id })))
                .collect();
            let _ = self.append(evs).await;
        }
        running
    }

    fn background(&self, t: Task, token: CancellationToken, permit: Option<OwnedSemaphorePermit>) {
        let k = self.clone();
        let child = t.clone();
        self.finish_background(t, async move { k.finish_task(child, token, permit).await });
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
            match res {
                Ok(r) => {
                    let had_live = k.live_tasks().contains_key(&t.id);
                    if had_live {
                        if t.kind != "resumed" {
                            let mut synthetic = t.clone();
                            synthetic.attempt = r.attempt;
                            synthetic.status = r.status;
                            synthetic.result = Some(r.text);
                            synthetic.error = r.error;
                            synthetic.stats = r.stats;
                            k.notify(&t.parent_id, agent_completion_note(&synthetic));
                        }
                        k.live_tasks().remove(&t.id);
                        k.sync_task_lock(&t.parent_id);
                        k.sync_task_lock(&t.session_id);
                    }
                }
                Err(e) => {
                    let mut failed = k
                        .live_tasks()
                        .get(&t.id)
                        .map_or_else(|| t.clone(), |l| l.task.clone());
                    if !failed.done() {
                        let at = now();
                        failed.status = "failed".into();
                        failed.error = Some(e.to_string());
                        failed.completed = Some(at);
                        failed.updated = at;
                        let _ = k.append(vec![snapshot(&failed)]).await;
                    }
                    if t.kind != "resumed" {
                        k.notify(
                            &t.parent_id,
                            Note {
                                id: t.id.clone(),
                                attempt: failed.attempt,
                                title: t.title.clone(),
                                status: "failed".into(),
                                body: e.to_string(),
                                row: None,
                            },
                        );
                    }
                    k.live_tasks().remove(&t.id);
                    k.sync_task_lock(&failed.parent_id);
                    k.sync_task_lock(&failed.session_id);
                }
            }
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

    fn track_named(&self, t: &mut Task, team: &[Task], token: &CancellationToken) {
        {
            let mut live = self.live_tasks();
            let tree: HashSet<&str> = team
                .iter()
                .map(|m| m.session_id.as_str())
                .chain([t.parent_id.as_str()])
                .collect();
            let taken: HashSet<String> = team
                .iter()
                .chain(
                    live.values()
                        .map(|l| &l.task)
                        .filter(|o| o.kind != "shell" && tree.contains(o.parent_id.as_str())),
                )
                .map(|o| crate::board::task_name(o).to_lowercase())
                .collect();
            if let Some(base) = t.slug.take() {
                t.slug = Some(free_name(base, &taken));
            }
            live.insert(
                t.id.clone(),
                Live {
                    task: t.clone(),
                    cancel: token.clone(),
                    bg: None,
                },
            );
        }
        self.sync_task_lock(&t.parent_id);
        self.sync_task_lock(&t.session_id);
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
        self.sync_task_lock(&t.parent_id);
        self.sync_task_lock(&t.session_id);
    }

    pub(crate) async fn save(&self, t: &Task) -> Result<()> {
        self.save_and_notify(t, |_| None).await.map(|_| ())
    }

    pub(crate) async fn save_and_notify(
        &self,
        t: &Task,
        make_note: impl FnOnce(&Task) -> Option<Note>,
    ) -> Result<bool> {
        let _snap = self.inner.snap.lock().await;
        if t.done() {
            let mut persisted = t.clone();
            if let Some(l) = self.live_tasks().get(&t.id) {
                persisted.background |= l.task.background;
                persisted.started = persisted.started.or(l.task.started);
            }
            self.append(vec![snapshot(&persisted)]).await?;
            let notified = if let Some(note) = make_note(&persisted) {
                self.notify(&persisted.parent_id, note);
                true
            } else {
                false
            };
            self.live_tasks().remove(&persisted.id);
            self.sync_task_lock(&persisted.parent_id);
            self.sync_task_lock(&persisted.session_id);
            return Ok(notified);
        }
        {
            let mut live = self.live_tasks();
            if let Some(l) = live.get_mut(&t.id) {
                l.task = t.clone();
            }
        }
        self.sync_task_lock(&t.parent_id);
        self.sync_task_lock(&t.session_id);
        self.append(vec![snapshot(t)]).await?;
        Ok(false)
    }

    pub(super) async fn final_text(&self, sid: &str) -> Result<String> {
        let sid = sid.to_owned();
        self.query(move |r| Ok(r.final_text(&sid)?.unwrap_or_default()))
            .await
    }

    pub(super) async fn last_error(&self, sid: &str) -> Result<String> {
        let sid = sid.to_owned();
        self.query(move |r| {
            let evs = r.aggregate_of(
                &sid,
                &[kind::TURN_STARTED, kind::STEP_FAILED, kind::TURN_FINISHED],
            )?;
            let mut msg = None;
            for e in evs.iter().rev() {
                if e.kind == kind::TURN_STARTED {
                    break;
                }
                if let Some(err) = e.data.get("error").and_then(Value::as_str) {
                    msg = Some(err.to_owned());
                    break;
                }
            }
            Ok(msg.unwrap_or_else(|| "the agent failed".into()))
        })
        .await
    }

    async fn usage(&self, sid: &str) -> Result<(Usage, f64)> {
        let sid = sid.to_owned();
        let evs = self
            .query(move |r| Ok(r.aggregate_of(&sid, &[kind::STEP_FINISHED, kind::STEP_FAILED])?))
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

pub(crate) fn recover(store: &mut plasma_store::Store) -> Result<Vec<Task>> {
    recover_with(store, true)
}

pub(crate) fn recover_with(store: &mut plasma_store::Store, replay: bool) -> Result<Vec<Task>> {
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
        if !read.readable(&sid)? {
            continue;
        }
        let log = read.aggregate_of(&sid, &[kind::TASK_UPDATED])?;
        for mut t in fold(&log).into_iter().filter(|t| !t.done()) {
            if store.is_session_active(&t.parent_id)
                || (!t.session_id.is_empty() && store.is_session_active(&t.session_id))
            {
                continue;
            }
            if replay && t.kind != "shell" && !t.session_id.is_empty() {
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
    async fn docker_spawn_rejects_conflicting_options_before_provisioning() -> Test {
        let tmp = tempfile::tempdir()?;
        let (k, sid) = open(tmp.path()).await?;
        for extra in [
            json!({"workspace": "worktree"}),
            json!({"run_in_background": true}),
            json!({"agent": "custom"}),
            json!({"isolation": "host"}),
            json!({"isolation": false}),
        ] {
            let mut input = json!({"isolation": "docker", "prompt": "test"});
            input
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert!(matches!(
                k.agent_tool(&sid, "call", &input, &CancellationToken::new())
                    .await,
                Err(plasma_tools::Error::Args(_))
            ));
        }
        assert!(k.tasks(&sid).await?.is_empty());
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn a_discovered_model_is_listed_and_resolvable_for_subagents() -> Test {
        let tmp = tempfile::tempdir()?;
        let data = tmp.path().join("data");
        let mut cfg = Config::new(Vec::new(), data.join("cred"));
        cfg.providers.push(plasma_provider::Provider {
            name: "gateway".into(),
            wire: plasma_provider::Wire::OpenaiChat,
            base_url: "http://gateway.test/v1".into(),
            auth: plasma_provider::Auth::Key {
                env: "PLASMA_TEST_NO_GATEWAY_KEY".into(),
                header: None,
            },
            headers: Vec::new(),
            models: vec![plasma_provider::Model {
                id: "static".into(),
                ..Default::default()
            }],
            reasoning: plasma_provider::Reasoning::default(),
        });
        cfg.discover = false;
        let dir = data.join(crate::DISCOVERY);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("gateway.json"),
            serde_json::to_vec(&json!({
                "base_url": "http://gateway.test/v1",
                "fetched": 0,
                "models": { "opencode-go-a/glm": {
                    "efforts": ["low", "high"], "default": "high", "mandatory": false, "source": "api"
                } },
                "limits": { "plain": [null, null] }
            }))?,
        )?;
        let k = Kernel::open(&data, cfg)?;
        let sid = k
            .create(NewSession {
                directory: data.display().to_string(),
                ..NewSession::default()
            })
            .await?;
        let text = k.agent_models(&sid).await?.text;
        assert!(
            text.contains("- gateway/opencode-go-a/glm (efforts=low,high)"),
            "{text}"
        );
        assert!(text.lines().any(|l| l == "- gateway/plain"), "{text}");
        let local = crate::local::Local::new(
            k.clone(),
            crate::local::Opts {
                dir: data.display().to_string(),
                model: None,
                config: None,
                oauth: Default::default(),
            },
        );
        let picker = local.client().models(None).await?;
        let agent_ids: Vec<_> = text
            .lines()
            .filter_map(|line| line.strip_prefix("- ")?.split_whitespace().next())
            .collect();
        assert_eq!(
            picker
                .iter()
                .map(|m| format!("{}/{}", m.provider_id, m.model_id))
                .collect::<Vec<_>>(),
            agent_ids
        );
        for (requested, full) in [
            (
                "gateway/opencode-go-a/glm#high",
                "gateway/opencode-go-a/glm#high",
            ),
            ("opencode-go-a/glm#high", "gateway/opencode-go-a/glm#high"),
            ("plain", "gateway/plain"),
        ] {
            assert_eq!(
                k.resolve_agent_model(requested, false)?.as_deref(),
                Some(full)
            );
        }
        k.shutdown().await;
        Ok(())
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
                worktree: None,
                created: now,
                updated: now,
                started: Some(now),
                completed: None,
                stats: None,
            };
            k.save(&t).await?;
            k.track(&t, &CancellationToken::new());
            t.status = "completed".into();
            t.completed = Some(now);
            let (a, b) = (k.clone(), k.clone());
            let (id, done) = (t.id.clone(), t.clone());
            let detach = tokio::spawn(async move {
                a.detach(&id, &CancellationToken::new())
                    .await
                    .map(|(_, r)| r)
            });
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
        AgentResult, CancellationToken, Error, Kernel, NewSession, Task, Usage, create_worktree,
        git, now, plan_tagged_worktree, remove_worktree, worktree,
    };

    async fn committed_repo() -> Result<(tempfile::TempDir, String), Box<dyn std::error::Error>> {
        let repo = tempfile::tempdir()?;
        let dir = repo.path().to_string_lossy().into_owned();
        git(&dir, &["init", "-q"]).await?;
        git(
            &dir,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--no-verify",
                "--allow-empty",
                "-m",
                "initial",
            ],
        )
        .await?;
        Ok((repo, dir))
    }

    #[tokio::test]
    async fn failed_worktree_removal_keeps_its_branch() -> Result<(), Box<dyn std::error::Error>> {
        let (_repo, r) = committed_repo().await?;
        git(&r, &["branch", "keep-me"]).await?;

        assert!(!remove_worktree(&r, "/missing-worktree", "keep-me").await);
        git(&r, &["show-ref", "--verify", "refs/heads/keep-me"]).await?;
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn git_preserves_a_trailing_space_in_the_repo_root()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().canonicalize()?.join("repo ");
        std::fs::create_dir(&repo)?;
        let dir = repo.to_str().ok_or("non-UTF-8 path")?;
        git(dir, &["init", "-q"]).await?;
        assert_eq!(git(dir, &["rev-parse", "--show-toplevel"]).await?, dir);
        Ok(())
    }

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
        assert!(std::path::Path::new(&w.dir).ends_with("crates/a"), "{w:?}");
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
    async fn a_taken_worktree_path_or_branch_is_refused_and_kept()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_repo, r) = committed_repo().await?;
        let (_other, other) = committed_repo().await?;
        let (data, fresh) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let name = Some("writer");
        let plan = plan_tagged_worktree(data.path(), &r, name, "0badcafe").await?;
        let w = create_worktree(plan).await?;
        let work = std::path::Path::new(&w.root).join("work.txt");
        std::fs::write(&work, "uncommitted\n")?;

        for (data, repo, taken) in [
            (&data, &r, "path"),
            (&data, &other, "path"),
            (&fresh, &r, "branch"),
        ] {
            let err = plan_tagged_worktree(data.path(), repo, name, "0badcafe")
                .await
                .err()
                .ok_or("expected an error")?;
            assert!(err.starts_with(&format!("worktree {taken} ")), "{err}");
            assert!(err.ends_with("already exists"), "{err}");
        }

        assert_eq!(std::fs::read_to_string(&work)?, "uncommitted\n");
        assert_eq!(
            git(&w.root, &["rev-parse", "--abbrev-ref", "HEAD"]).await?,
            "plasma/writer-0badcafe"
        );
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
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
            stats: None,
        };
        k.track(&t, &CancellationToken::new());
        k.save(&t).await?;

        let (tx1, _rx1) = tokio::sync::oneshot::channel();
        let (tx2, _rx2) = tokio::sync::oneshot::channel();
        k.asks().insert(
            "ask1".into(),
            crate::Pending {
                result: None,
                cancel: CancellationToken::new(),
                sid: child.clone(),
                call_id: "c1".into(),
                tx: tx1,
            },
        );
        k.asks().insert(
            "ask2".into(),
            crate::Pending {
                result: None,
                cancel: CancellationToken::new(),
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

        k.asks().remove("ask1");
        k.task_waiting(&child, false).await;
        assert_eq!(
            k.live_tasks().get(&t.id).map(|l| l.task.status.as_str()),
            Some("waiting")
        );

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
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: Some(at),
            stats: None,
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
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
            stats: None,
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
                stats: None,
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

    #[tokio::test]
    async fn second_kernel_open_preserves_live_tasks_of_idle_parent()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k1 = Kernel::open(
            dir.path(),
            crate::Config::new(Vec::new(), dir.path().join("cred")),
        )?;
        let parent = k1
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let at = now();
        let shell_task = Task {
            id: "task_live_shell".into(),
            parent_id: parent.clone(),
            session_id: String::new(),
            agent: None,
            slug: None,
            kind: "shell".into(),
            title: "cargo test".into(),
            prompt: "cargo test".into(),
            model: None,
            background: true,
            status: "running".into(),
            attempt: 1,
            result: None,
            error: None,
            log: None,
            call_id: None,
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
            stats: None,
        };
        k1.track(&shell_task, &CancellationToken::new());
        k1.save(&shell_task).await?;

        let k2 = Kernel::open(
            dir.path(),
            crate::Config::new(Vec::new(), dir.path().join("cred")),
        )?;
        let observed = k2.task(&shell_task.id).await?.ok_or("task missing")?;
        assert_eq!(
            observed.status, "running",
            "second process must not cancel another live process's background shell"
        );
        k2.shutdown().await;
        k1.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn restart_task_rejects_running_child_and_last_error_is_turn_scoped()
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
            id: "task_busy_child".into(),
            parent_id: parent.clone(),
            session_id: child.clone(),
            agent: None,
            slug: None,
            kind: "agent".into(),
            title: "worker".into(),
            prompt: "work".into(),
            model: None,
            background: true,
            status: "failed".into(),
            attempt: 1,
            result: None,
            error: Some("old err".into()),
            log: None,
            call_id: None,
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: Some(at),
            stats: None,
        };
        k.save(&t).await?;

        k.runs().insert(
            child.clone(),
            crate::Run {
                task: Some(tokio::spawn(std::future::pending())),
                ..Default::default()
            },
        );
        let err = k.restart_task(&t.id).await;
        assert!(matches!(err, Err(Error::Busy(_))), "{err:?}");
        if let Some(mut r) = k.runs().remove(&child)
            && let Some(h) = r.task.take()
        {
            h.abort();
        }

        k.append(vec![
            crate::ev(
                &child,
                crate::kind::TURN_STARTED,
                serde_json::json!({ "turn_id": "t1" }),
            ),
            crate::ev(
                &child,
                crate::kind::STEP_FAILED,
                serde_json::json!({ "turn_id": "t1", "error": "rate limit" }),
            ),
            crate::ev(
                &child,
                crate::kind::TURN_STARTED,
                serde_json::json!({ "turn_id": "t2" }),
            ),
            crate::ev(
                &child,
                crate::kind::TURN_FINISHED,
                serde_json::json!({ "turn_id": "t2", "reason": "denied" }),
            ),
        ])
        .await?;
        assert_eq!(k.last_error(&child).await?, "the agent failed");

        k.todo_tool(
            &parent,
            serde_json::json!({ "steps": [{ "id": "1", "title": "First" }] }),
        )
        .await?;
        let bad_update = k
            .todo_tool(
                &parent,
                serde_json::json!({ "action": "update", "step": "99", "status": "done" }),
            )
            .await;
        assert!(bad_update.is_err(), "{bad_update:?}");
        let dup_set = k
            .todo_tool(
                &parent,
                serde_json::json!({
                    "steps": [
                        { "id": "a", "title": "One" },
                        { "id": "A", "title": "Two" }
                    ]
                }),
            )
            .await;
        assert!(dup_set.is_err(), "{dup_set:?}");

        k.shutdown().await;
        Ok(())
    }
}
