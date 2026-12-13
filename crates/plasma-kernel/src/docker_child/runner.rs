use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use plasma_tools::docker::Runner;
use plasma_tools::private as secure;

use crate::ResourceConfig;

const REGISTRY: &str = "docker-workers";
const RECORD: &str = "worker.json";

type Result<T> = std::result::Result<T, String>;

pub(super) struct Worker {
    pub(super) runner: Runner,
    pub(super) store: PathBuf,
    dir: PathBuf,
    _lock: File,
    armed: bool,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn owned(path: &Path, private: bool) -> Result<()> {
    if secure::check_dir(path, private) {
        Ok(())
    } else {
        Err(format!(
            "expected private owned Docker worker directory: {path:?}"
        ))
    }
}

fn save(dir: &Path, runner: &Runner) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    serde_json::to_writer(&mut tmp, runner).map_err(err)?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist(dir.join(RECORD)).map_err(err)?;
    sync(dir)
}

fn sync(dir: &Path) -> Result<()> {
    secure::sync_dir(dir).map_err(err)
}

fn cleanup(dir: &Path, id: &str, runner: &Runner) -> Result<()> {
    if !runner.remove_recorded_worker(id)? {
        return Ok(());
    }
    fs::remove_file(dir.join(RECORD)).map_err(err)?;
    sync(dir)
}

impl Worker {
    pub(super) fn create(
        parent_store: &Path,
        image: Option<&str>,
        resources: ResourceConfig,
    ) -> Result<Self> {
        owned(parent_store, false)?;
        let registry = parent_store.canonicalize().map_err(err)?.join(REGISTRY);
        match secure::create_dir(&registry) {
            Ok(()) => sync(parent_store)?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(err(e)),
        }
        owned(&registry, true)?;
        let id = crate::session_id().map_err(err)?;
        let dir = registry.join(&id);
        secure::create_dir(&dir).map_err(err)?;
        let lock = secure::lock_dir(&dir)
            .map_err(err)?
            .ok_or("Docker worker directory is already locked")?;
        sync(&registry)?;
        let runner = match Runner::create_for_recorded_with_resolver(
            image,
            &id,
            |cap| resources.sandbox_container_limits_for_daemon(cap),
            |r| save(&dir, r),
        ) {
            Ok(r) => r,
            Err(e) => {
                return match recover_one(&dir, &id) {
                    Ok(()) => Err(e),
                    Err(c) => Err(format!("{e}; Docker worker cleanup failed: {c}")),
                };
            }
        };
        Ok(Self {
            runner,
            store: dir.join("kernel"),
            dir,
            _lock: lock,
            armed: true,
        })
    }
    fn remove(&self) -> Result<()> {
        let id = self
            .dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid worker ID")?;
        cleanup(&self.dir, id, &self.runner)
    }

    pub(super) fn cleanup(mut self) -> Result<()> {
        self.armed = false;
        self.remove()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.remove();
        }
    }
}

fn recover_one(dir: &Path, id: &str) -> Result<()> {
    let f = match secure::open_private_file(&dir.join(RECORD), 65536) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return Err(format!("unsafe Docker worker record: {dir:?}"));
        }
        Err(e) => return Err(err(e)),
    };
    let runner: Runner = serde_json::from_reader(f.take(65537)).map_err(err)?;
    cleanup(dir, id, &runner)
}

pub(crate) fn recover(parent_store: &Path) -> Result<()> {
    let registry = parent_store.join(REGISTRY);
    match registry.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(e)),
        Ok(_) => (),
    }
    owned(parent_store, false)?;
    owned(&registry, true)?;
    for entry in fs::read_dir(registry).map_err(err)? {
        let entry = entry.map_err(err)?;
        let dir = entry.path();
        if secure::is_lock_file(&dir) {
            continue;
        }
        owned(&dir, true)?;
        if secure::lock_dir(&dir).map_err(err)?.is_some() {
            recover_one(&dir, entry.file_name().to_str().ok_or("invalid worker ID")?)?;
        }
    }
    Ok(())
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, symlink};

    #[test]
    fn recovery_skips_live_workers_and_refuses_untrusted_records() -> Result<()> {
        let parent = tempfile::tempdir().map_err(err)?;
        let dir = parent.path().join(REGISTRY).join("worker");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(err)?;
        let lock = secure::lock_dir(&dir).map_err(err)?;
        symlink("unknown", dir.join(RECORD)).map_err(err)?;
        recover(parent.path())?;
        drop(lock);
        assert!(recover(parent.path()).is_err());
        assert!(dir.join(RECORD).is_symlink());
        Ok(())
    }
}
