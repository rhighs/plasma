use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

pub fn lock_dir(dir: &Path) -> io::Result<Option<File>> {
    lock_reserved(dir, dir)
}

pub fn lock_reserved(current: &Path, final_dir: &Path) -> io::Result<Option<File>> {
    let file = lock_target(current, final_dir)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private_file(dir: &Path, name: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        tempfile::NamedTempFile::new_in(dir)
            .unwrap()
            .persist(&path)
            .unwrap();
        path
    }

    #[test]
    fn created_directories_are_private_and_owned() {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("private");
        create_dir(&dir).unwrap();
        assert!(check_dir(&dir, true));
        assert!(check_dir(&dir, false));
        assert!(create_dir(&dir).is_err());
        let deep = dir.join("a").join("b");
        create_dir_all(&deep).unwrap();
        assert!(check_dir(&deep, true));
    }

    #[test]
    fn private_files_must_be_unlinked_and_small() {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("private");
        create_dir(&dir).unwrap();
        let record = private_file(&dir, "record");
        std::fs::write(&record, b"{}").unwrap();
        assert!(open_private_file(&record, 64).is_ok());
        assert!(open_private_file(&record, 0).is_err());
        std::fs::hard_link(&record, dir.join("second")).unwrap();
        assert!(open_private_file(&record, 64).is_err());
        assert!(open_private_file(&dir.join("missing"), 64).is_err());
    }

    #[test]
    fn directory_locks_exclude_a_second_holder() {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("worker");
        create_dir(&dir).unwrap();
        let held = lock_dir(&dir).unwrap();
        assert!(held.is_some());
        assert!(lock_dir(&dir).unwrap().is_none());
        drop(held);
        assert!(lock_dir(&dir).unwrap().is_some());
    }

    #[test]
    fn identity_distinguishes_directories() {
        let parent = tempfile::tempdir().unwrap();
        let a = parent.path().join("a");
        let b = parent.path().join("b");
        create_dir(&a).unwrap();
        create_dir(&b).unwrap();
        assert_eq!(identity(&a).unwrap(), identity(&a).unwrap());
        assert_ne!(identity(&a).unwrap(), identity(&b).unwrap());
    }
}
