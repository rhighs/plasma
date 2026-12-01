//! Live session and team checklist state (`session.todo`).

use crate::app::AppState;
pub use plasma_protocol::{TodoItem, TodoStatus};
use std::collections::HashSet;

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
