use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub(super) struct Job {
    pub program: String,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub path: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Status {
    pub detail: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Pending {
    pub id: String,
    pub detail: String,
}

pub(super) fn validate(kind: &str, value: &str) -> io::Result<()> {
    if super::valid(value) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "invalid {kind}: use 1-64 ASCII letters, digits, '_' or '-', starting with a letter or digit"
            ),
        ))
    }
}

fn root(data: &Path, sid: &str) -> PathBuf {
    data.join("monitors").join(sid)
}

fn lifecycle_lock(data: &Path) -> io::Result<File> {
    let guard = File::open(data)?;
    guard.lock()?;
    Ok(guard)
}

pub(crate) fn remove_session(data: &Path, sid: &str) -> io::Result<File> {
    remove_session_with(data, sid, Launchd::user)
}

pub(super) fn remove_session_with(
    data: &Path,
    sid: &str,
    scheduler: impl FnOnce() -> io::Result<Launchd>,
) -> io::Result<File> {
    validate("session", sid)?;
    let guard = lifecycle_lock(data)?;
    let dir = root(data, sid);
    for path in [data.join("monitors"), dir.clone()] {
        match path.symlink_metadata() {
            Ok(m) if m.is_dir() => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(guard),
            Err(e) => return Err(e),
            _ => return Err(io::Error::other("not a monitor directory")),
        }
    }
    let mut entries = fs::read_dir(&dir)?.peekable();
    if entries.peek().is_some() {
        let launchd = scheduler()?;
        for entry in entries {
            let name = entry?.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| io::Error::other("invalid monitor name"))?;
            validate("monitor name", name)?;
            launchd.remove(data, sid, name)?;
        }
    }
    fs::remove_dir(dir)?;
    Ok(guard)
}

pub(super) fn registration_guard(data: &Path, sid: &str) -> io::Result<File> {
    crate::sandbox::require_host_store(data)?;
    let guard = lifecycle_lock(data)?;
    if plasma_store::Reader::open(data)
        .and_then(|r| r.session(sid))
        .map_err(io::Error::other)?
        .val
        .is_none()
    {
        return Err(io::Error::other("session no longer exists"));
    }
    Ok(guard)
}

pub fn add(
    data: &Path,
    sid: &str,
    dir: &Path,
    name: &str,
    seconds: i32,
    program: &str,
    args: &[String],
) -> io::Result<()> {
    validate("session id", sid)?;
    validate("monitor name", name)?;
    if seconds < 1 || program.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "monitor requires a positive interval and a nonempty program",
        ));
    }
    let job = Job {
        program: program.into(),
        args: args.to_vec(),
        dir: std::path::absolute(dir)?,
        path: std::env::var_os("PATH").map(Into::into),
    };
    let _guard = registration_guard(data, sid)?;
    Launchd::user()?.add(
        &std::path::absolute(data)?,
        sid,
        name,
        seconds,
        &job,
        &std::env::current_exe()?,
    )
}

pub fn remove(data: &Path, sid: &str, name: &str) -> io::Result<()> {
    crate::sandbox::require_host_store(data)?;
    validate("session id", sid)?;
    validate("monitor name", name)?;
    Launchd::user()?.remove(data, sid, name)
}

pub async fn tick(data: &Path, sid: &str, name: &str) -> io::Result<()> {
    crate::sandbox::require_host_store(data)?;
    validate("session id", sid)?;
    validate("monitor name", name)?;
    super::check::tick(
        &root(data, sid).join(name),
        std::time::Duration::from_secs(120),
    )
    .await
}

pub fn list(data: &Path, sid: &str) -> io::Result<Vec<(String, String)>> {
    crate::sandbox::require_host_store(data)?;
    validate("session id", sid)?;
    let root = root(data, sid);
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut rows = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if super::valid(&name) && entry.file_type()?.is_dir() {
            match status(&entry.path()) {
                Ok(row) => rows.push((name, super::check::line(&row.detail))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
        }
    }
    rows.sort_unstable();
    Ok(rows)
}

pub(super) fn status(dir: &Path) -> io::Result<Status> {
    Ok(serde_json::from_reader(File::open(
        dir.join("status.json"),
    )?)?)
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        fs::remove_file(path)?;
        return Err(e);
    }
    Ok(())
}

fn replace(dir: &Path, name: &str, record: &impl Serialize) -> io::Result<()> {
    let tmp = dir.join(".record.tmp");
    match fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    write_new(&tmp, &serde_json::to_vec(record)?)?;
    fs::rename(tmp, dir.join(name))?;
    File::open(dir)?.sync_all()
}

pub(super) fn publish(dir: &Path, detail: String) -> io::Result<()> {
    let guard = File::open(dir)?;
    guard.lock()?;
    if status(dir)?.detail == detail {
        return Ok(());
    }
    if !detail.is_empty() {
        let pending = Pending {
            id: crate::session_id().map_err(io::Error::other)?,
            detail: detail.clone(),
        };
        replace(dir, "pending.json", &pending)?;
    }
    replace(dir, "status.json", &Status { detail })
}

