//! Explicit Markdown storage. This module does not decide when memory is allowed.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{
    AtFlags, Dir, FileType, FlockOperation, Mode, OFlags, Stat, flock, fstat, fsync, mkdirat, open,
    openat, renameat, statat, unlinkat,
};
use rustix::io::Errno;
use rustix::process::geteuid;
use sha2::{Digest, Sha256};

pub const MAX_NOTES: usize = 64;
pub const MAX_NOTE_BYTES: usize = 16 * 1024;
const MAX_ID_BYTES: usize = 48;
const MEMORY_DIR: &str = "memory";
const PENDING: &str = ".pending";
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Debug)]
pub enum Error {
    InvalidRoot,
    InvalidId,
    NoteTooLarge,
    TooManyEntries,
    UnsafeEntry,
    InvalidText,
    Busy,
    Io(io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidRoot => "memory needs an absolute state path without parent components and a checkout directory",
            Self::InvalidId => "memory ID must be 1 to 48 lowercase ASCII letters, digits, hyphens or underscores",
            Self::NoteTooLarge => "memory note exceeds the byte limit",
            Self::TooManyEntries => "memory checkout exceeds the directory entry limit",
            Self::UnsafeEntry => "memory path is not a private directory or single-link regular file",
            Self::InvalidText => "memory note is not UTF-8",
            Self::Busy => "memory checkout already has a writer",
            Self::Io(error) => return write!(f, "memory I/O: {error}"),
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<Errno> for Error {
    fn from(error: Errno) -> Self {
        Self::Io(error.into())
    }
}

type Result<T> = std::result::Result<T, Error>;

/// A checkout's notes under `<plasma_state>/memory/<sha256 of canonical checkout path>/`.
/// The caller supplies the checkout root (not a session subdirectory) and an absolute,
/// provisioned Plasma state directory. No component of the state path may be a symlink.
/// Construction and reads never create directories. Moving a checkout changes its scope.
pub struct LocalMemory {
    plasma_state: PathBuf,
    scope: String,
}

impl LocalMemory {
    pub fn new(plasma_state: &Path, checkout_root: &Path) -> Result<Self> {
        if !plasma_state.is_absolute()
            || plasma_state
                .components()
                .any(|part| part == Component::ParentDir)
            || !checkout_root.is_absolute()
        {
            return Err(Error::InvalidRoot);
        }
        let checkout = checkout_root.canonicalize()?;
        if !checkout.metadata()?.is_dir() {
            return Err(Error::InvalidRoot);
        }
        let scope = Sha256::digest(checkout.as_os_str().as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(Self {
            plasma_state: plasma_state.to_owned(),
            scope,
        })
    }

    /// List sorted IDs without opening note bodies. Fails rather than scanning an overfull store.
    pub fn list(&self) -> Result<Vec<String>> {
        match self.scope_dir(false)? {
            Some(dir) => scan(&dir).map(|(ids, _)| ids),
            None => Ok(Vec::new()),
        }
    }

    pub fn read(&self, id: &str) -> Result<Option<String>> {
        let name = note_name(id)?;
        let Some(dir) = self.scope_dir(false)? else {
            return Ok(None);
        };
        if !note_exists(&dir, &name)? {
            return Ok(None);
        }
        let file = match openat(
            &dir,
            name.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => File::from(fd),
            Err(Errno::NOENT) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let stat = fstat(&file)?;
        check_note(&stat)?;
        if stat.st_size > MAX_NOTE_BYTES as _ {
            return Err(Error::NoteTooLarge);
        }
        let mut bytes = Vec::new();
        file.take((MAX_NOTE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_NOTE_BYTES {
            return Err(Error::NoteTooLarge);
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| Error::InvalidText)
    }

    /// Insert or replace a note. A failed directory sync after rename may leave the new note active.
    pub fn remember(&self, id: &str, markdown: &str) -> Result<()> {
        let name = note_name(id)?;
        if markdown.len() > MAX_NOTE_BYTES {
            return Err(Error::NoteTooLarge);
        }
        let dir = self.scope_dir(true)?.ok_or(Errno::NOENT)?;
        lock_writer(&dir)?;
        if !note_exists(&dir, &name)? && scan(&dir)?.1 >= MAX_NOTES {
            return Err(Error::TooManyEntries);
        }
        // One scratch slot per checkout. A stopped writer can leave it behind, but readers ignore it.
        unlink_if_present(&dir, PENDING)?;
        if let Err(error) = stage(&dir, markdown).and_then(|()| {
            renameat(&dir, PENDING, &dir, name.as_str())?;
            Ok(())
        }) {
            let _ = unlink_if_present(&dir, PENDING);
            return Err(error);
        }
        fsync(&dir)?;
        Ok(())
    }

    /// Remove the active note and its listing; this does not erase backups or prior reads.
    pub fn forget(&self, id: &str) -> Result<bool> {
        let name = note_name(id)?;
        let Some(dir) = self.scope_dir(false)? else {
            return Ok(false);
        };
        lock_writer(&dir)?;
        let scratch_removed = unlink_if_present(&dir, PENDING)?;
        let removed = note_exists(&dir, &name)? && unlink_if_present(&dir, &name)?;
        if removed || scratch_removed {
            fsync(&dir)?;
        }
        Ok(removed)
    }

    fn scope_dir(&self, create: bool) -> Result<Option<OwnedFd>> {
        let mut dir = open("/", DIR_FLAGS, Mode::empty())?;
        // Walk from a directory descriptor so a path substitution cannot redirect an operation.
        for part in self.plasma_state.components() {
            if let Component::Normal(name) = part {
                dir = match openat(&dir, name, DIR_FLAGS, Mode::empty()) {
                    Ok(fd) => fd,
                    Err(Errno::NOENT) if !create => return Ok(None),
                    Err(err) => return Err(err.into()),
                };
            }
        }
        let Some(memory) = private_dir(&dir, MEMORY_DIR, create)? else {
            return Ok(None);
        };
        private_dir(&memory, &self.scope, create)
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn note_name(id: &str) -> Result<String> {
    if !valid_id(id) {
        return Err(Error::InvalidId);
    }
    Ok(format!("{id}.md"))
}

fn private_dir(parent: &OwnedFd, name: &str, create: bool) -> Result<Option<OwnedFd>> {
    let dir = match openat(parent, name, DIR_FLAGS, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) if create => {
            match mkdirat(parent, name, Mode::RWXU) {
                Ok(()) | Err(Errno::EXIST) => (),
                Err(err) => return Err(err.into()),
            }
            let dir = openat(parent, name, DIR_FLAGS, Mode::empty())?;
            fsync(parent)?;
            dir
        }
        Err(Errno::NOENT) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    if !owner_only(&fstat(&dir)?) {
        return Err(Error::UnsafeEntry);
    }
    Ok(Some(dir))
}

fn owner_only(stat: &Stat) -> bool {
    stat.st_uid == geteuid().as_raw() && stat.st_mode & 0o077 == 0
}

fn check_note(stat: &Stat) -> Result<()> {
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
        || stat.st_nlink != 1
        || !owner_only(stat)
    {
        return Err(Error::UnsafeEntry);
    }
    Ok(())
}

fn note_exists(dir: &OwnedFd, name: &str) -> Result<bool> {
    match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => {
            check_note(&stat)?;
            Ok(true)
        }
        Err(Errno::NOENT) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn scan(dir: &OwnedFd) -> Result<(Vec<String>, usize)> {
    let mut ids = Vec::new();
    let mut occupied = 0;
    // Count even unknown files so list and new writes stay bounded in a modified store.
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b".." | b".pending") {
            continue;
        }
        occupied += 1;
        if occupied > MAX_NOTES {
            return Err(Error::TooManyEntries);
        }
        if let Ok(name) = name.to_str()
            && let Some(id) = name.strip_suffix(".md").filter(|id| valid_id(id))
            && note_exists(dir, name)?
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort_unstable();
    Ok((ids, occupied))
}

fn lock_writer(dir: &OwnedFd) -> Result<()> {
    for attempt in 0..4 {
        match flock(dir, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(()),
            Err(Errno::WOULDBLOCK) if attempt < 3 => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(Errno::WOULDBLOCK) => return Err(Error::Busy),
            Err(err) => return Err(err.into()),
        }
    }
    Err(Error::Busy)
}

fn unlink_if_present(dir: &OwnedFd, name: &str) -> Result<bool> {
    match unlinkat(dir, name, AtFlags::empty()) {
        Ok(()) => Ok(true),
        Err(Errno::NOENT) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn stage(dir: &OwnedFd, markdown: &str) -> Result<()> {
    let mut file = File::from(openat(
        dir,
        PENDING,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    file.write_all(markdown.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests;
