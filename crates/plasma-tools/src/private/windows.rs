use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use windows_permissions::constants::{SeObjectType, SecurityInformation};
use windows_permissions::utilities::current_process_sid;
use windows_permissions::wrappers::{GetNamedSecurityInfo, GetSecurityInfo, SetNamedSecurityInfo};
use windows_permissions::{LocalBox, SecurityDescriptor};

const REPARSE_POINT: u32 = 0x400;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const INHERIT_ONLY: u8 = 0x08;
const ACCESS_ALLOWED: u8 = 0;
const SYSTEM: &str = "S-1-5-18";
const ADMINISTRATORS: &str = "S-1-5-32-544";
const INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
const PRIVATE_BENIGN: u32 = 0x0010_0000 | 0x0002_0000 | 0x80;
const REPLACE: u32 =
    0x40 | 0x0001_0000 | 0x0004_0000 | 0x0008_0000 | 0x4000_0000 | 0x1000_0000 | 0x0002;

pub fn plain(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

fn me() -> io::Result<String> {
    Ok(current_process_sid()?.to_string())
}

fn trusted(sid: &str, me: &str, extra: &[&str]) -> bool {
    sid == me || sid == SYSTEM || sid == ADMINISTRATORS || extra.contains(&sid)
}

fn untrusted_grant(sd: &SecurityDescriptor, me: &str, allowed: u32, extra: &[&str]) -> bool {
    let Some(acl) = sd.dacl() else {
        return true;
    };
    (0..acl.len()).any(|i| {
        acl.get_ace(i).is_some_and(|ace| {
            ace.ace_type() as u8 == ACCESS_ALLOWED
                && ace.flags().bits() as u8 & INHERIT_ONLY == 0
                && ace.mask().bits() & !allowed != 0
                && ace
                    .sid()
                    .is_none_or(|sid| !trusted(&sid.to_string(), me, extra))
        })
    })
}

fn owned(sd: &SecurityDescriptor, me: &str, extra: &[&str]) -> bool {
    sd.owner()
        .is_some_and(|sid| trusted(&sid.to_string(), me, extra))
}

fn named(path: &Path) -> io::Result<LocalBox<SecurityDescriptor>> {
    GetNamedSecurityInfo(
        plain(path).as_os_str(),
        SeObjectType::SE_FILE_OBJECT,
        SecurityInformation::Owner | SecurityInformation::Dacl,
    )
}

fn restrict(path: &Path) -> io::Result<()> {
    let sid = current_process_sid()?;
    let sd: LocalBox<SecurityDescriptor> =
        format!("D:PAI(A;OICI;FA;;;{sid})(A;OICI;FA;;;{SYSTEM})")
            .parse()
            .map_err(|e: io::Error| e)?;
    SetNamedSecurityInfo(
        plain(path).as_os_str(),
        SeObjectType::SE_FILE_OBJECT,
        SecurityInformation::Dacl | SecurityInformation::ProtectedDacl,
        None,
        None,
        sd.dacl(),
        None,
    )
}

pub fn check_dir(path: &Path, private: bool) -> bool {
    let Ok(me) = me() else {
        return false;
    };
    let allowed = if private { PRIVATE_BENIGN } else { !REPLACE };
    path.symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE_POINT == 0)
        && named(path)
            .is_ok_and(|sd| owned(&sd, &me, &[]) && !untrusted_grant(&sd, &me, allowed, &[]))
}

pub fn check_ancestors(path: &Path) -> Result<(), String> {
    let me = me().map_err(|e| e.to_string())?;
    for p in path.ancestors() {
        let sd = named(p).map_err(|e| format!("{}: {e}", p.display()))?;
        if !owned(&sd, &me, &[INSTALLER]) || untrusted_grant(&sd, &me, !REPLACE, &[INSTALLER]) {
            return Err(format!("untrusted sandbox data ancestor: {}", p.display()));
        }
    }
    Ok(())
}

pub fn create_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)?;
    restrict(path)
}

pub fn create_dir_all(path: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    for p in path.ancestors() {
        if p.try_exists()? {
            break;
        }
        missing.push(p);
    }
    for p in missing.into_iter().rev() {
        match create_dir(p) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

pub fn tempdir_in(parent: &Path, prefix: &str) -> io::Result<TempDir> {
    let dir = tempfile::Builder::new().prefix(prefix).tempdir_in(parent)?;
    restrict(dir.path())?;
    Ok(dir)
}

pub fn tempdir(prefix: &str) -> io::Result<TempDir> {
    tempdir_in(&std::env::temp_dir(), prefix)
}

pub fn open_private_file(path: &Path, max_len: u64) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    let m = f.metadata()?;
    let links = winapi_util::file::information(winapi_util::Handle::from_file(f.try_clone()?))?
        .number_of_links();
    let me = me()?;
    let sd = GetSecurityInfo(
        &f,
        SeObjectType::SE_FILE_OBJECT,
        SecurityInformation::Owner | SecurityInformation::Dacl,
    )?;
    if !m.is_file()
        || m.file_attributes() & REPARSE_POINT != 0
        || links != 1
        || m.len() > max_len
        || !owned(&sd, &me, &[])
        || untrusted_grant(&sd, &me, PRIVATE_BENIGN, &[])
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unsafe file"));
    }
    Ok(f)
}

pub fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let h = winapi_util::Handle::from_path_any(path)?;
    let i = winapi_util::file::information(h)?;
    Ok((i.volume_serial_number(), i.file_index()))
}

pub fn sync_dir(_path: &Path) -> io::Result<()> {
    Ok(())
}

fn lock_path(final_dir: &Path) -> io::Result<PathBuf> {
    let name = final_dir
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no directory name"))?;
    let mut name = name.to_owned();
    name.push(".lock");
    Ok(final_dir.with_file_name(name))
}

pub fn lock_target(_current: &Path, final_dir: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(lock_path(final_dir)?)
}

pub fn remove_lock(final_dir: &Path) {
    if let Ok(p) = lock_path(final_dir) {
        let _ = fs::remove_file(p);
    }
}

pub fn link_count(file: &File) -> io::Result<u64> {
    let h = winapi_util::Handle::from_file(file.try_clone()?);
    Ok(winapi_util::file::information(h)?.number_of_links())
}

pub fn create_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().create_new(true).write(true).open(path)
}

pub fn is_lock_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "lock")
}
