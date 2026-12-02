//! Shared multi-agent task checklist (`todo`), stored on the agent tree's root
//! session log so every agent in the run sees and updates one live plan.
//!
//! Single-agent runs can replace the list wholesale (`steps`), while parallel
//! teammates can patch individual items (`updates` or `id`/`step` + `status`)
//! under `todo_lock` without overwriting one another's progress.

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

/// Latest checklist snapshot on a root session's log.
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
            or `updates` (or `step` + `status`) so parallel teammates update their own slice \
            (`pending`, `in_progress`, `done`, `skipped`, `failed`) with optional `owner`."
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
                },
                "id": { "type": "string" },
                "step": { "type": "string", "description": "Single-step shorthand: id, number, or title" },
                "title": { "type": "string" },
                "status": { "enum": ["pending", "in_progress", "done", "skipped", "failed"] },
                "owner": { "type": "string" }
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

        let mut caller = None;
        match action {
            "read" => {
                return Ok(plasma_tools::Output {
                    text: render(&current),
                    ..plasma_tools::Output::default()
                });
            }
            "clear" => {
                current.clear();
            }
            "set" => {
                let drafts = input.steps.ok_or_else(|| {
                    plasma_tools::Error::Args("`set` requires a `steps` array".into())
                })?;
                if drafts.len() > MAX_STEPS {
                    return Err(plasma_tools::Error::Args(format!(
                        "at most {MAX_STEPS} steps allowed"
                    )));
                }
                let mut next = Vec::with_capacity(drafts.len());
                let mut seen_ids = std::collections::HashSet::with_capacity(drafts.len());
                for (idx, draft) in drafts.into_iter().enumerate() {
                    let title = clean_title(&draft.title);
                    if title.is_empty() {
                        return Err(plasma_tools::Error::Args("step title is empty".into()));
                    }
                    let id = draft
                        .id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| (idx + 1).to_string(), str::to_owned);
                    if !seen_ids.insert(id.to_ascii_lowercase()) {
                        return Err(plasma_tools::Error::Args(format!(
                            "duplicate step id `{id}`"
                        )));
                    }
                    next.push(TodoItem {
                        id,
                        title,
                        status: draft.status,
                        owner: clean_owner(draft.owner.as_deref()),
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
                if sid != root {
                    let team = self.team(&root).await.map_err(failed)?;
                    caller = Some(
                        team.iter()
                            .find(|t| t.session_id == sid)
                            .map_or_else(|| sid.to_owned(), task_name),
                    );
                }
                for patch in patches {
                    apply_patch(&mut current, patch, caller.as_deref())?;
                }
            }
            other => {
                return Err(plasma_tools::Error::Args(format!(
                    "unknown action `{other}`"
                )));
            }
        }

        let by = if sid == root {
            LEAD.to_owned()
        } else if let Some(who) = caller {
            who
        } else {
            let team = self.team(&root).await.map_err(failed)?;
            team.iter()
                .find(|t| t.session_id == sid)
                .map_or_else(|| sid.to_owned(), task_name)
        };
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
        return Err(plasma_tools::Error::Args(format!(
            "no step matching `{k}`"
        )));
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
