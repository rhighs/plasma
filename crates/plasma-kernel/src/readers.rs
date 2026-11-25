use std::path::Path;

use plasma_store::Reader;

use crate::Result;

/// Shared in-process reader handle backed by the store's in-memory state.
pub(crate) struct Readers {
    reader: Reader,
}

impl Readers {
    pub(crate) fn new(_dir: &Path, first: Reader) -> Self {
        Self { reader: first }
    }

    pub(crate) fn with<T>(&self, f: impl FnOnce(&Reader) -> Result<T>) -> Result<T> {
        f(&self.reader)
    }
}
