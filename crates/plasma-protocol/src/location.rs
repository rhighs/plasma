#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocationQuery {
    directory: Option<String>,
}

impl LocationQuery {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn directory(directory: impl Into<String>) -> Self {
        Self {
            directory: Some(directory.into()),
        }
    }

    pub fn get(&self) -> Option<&str> {
        self.directory.as_deref()
    }
}
