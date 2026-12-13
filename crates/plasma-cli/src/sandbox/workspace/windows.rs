use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use plasma_tools::private as secure;

use super::{Blob, Result, err, safe_path};

const REPARSE_POINT: u32 = 0x400;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

#[derive(Clone)]
pub struct Dir(PathBuf);

pub fn open_dir(path: &Path) -> io::Result<Dir> {
    if real(path)?.is_some_and(|m| m.is_dir()) {
        Ok(Dir(path.to_path_buf()))
    } else {
        Err(io::Error::other("not a real directory"))
    }
}

pub fn command() -> Command {
    let git = [
        r"C:\Program Files\Git\cmd\git.exe",
        r"C:\Program Files (x86)\Git\cmd\git.exe",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .unwrap_or_else(|| PathBuf::from("git"));
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut c = Command::new(git);
    c.env_clear()
        .env("PATH", Path::new(&root).join("System32"))
        .env("SystemRoot", root);
    c
}

pub fn set_mode(_: &File, _: u32) -> io::Result<()> {
    Ok(())
}

fn real(path: &Path) -> io::Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(m) if m.file_attributes() & REPARSE_POINT != 0 => {
            Err(io::Error::other("symbolic link or reparse point"))
        }
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[derive(Default)]
pub struct CreatedDirs(Vec<PathBuf>);

impl CreatedDirs {
    pub fn keep(&mut self) {
        self.0.clear();
    }
}

impl Drop for CreatedDirs {
    fn drop(&mut self) {
        for dir in self.0.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}

pub fn parent(
    root: &Dir,
    path: &str,
    mut created: Option<&mut CreatedDirs>,
) -> Result<Option<(Dir, String)>> {
    safe_path(path)?;
    let mut d = root.0.clone();
    let mut parts = path.split('/').peekable();
    while let Some(p) = parts.next() {
        if parts.peek().is_none() {
            return Ok(Some((Dir(d), p.into())));
        }
        d.push(p);
        match real(&d).map_err(|e| format!("unsafe parent of {path:?}: {e}"))? {
            Some(m) if m.is_dir() => (),
            Some(_) => return Err(format!("unsafe parent of {path:?}: not a directory")),
            None if created.is_some() => {
                fs::create_dir(&d).map_err(err)?;
                if let Some(cleanup) = created.as_deref_mut() {
                    cleanup.0.push(d.clone());
                }
            }
            None => return Ok(None),
        }
        if real(&d.join(".git")).map_err(err)?.is_some() {
            return Err(format!("nested repository in {path:?}"));
        }
    }
    Err("empty path".into())
}

pub fn read_blob(root: &Dir, path: &str, budget: usize) -> Result<Option<(Blob, u32)>> {
    let Some((dir, name)) = parent(root, path, None)? else {
        return Ok(None);
    };
    let full = dir.0.join(name);
    match real(&full).map_err(|e| format!("cannot safely open {path:?}: {e}"))? {
        None => return Ok(None),
        Some(m) if !m.is_file() => return Err(format!("unsupported file type: {path:?}")),
        Some(_) => (),
    }
    let f = match OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(&full)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot safely open {path:?}: {e}")),
    };
    let m = f.metadata().map_err(err)?;
    if !m.is_file()
        || m.file_attributes() & REPARSE_POINT != 0
        || secure::link_count(&f).map_err(err)? != 1
    {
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
    Ok(Some((Blob { exec: false, data }, 0o644)))
}

pub fn move_new(src: &Dir, old: &str, dst: &Dir, new: &str) -> Result<()> {
    let from = src.0.join(old);
    let to = dst.0.join(new);
    fs::hard_link(&from, &to).map_err(err)?;
    if let Err(e) = fs::remove_file(&from) {
        let _ = fs::remove_file(&to);
        return Err(err(e));
    }
    Ok(())
}
