//! Live session and team checklist state (`session.todo`).

use crate::app::AppState;
pub use plasma_protocol::{TodoItem, TodoStatus};

impl AppState {
    /// Checklist for the active session's agent tree (resolving child -> root).
    pub fn active_todos(&self) -> &[TodoItem] {
        let Some(active) = self.active_session() else {
            return &[];
        };
        let root = crate::overlay::task_tree_root(self, active);
        self.todos.get(root).map_or(&[], Vec::as_slice)
    }
}
