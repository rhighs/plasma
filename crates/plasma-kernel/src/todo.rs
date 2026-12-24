use plasma_provider::Tool;
use plasma_store::Event;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{LEAD, task_name};
use crate::{Kernel, ev, kind};

pub(crate) const NAME: &str = "todo";
const MAX_STEPS: usize = 24;
const TITLE_CAP: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    #[default]
    Pending,
    InProgress,
    Done,
    Skipped,
    Failed,
}

impl TodoStatus {
    fn mark(self) -> &'static str {
        match self {
            Self::Pending => " ",
            Self::InProgress => ">",
            Self::Done => "x",
            Self::Skipped => "-",
            Self::Failed => "!",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TodoItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub status: TodoStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

pub fn items(evs: &[Event]) -> Vec<TodoItem> {
    evs.iter()
        .rev()
        .find(|e| e.kind == kind::TODO_UPDATED)
        .and_then(|e| e.data.get("todos"))
        .and_then(|v| serde_json::from_value::<Vec<TodoItem>>(v.clone()).ok())
        .unwrap_or_default()
}

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.into(),
        description: "Live checklist shared across the session and any subagents. \
            Use for 3+ step plans: pass `steps` to set/replace the full ordered list, \
            or `updates` so parallel teammates update their own slice with optional `owner`."
            .into(),
        schema: json!({
            "type": "object",
            "properties": {
                "action": { "enum": ["set", "update", "read", "clear"] },
                "steps": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string" },
                            "title": { "type": "string" },
                            "status": { "enum": ["pending", "in_progress", "done", "skipped", "failed"] },
                            "owner": { "type": "string" }
                        },
                        "required": ["title"],
                        "additionalProperties": false
                    }
                },
                "updates": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string" },
                            "step": { "type": "string", "description": "Step id, 1-based number, or title" },
                            "title": { "type": "string" },
                            "status": { "enum": ["pending", "in_progress", "done", "skipped", "failed"] },
                            "owner": { "type": "string" }
                        },
                        "additionalProperties": false
                    }
                }
            },
            "additionalProperties": false
        }),
    }
}

#[derive(Default, Deserialize)]
struct Input {
    action: Option<String>,
    steps: Option<Vec<Draft>>,
    updates: Option<Vec<Patch>>,
    id: Option<String>,
    step: Option<String>,
    title: Option<String>,
    status: Option<TodoStatus>,
    owner: Option<String>,
}

#[derive(Deserialize)]
struct Draft {
    id: Option<String>,
    title: String,
    #[serde(default)]
    status: TodoStatus,
    owner: Option<String>,
}

#[derive(Deserialize)]
struct Patch {
    id: Option<String>,
    step: Option<String>,
    title: Option<String>,
    status: Option<TodoStatus>,
    owner: Option<String>,
}

fn clean_title(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(TITLE_CAP) {
        Some((i, _)) => one[..i].trim_end().to_owned(),
        None => one,
    }
}

