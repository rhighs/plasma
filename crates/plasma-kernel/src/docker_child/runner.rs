use std::fs::{self, File};
#[cfg(unix)]
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use plasma_tools::docker::Runner;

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

#[cfg(unix)]
fn owned(path: &Path, forbidden: u32) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let m = path.symlink_metadata().map_err(err)?;
    if m.is_dir() && m.uid() == rustix::process::geteuid().as_raw() && m.mode() & forbidden == 0 {
        Ok(())
    } else {
        Err(format!(
            "expected private owned Docker worker directory: {path:?}"
        ))
    }
}

#[cfg(unix)]
fn save(dir: &Path, runner: &Runner) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    serde_json::to_writer(&mut tmp, runner).map_err(err)?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist(dir.join(RECORD)).map_err(err)?;
    sync(dir)
}

fn sync(dir: &Path) -> Result<()> {
    File::open(dir).and_then(|f| f.sync_all()).map_err(err)
}

fn cleanup(dir: &Path, id: &str, runner: &Runner) -> Result<()> {
    if !runner.remove_recorded_worker(id)? {
        return Ok(());
    }
    fs::remove_file(dir.join(RECORD)).map_err(err)?;
    sync(dir)
}

impl Worker {
    #[cfg(unix)]
    pub(super) fn create(
        parent_store: &Path,
        image: Option<&str>,
        resources: ResourceConfig,
    ) -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        owned(parent_store, 0o022)?;
        let registry = parent_store.canonicalize().map_err(err)?.join(REGISTRY);
        let mkdir = |path: &Path| fs::DirBuilder::new().mode(0o700).create(path);
        match mkdir(&registry) {
            Ok(()) => sync(parent_store)?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(err(e)),
        }
        owned(&registry, 0o077)?;
        let id = crate::session_id().map_err(err)?;
        let dir = registry.join(&id);
        mkdir(&dir).map_err(err)?;
        let lock = File::open(&dir).map_err(err)?;
        lock.lock().map_err(err)?;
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

    #[cfg(not(unix))]
    pub(super) fn create(_: &Path, _: Option<&str>, _: ResourceConfig) -> Result<Self> {
        Err("Docker workers require Unix permissions".into())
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

#[cfg(unix)]
fn recover_one(dir: &Path, id: &str) -> Result<()> {
    use rustix::fs::{Mode, OFlags, open};
    use std::os::unix::fs::MetadataExt;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let f = match open(dir.join(RECORD), flags, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(err(e)),
    };
    let m = f.metadata().map_err(err)?;
    if !m.is_file()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
        || m.len() > 65536
    {
        return Err(format!("unsafe Docker worker record: {dir:?}"));
    }
    let runner: Runner = serde_json::from_reader(f.take(65537)).map_err(err)?;
    cleanup(dir, id, &runner)
}

#[cfg(unix)]
pub(crate) fn recover(parent_store: &Path) -> Result<()> {
    let registry = parent_store.join(REGISTRY);
    match registry.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(e)),
        Ok(_) => (),
    }
    owned(parent_store, 0o022)?;
    owned(&registry, 0o077)?;
    for entry in fs::read_dir(registry).map_err(err)? {
        let entry = entry.map_err(err)?;
        let dir = entry.path();
        owned(&dir, 0o077)?;
        let lock = File::open(&dir).map_err(err)?;
        match lock.try_lock() {
            Ok(()) => recover_one(&dir, entry.file_name().to_str().ok_or("invalid worker ID")?)?,
            Err(fs::TryLockError::WouldBlock) => (),
            Err(e) => return Err(err(e)),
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
        let lock = File::open(&dir).map_err(err)?;
        lock.lock().map_err(err)?;
        symlink("unknown", dir.join(RECORD)).map_err(err)?;
        recover(parent.path())?;
        drop(lock);
        assert!(recover(parent.path()).is_err());
        assert!(dir.join(RECORD).is_symlink());
        Ok(())
    }
}

#[cfg(not(unix))]
pub(crate) fn recover(parent_store: &Path) -> Result<()> {
    if parent_store.join(REGISTRY).try_exists().map_err(err)? {
        return Err("Docker worker recovery requires Unix permissions".into());
    }
    Ok(())
}
