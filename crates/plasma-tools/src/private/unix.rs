use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;

use rustix::fs::{Mode, OFlags, open};
use tempfile::TempDir;

fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

pub fn check_dir(path: &Path, private: bool) -> bool {
    path.symlink_metadata().is_ok_and(|m| {
        m.is_dir() && m.uid() == euid() && m.mode() & (if private { 0o077 } else { 0o022 }) == 0
    })
}

pub fn check_ancestors(path: &Path) -> Result<(), String> {
    for p in path.ancestors() {
        let m = p.metadata().map_err(|e| e.to_string())?;
        if (m.uid() != 0 && m.uid() != euid())
            || (m.mode() & 0o022 != 0
                && m.mode() & 0o1000 == 0
                && !(cfg!(target_os = "macos")
                    && m.uid() == 0
                    && m.gid() == 80
                    && m.mode() & 0o002 == 0))
        {
            return Err(format!("untrusted sandbox data ancestor: {}", p.display()));
        }
    }
    Ok(())
}

pub fn create_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

pub fn create_dir_all(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

pub fn tempdir_in(parent: &Path, prefix: &str) -> io::Result<TempDir> {
    tempfile::Builder::new()
        .prefix(prefix)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
}

pub fn tempdir(prefix: &str) -> io::Result<TempDir> {
    tempdir_in(&std::env::temp_dir(), prefix)
}

pub fn open_private_file(path: &Path, max_len: u64) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let f = File::from(open(path, flags, Mode::empty())?);
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != euid()
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
        || m.len() > max_len
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unsafe file"));
    }
    Ok(f)
}

pub fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let m = path.symlink_metadata()?;
    Ok((m.dev(), m.ino()))
}

pub fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path).and_then(|d| d.sync_all())
}

pub fn lock_target(current: &Path, _final_dir: &Path) -> io::Result<File> {
    File::open(current)
}

pub fn remove_lock(_final_dir: &Path) {}

pub fn plain(path: &Path) -> std::path::PathBuf {
    path.to_path_buf()
}

pub fn link_count(file: &File) -> io::Result<u64> {
    Ok(file.metadata()?.nlink())
}

pub fn create_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
}

pub fn is_lock_file(_path: &Path) -> bool {
    false
}
