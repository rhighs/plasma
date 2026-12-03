#[cfg(target_os = "macos")]
mod check;
#[cfg(target_os = "macos")]
mod jobs;
#[cfg(all(test, target_os = "macos"))]
mod tests;

pub fn valid(value: &str) -> bool {
    value.len() <= 64
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

#[cfg(target_os = "macos")]
pub(crate) use jobs::remove_session;
#[cfg(target_os = "macos")]
pub use jobs::{ack, add, list, remove, tick};
#[cfg(not(target_os = "macos"))]
pub(crate) fn remove_session(_: &std::path::Path, _: &str) -> std::io::Result<()> {
    Ok(())
}
#[cfg(not(target_os = "macos"))]
pub use unsupported::{ack, add, list, remove, tick};

#[cfg(not(target_os = "macos"))]
mod unsupported {
    use std::{io, path::Path};

    fn unsupported<T>() -> io::Result<T> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "persistent monitors require macOS",
        ))
    }

    pub fn add(
        _: &Path,
        _: &str,
        _: &Path,
        _: &str,
        _: i32,
        _: &str,
        _: &[String],
    ) -> io::Result<()> {
        unsupported()
    }

    pub fn list(_: &Path, _: &str) -> io::Result<Vec<(String, String)>> {
        unsupported()
    }

    pub fn remove(_: &Path, _: &str, _: &str) -> io::Result<()> {
        unsupported()
    }

    pub async fn tick(_: &Path, _: &str, _: &str) -> io::Result<()> {
        unsupported()
    }

    pub fn ack(_: &Path, _: &str) -> io::Result<()> {
        unsupported()
    }
}
