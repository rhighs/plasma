//! A requested filesystem location. Only the directory is selectable.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocationQuery {
    directory: Option<String>,
}

impl LocationQuery {
    /// No location: the local kernel resolves its default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Request a specific project directory.
    pub fn directory(directory: impl Into<String>) -> Self {
        Self {
            directory: Some(directory.into()),
        }
    }

    /// The requested directory, if any.
    pub fn get(&self) -> Option<&str> {
        self.directory.as_deref()
    }
}