fn clean_owner(owner: Option<&str>) -> Option<String> {
    let trimmed = owner?.trim().trim_start_matches('@');
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub fn render(list: &[TodoItem]) -> String {
    if list.is_empty() {
        return "No tasks.".to_owned();
    }
    let done = list
        .iter()
        .filter(|i| matches!(i.status, TodoStatus::Done | TodoStatus::Skipped))
        .count();
    let mut lines = Vec::with_capacity(list.len() + 1);
    lines.push(format!("Tasks ({done}/{})", list.len()));
    for item in list {
        let who = item
            .owner
            .as_deref()
            .map_or_else(String::new, |o| format!(" (@{o})"));
        lines.push(format!(
            "[{}] {}. {}{who}",
            item.status.mark(),
            item.id,
            item.title
        ));
    }
    lines.join("\n")
}

type ToolRes = std::result::Result<plasma_tools::Output, plasma_tools::Error>;

fn failed(e: impl std::fmt::Display) -> plasma_tools::Error {
    plasma_tools::Error::Failed(e.to_string())
}

impl Kernel {
    pub(crate) async fn todo_tool(&self, sid: &str, raw: Value) -> ToolRes {
        let input: Input = serde_json::from_value(raw).map_err(|e| {
            plasma_tools::Error::Args(format!(
                "invalid todo arguments ({e}); pass steps to set or updates/step+status to update"
            ))
        })?;
        let action = match input.action.as_deref() {
            Some(a) => a,
            None if input.steps.is_some() => "set",
            None if input.updates.is_some()
                || input.step.is_some()
                || input.id.is_some()
                || input.title.is_some()
                || input.status.is_some() =>
            {
                "update"
            }
            None => "read",
        };

        let root = self.tree_root(sid).map_err(failed)?;
        let _guard = self.inner.todo_lock.lock().await;
        let reader = self.reader().await.map_err(failed)?;
        let log = reader
            .aggregate_of(&root, &[kind::TODO_UPDATED])
            .map_err(failed)?;
        drop(reader);
        let mut current = items(&log);
        let last_by = log
            .iter()
            .rev()
            .find(|e| e.kind == kind::TODO_UPDATED)
            .and_then(|e| e.data["by"].as_str())
            .map(str::to_owned);

        let caller = if sid == root {
            None
        } else {
            let team = self.team(&root).await.map_err(failed)?;
            Some(
                team.iter()
                    .find(|t| t.session_id == sid)
                    .map_or_else(|| sid.to_owned(), task_name),
            )
        };
        match action {
            "read" => {
                return Ok(plasma_tools::Output {
                    text: render(&current),
                    ..plasma_tools::Output::default()
                });
            }
            "clear" => current.retain(|i| caller.is_some() && i.owner != caller),
            "set" => {
                let drafts = input.steps.ok_or_else(|| {
                    plasma_tools::Error::Args("`set` requires a `steps` array".into())
                })?;
                if drafts.len() > MAX_STEPS {
                    return Err(plasma_tools::Error::Args(format!(
                        "at most {MAX_STEPS} steps allowed"
                    )));
                }
                let mut next: Vec<TodoItem> = match caller.as_deref() {
                    Some(who) => current
                        .iter()
                        .filter(|i| i.owner.as_deref() != Some(who))
                        .cloned()
                        .collect(),
                    None => Vec::with_capacity(drafts.len()),
                };
                let kept = next.len();
                if kept + drafts.len() > MAX_STEPS {
                    return Err(plasma_tools::Error::Args(format!(
                        "at most {MAX_STEPS} steps allowed; the shared list already has {kept} steps owned by others"
                    )));
                }
                let mut seen_ids: std::collections::HashSet<String> =
                    next.iter().map(|i| i.id.to_ascii_lowercase()).collect();
                for (idx, draft) in drafts.into_iter().enumerate() {
                    let title = clean_title(&draft.title);
                    if title.is_empty() {
                        return Err(plasma_tools::Error::Args("step title is empty".into()));
                    }
                    let wanted = draft
                        .id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let id = match wanted {
                        Some(id)
                            if caller.is_none() || !seen_ids.contains(&id.to_ascii_lowercase()) =>
                        {
                            id
                        }
                        Some(_) => free_id(&seen_ids),
                        None if caller.is_none() => (idx + 1).to_string(),
                        None => free_id(&seen_ids),
                    };
                    if !seen_ids.insert(id.to_ascii_lowercase()) {
                        return Err(plasma_tools::Error::Args(format!(
                            "duplicate step id `{id}`"
                        )));
                    }
                    next.push(TodoItem {
                        id,
                        title,
                        status: draft.status,
                        owner: caller
                            .clone()
                            .or_else(|| clean_owner(draft.owner.as_deref())),
                    });
                }
                current = next;
            }
            "update" => {
                let mut patches = input.updates.unwrap_or_default();
                if patches.is_empty()
                    && (input.id.is_some()
                        || input.step.is_some()
                        || input.title.is_some()
                        || input.status.is_some())
                {
                    patches.push(Patch {
                        id: input.id,
                        step: input.step,
                        title: input.title,
                        status: input.status,
                        owner: input.owner,
                    });
                }
                if patches.is_empty() {
                    return Err(plasma_tools::Error::Args(
                        "`update` requires `updates` or `step` + `status`".into(),
                    ));
                }
                for patch in patches {
                    apply_patch(&mut current, patch, caller.as_deref()).map_err(|e| {
                        replaced_hint(e, &current, last_by.as_deref(), caller.as_deref())
                    })?;
                }
            }
            other => {
                return Err(plasma_tools::Error::Args(format!(
                    "unknown action `{other}`"
                )));
            }
        }

        let by = caller.unwrap_or_else(|| LEAD.to_owned());
        self.append(vec![ev(
            &root,
            kind::TODO_UPDATED,
            json!({ "todos": &current, "by": by }),
        )])
        .await
        .map_err(failed)?;

        Ok(plasma_tools::Output {
            text: render(&current),
            ..plasma_tools::Output::default()
        })
    }

    pub(crate) async fn todo_release(
        &self,
        t: &crate::task::Task,
    ) -> crate::Result<Option<String>> {
        if t.session_id.is_empty() {
            return Ok(None);
        }
        let root = self.tree_root(&t.session_id)?;
        if root == t.session_id {
            return Ok(None);
        }
        let who = task_name(t);
        let _guard = self.inner.todo_lock.lock().await;
        let reader = self.reader().await?;
        let log = reader.aggregate_of(&root, &[kind::TODO_UPDATED])?;
        drop(reader);
        let mut list = items(&log);
        let reset = if t.status == "completed" {
            TodoStatus::Pending
        } else {
            TodoStatus::Failed
        };
        let mut open = Vec::new();
        let mut changed = false;
        for item in &mut list {
            if item.owner.as_deref() != Some(who.as_str())
                || !matches!(item.status, TodoStatus::Pending | TodoStatus::InProgress)
            {
                continue;
            }
            if item.status == TodoStatus::InProgress {
                item.status = reset;
                changed = true;
            }
            open.push(format!("{}. {}", item.id, item.title));
        }
        if changed {
            self.append(vec![ev(
                &root,
                kind::TODO_UPDATED,
                json!({ "todos": &list, "by": who }),
            )])
            .await?;
        }
        Ok((!open.is_empty()).then(|| {
            format!(
                "Todo steps @{who} left open: {}. Mark them done, reassign or remove them.",
                open.join("; ")
            )
        }))
    }
}

pub(crate) fn open_steps(list: &[TodoItem]) -> Vec<String> {
    list.iter()
        .filter(|i| matches!(i.status, TodoStatus::Pending | TodoStatus::InProgress))
        .map(|i| format!("{}. {}", i.id, i.title))
        .collect()
}

fn free_id(taken: &std::collections::HashSet<String>) -> String {
    (1usize..)
        .map(|n| n.to_string())
        .find(|c| !taken.contains(c))
        .unwrap_or_default()
}

fn replaced_hint(
    e: plasma_tools::Error,
    list: &[TodoItem],
    last_by: Option<&str>,
    caller: Option<&str>,
) -> plasma_tools::Error {
    let plasma_tools::Error::Args(msg) = e else {
        return e;
    };
    if !msg.starts_with("no step matching") {
        return plasma_tools::Error::Args(msg);
    }
    let me = caller.unwrap_or(LEAD);
    let who = last_by.filter(|b| *b != me).map_or_else(String::new, |b| {
        format!(" The list was last changed by @{b}.")
    });
    let ids: Vec<&str> = list.iter().map(|i| i.id.as_str()).collect();
    plasma_tools::Error::Args(format!(
        "{msg}.{who} Current step ids: {}.",
        if ids.is_empty() {
            "none".into()
        } else {
            ids.join(", ")
        }
    ))
}

fn apply_patch(
    current: &mut Vec<TodoItem>,
    patch: Patch,
    caller: Option<&str>,
) -> std::result::Result<(), plasma_tools::Error> {
    let key = patch
        .id
        .as_deref()
        .or(patch.step.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let found = if let Some(k) = key {
        current
            .iter()
            .position(|item| item.id.eq_ignore_ascii_case(k))
            .or_else(|| {
                k.parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .filter(|&idx| idx < current.len())
            })
            .or_else(|| {
                current
                    .iter()
                    .position(|item| item.title.eq_ignore_ascii_case(k))
            })
    } else if let Some(t) = patch
        .title
        .as_deref()
        .map(clean_title)
        .filter(|t| !t.is_empty())
    {
        current
            .iter()
            .position(|item| item.title.eq_ignore_ascii_case(&t))
    } else {
        None
    };

    if let Some(idx) = found {
        let item = &mut current[idx];
        if let Some(title) = patch
            .title
            .as_deref()
            .map(clean_title)
            .filter(|t| !t.is_empty())
        {
            item.title = title;
        }
        if let Some(status) = patch.status {
            item.status = status;
        }
        if let Some(owner) = &patch.owner {
            item.owner = clean_owner(Some(owner));
        } else if item.owner.is_none()
            && matches!(item.status, TodoStatus::InProgress | TodoStatus::Done)
            && let Some(who) = caller
        {
            item.owner = Some(who.to_owned());
        }
        return Ok(());
    }

    if let Some(k) = key {
        return Err(plasma_tools::Error::Args(format!("no step matching `{k}`")));
    }
    let title = patch
        .title
        .as_deref()
        .map(clean_title)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            plasma_tools::Error::Args("`update` needs an existing `id`/`step` or a `title`".into())
        })?;
    if current.len() >= MAX_STEPS {
        return Err(plasma_tools::Error::Args(format!(
            "at most {MAX_STEPS} steps allowed"
        )));
    }
    let next_id = (1usize..)
        .map(|n| n.to_string())
        .find(|cand| !current.iter().any(|item| item.id == *cand))
        .unwrap_or_else(|| (current.len() + 1).to_string());
    let status = patch.status.unwrap_or_default();
    let owner = clean_owner(patch.owner.as_deref()).or_else(|| caller.map(str::to_owned));
    current.push(TodoItem {
        id: next_id,
        title,
        status,
        owner,
    });
    Ok(())
}