pub fn ack(dir: &Path, id: &str) -> io::Result<()> {
    use rustix::fs::{AtFlags, Mode, OFlags, openat, unlinkat};

    let remove = || -> io::Result<()> {
        let guard = File::open(dir)?;
        guard.lock()?;
        let name = "pending.json";
        let file = openat(
            &guard,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        let pending: Pending = serde_json::from_reader(File::from(file))?;
        if pending.id == id {
            unlinkat(&guard, name, AtFlags::empty())?;
            guard.sync_all()?;
        }
        Ok(())
    };
    match remove() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(super) struct Launchd {
    pub agents: PathBuf,
    pub ctl: PathBuf,
    pub domain: String,
}

impl Launchd {
    pub fn user() -> io::Result<Self> {
        let home = plasma_store::home_dir().ok_or_else(|| io::Error::other("set HOME"))?;
        let uid = rustix::process::getuid().as_raw();
        Ok(Self {
            agents: home.join("Library/LaunchAgents"),
            ctl: "/bin/launchctl".into(),
            domain: format!("gui/{uid}"),
        })
    }

    fn ctl(&self, op: &str, target: &str, path: Option<&Path>) -> io::Result<()> {
        let out = Command::new(&self.ctl)
            .args([op, target])
            .args(path)
            .output()?;
        if out.status.success() || (op == "bootout" && matches!(out.status.code(), Some(3 | 113))) {
            return Ok(());
        }
        Err(io::Error::other(format!(
            "launchctl {op} ({}): {}",
            out.status,
            super::check::line(&String::from_utf8_lossy(&out.stderr))
        )))
    }

    pub fn add(
        &self,
        data: &Path,
        sid: &str,
        name: &str,
        seconds: i32,
        job: &Job,
        exe: &Path,
    ) -> io::Result<()> {
        crate::sandbox::require_host_store(data)?;
        let label = label(sid, name);
        let plist = self.agents.join(format!("{label}.plist"));
        let xml = plist_xml(data, exe, sid, name, seconds)?;
        let root = root(data, sid);
        let private = |dir: &Path| DirBuilder::new().recursive(true).mode(0o700).create(dir);
        private(&self.agents)?;
        private(&root)?;
        let guard = File::open(&root)?;
        guard.lock()?;
        let dir = root.join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| io::Error::new(e.kind(), format!("cannot add monitor {name}: {e}")))?;
        let install = || {
            write_new(&dir.join("job.json"), &serde_json::to_vec(job)?)?;
            replace(
                &dir,
                "status.json",
                &Status {
                    detail: String::new(),
                },
            )?;
            write_new(&plist, xml.as_bytes())?;
            if let Err(e) = self.ctl("bootstrap", &self.domain, Some(&plist)) {
                fs::remove_file(&plist)?;
                return Err(e);
            }
            Ok(())
        };
        if let Err(e) = install() {
            fs::remove_dir_all(&dir)?;
            return Err(e);
        }
        Ok(())
    }

    pub fn remove(&self, data: &Path, sid: &str, name: &str) -> io::Result<()> {
        crate::sandbox::require_host_store(data)?;
        let root = root(data, sid);
        let guard = File::open(&root)?;
        guard.lock()?;
        let dir = root.join(name);
        if !fs::symlink_metadata(&dir)?.is_dir() {
            return Err(io::Error::other("not a monitor directory"));
        }
        let label = label(sid, name);
        self.ctl("bootout", &format!("{}/{label}", self.domain), None)?;
        let job = File::open(dir.join("job.json"))?;
        job.lock()?;
        let plist = self.agents.join(format!("{label}.plist"));
        match fs::remove_file(plist) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let directory = File::open(&dir)?;
        directory.lock()?;
        fs::remove_dir_all(dir)
    }
}

fn label(sid: &str, name: &str) -> String {
    format!(
        "com.plasma.monitor.{}.{}",
        sid.to_ascii_lowercase(),
        name.to_ascii_lowercase()
    )
}

fn xml_path(path: &Path) -> io::Result<String> {
    let value = path
        .to_str()
        .filter(|s| {
            s.chars()
                .all(|c| c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
        })
        .ok_or_else(|| io::Error::other("path cannot be represented in a launchd plist"))?;
    Ok(value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;"))
}

fn plist_xml(data: &Path, exe: &Path, sid: &str, name: &str, seconds: i32) -> io::Result<String> {
    let data = xml_path(data)?;
    let exe = xml_path(exe)?;
    let label = label(sid, name);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>_monitor-tick</string><string>{sid}</string><string>{name}</string></array>
<key>EnvironmentVariables</key><dict><key>PLASMA_MONITOR_DATA</key><string>{data}</string></dict>
<key>StartInterval</key><integer>{seconds}</integer>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
    ))
}
