use std::fs::{File, Permissions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

use rustix::fs::{AtFlags, Mode, OFlags, openat, statat};

use super::{Blob, Result, err, safe_path};

pub type Dir = File;

pub fn open_dir(path: &Path) -> std::io::Result<Dir> {
    File::open(path)
}

pub fn command() -> Command {
    let mut c = Command::new(if Path::new("/usr/bin/git").is_file() {
        "/usr/bin/git"
    } else {
        "/usr/local/bin/git"
    });
    c.env_clear().env("PATH", "/usr/bin:/bin");
    c
}

pub fn set_mode(f: &File, mode: u32) -> std::io::Result<()> {
    f.set_permissions(Permissions::from_mode(mode))
}

#[derive(Default)]
pub struct CreatedDirs(Vec<(File, String, u64)>);

impl CreatedDirs {
    pub fn keep(&mut self) {
        self.0.clear();
    }
}

impl Drop for CreatedDirs {
    fn drop(&mut self) {
        for (dir, name, ino) in self.0.iter().rev() {
            if statat(dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| s.st_ino == *ino)
            {
                let _ = rustix::fs::unlinkat(dir, name.as_str(), AtFlags::REMOVEDIR);
            }
        }
    }
}

pub fn parent(
    root: &Dir,
    path: &str,
    mut created: Option<&mut CreatedDirs>,
) -> Result<Option<(Dir, String)>> {
    safe_path(path)?;
    let mut d = root.try_clone().map_err(err)?;
    let mut parts = path.split('/').peekable();
    while let Some(p) = parts.next() {
        if parts.peek().is_none() {
            return Ok(Some((d, p.into())));
        }
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let fd = match openat(&d, p, flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) if created.is_some() => {
                rustix::fs::mkdirat(&d, p, Mode::from_raw_mode(0o755)).map_err(err)?;
                let fd = openat(&d, p, flags, Mode::empty()).map_err(err)?;
                if let Some(cleanup) = created.as_deref_mut() {
                    cleanup.0.push((
                        d.try_clone().map_err(err)?,
                        p.to_owned(),
                        rustix::fs::fstat(&fd).map_err(err)?.st_ino,
                    ));
                }
                fd
            }
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(format!("unsafe parent of {path:?}: {e}")),
        };
        d = File::from(fd);
        match statat(&d, ".git", AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => (),
            _ => return Err(format!("nested repository in {path:?}")),
        }
    }
    Err("empty path".into())
}

pub fn read_blob(root: &Dir, path: &str, budget: usize) -> Result<Option<(Blob, u32)>> {
    let Some((dir, name)) = parent(root, path, None)? else {
        return Ok(None);
    };
    match statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st)
            if rustix::fs::FileType::from_raw_mode(st.st_mode)
                != rustix::fs::FileType::RegularFile =>
        {
            return Err(format!("unsupported file type: {path:?}"));
        }
        Ok(_) => (),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(err(e)),
    }
    let f = match openat(
        dir,
        name.as_str(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(format!("cannot safely open {path:?}: {e}")),
    };
    let m = f.metadata().map_err(err)?;
    if !m.is_file() || m.nlink() != 1 || m.mode() & 0o7000 != 0 {
        return Err(format!(
            "unsupported linked, special or privileged file: {path:?}"
        ));
    }
    if m.len() > budget as u64 {
        return Err("workspace exceeds 64 MiB snapshot limit".into());
    }
    let mut data = Vec::new();
    f.take(budget as u64 + 1)
        .read_to_end(&mut data)
        .map_err(err)?;
    if data.len() as u64 != m.len() {
        return Err(format!("file changed while reading: {path:?}"));
    }
    Ok(Some((
        Blob {
            exec: m.mode() & 0o100 != 0,
            data,
        },
        m.mode() & 0o777,
    )))
}

pub fn move_new(src: &Dir, old: &str, dst: &Dir, new: &str) -> Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        rustix::fs::renameat_with(src, old, dst, new, rustix::fs::RenameFlags::NOREPLACE)
            .map_err(err)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (src, old, dst, new);
        Err("safe workspace apply requires no-replace rename support".into())
    }
}
