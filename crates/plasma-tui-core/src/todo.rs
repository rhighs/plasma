//! Live session and team checklist state (`session.todo`).

use crate::app::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TodoItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub status: TodoStatus,
    #[serde(default)]
    pub owner: Option<String>,
}

impl AppState {
    /// Checklist for the active session's agent tree (resolving child -> root).
    pub fn active_todos(&self) -> &[TodoItem] {
        let Some(mut root) = self.active_session() else {
            return &[];
        };
        let mut seen = HashSet::new();
        while seen.insert(root) {
            let parent = self
                .sessions
                .get(root)
                .and_then(|s| s.parent_id.as_deref())
                .or_else(|| {
                    self.tasks.tasks().find_map(|t| {
                        (t.session_id.as_deref() == Some(root)
                            && t.kind.as_deref() != Some("resumed"))
                        .then_some(t.parent_id.as_str())
                    })
                });
            let Some(parent) = parent.filter(|p| !seen.contains(*p)) else {
                break;
            };
            root = parent;
        }
        self.todos
            .get(root)
            .or_else(|| self.active_session().and_then(|s| self.todos.get(s)))
            .map_or(&[], Vec::as_slice)
    }
}
