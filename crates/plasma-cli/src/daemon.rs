use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use crate::{Loaded, now_ms, probe};

const READY: Duration = Duration::from_secs(15);
const LOG_CAP: u64 = 5 << 20;

pub struct Reg {
    pub url: String,
    pub password: String,
    pub yolo: bool,
    pub pid: Option<u32>,
    pub started: Option<u64>,
}

pub fn read(path: &Path) -> Option<Reg> {
    let v: serde_json::Value = toml::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    if v.get("pid").is_some()
        && !v["pid"]
            .as_u64()
            .is_some_and(|pid| (2..=i32::MAX as u64).contains(&pid))
    {
        return None;
    }
    Some(Reg {
        url: v["url"].as_str()?.to_owned(),
        password: v["password"].as_str()?.to_owned(),
        yolo: v["yolo"].as_bool().unwrap_or(false),
        pid: v["pid"].as_u64().and_then(|p| u32::try_from(p).ok()),
        started: v["started"].as_u64(),
    })
}

pub fn alive(pid: u32) -> bool {
    if pid < 2 {
        return false;
    }
    let Ok(p) = i32::try_from(pid) else {
        return false;
    };
    !matches!(kill(Pid::from_raw(p), None), Err(nix::errno::Errno::ESRCH))
}

fn signal(pid: u32, sig: Signal) -> Result<(), String> {
    if pid < 2 {
        return Err("refusing to signal a process group or init process".into());
    }
    let p = i32::try_from(pid).map_err(|e| e.to_string())?;
    kill(Pid::from_raw(p), sig).map_err(|e| format!("cannot signal pid {pid}: {e}"))
}

async fn live(path: &Path) -> Option<Reg> {
    let r = read(path)?;
    if r.pid.is_some_and(|p| !alive(p)) {
        return None;
    }
    probe(&r.url, &r.password).await.ok()?;
    Some(r)
}

pub fn detach() {
    let _ = nix::unistd::setsid();
}

/// Lifts the soft open-file limit toward the hard one: launchd hands a
/// detached server 256, which concurrent agent shells and model calls exhaust.
pub fn raise_nofile() {
    use nix::sys::resource::{Resource, getrlimit, setrlimit};
    if let Ok((soft, hard)) = getrlimit(Resource::RLIMIT_NOFILE) {
        let want = hard.min(10240);
        if soft < want {
            let _ = setrlimit(Resource::RLIMIT_NOFILE, want, hard);
        }
    }
}

pub async fn ensure(l: &Loaded, yolo: bool) -> Result<(String, String), String> {
    let reg = l.paths.registration();
    let r = match live(&reg).await {
        Some(r) => r,
        None => spawn(l, yolo).await?,
    };
    if r.yolo != yolo {
        return Err(
            "existing server YOLO mode differs; run `plasma stop` before changing modes".into(),
        );
    }
    if let Some(started) = r.started
        && let Ok(m) = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .and_then(|e| std::fs::metadata(e)?.modified())
        && m.duration_since(SystemTime::UNIX_EPOCH)
            .is_ok_and(|d| d.as_millis() > u128::from(started))
    {
        eprintln!(
            "plasma: the running server is older than this binary; run plasma stop to restart it"
        );
    }
    Ok((r.url, r.password))
}

async fn spawn(l: &Loaded, yolo: bool) -> Result<Reg, String> {
    use std::process::Stdio;
    let reg = l.paths.registration();
    if read(&reg).is_some_and(|r| r.pid.is_some_and(|p| !alive(p))) {
        let _ = std::fs::remove_file(&reg);
    }
    let log = l.paths.data.join("log");
    std::fs::create_dir_all(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let log = log.join("server.log");
    let rotated = log.with_extension("log.1");
    match std::fs::File::open(&rotated) {
        Ok(file) => file
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{}: {e}", rotated.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", rotated.display())),
    }
    let open_log = || {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&log)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok::<_, std::io::Error>(file)
    };
    let mut out = open_log().map_err(|e| format!("{}: {e}", log.display()))?;
    if out.metadata().is_ok_and(|m| m.len() > LOG_CAP)
        && std::fs::rename(&log, log.with_extension("log.1")).is_ok()
    {
        out = open_log().map_err(|e| format!("{}: {e}", log.display()))?;
    }
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["serve", "--detached"]);
    if yolo {
        cmd.arg("--yolo");
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| format!("cannot start the server: {e}"))?;
    let deadline = Instant::now() + READY;
    let mut exited = None;
    loop {
        if let Some(r) = live(&reg).await {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(r);
        }
        if exited.is_none() && child.try_wait().map_err(|e| e.to_string())?.is_some() {
            exited = Some(Instant::now() + Duration::from_secs(3));
        }
        if exited.is_some_and(|t| Instant::now() >= t) || Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if exited.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    Err(format!("the server did not start; see {}", log.display()))
}

pub async fn stop(l: &Loaded, force: bool) -> Result<u8, String> {
    let reg = l.paths.registration();
    let Some(r) = read(&reg) else {
        println!("plasma: no server running");
        return Ok(0);
    };
    let Some(pid) = r.pid.filter(|p| alive(*p)) else {
        let _ = std::fs::remove_file(&reg);
        println!("plasma: no server running");
        return Ok(0);
    };
    if !force && probe(&r.url, &r.password).await.is_err() {
        return Err(format!(
            "pid {pid} is alive but does not answer at {}; plasma stop --force kills it",
            r.url
        ));
    }
    signal(
        pid,
        if force {
            Signal::SIGKILL
        } else {
            Signal::SIGTERM
        },
    )?;
    let deadline = Instant::now() + Duration::from_secs(if force { 5 } else { 15 });
    while alive(pid) {
        if Instant::now() >= deadline {
            return Err(format!(
                "server pid {pid} did not stop; plasma stop --force kills it"
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if read(&reg).is_some_and(|x| x.pid == Some(pid)) {
        let _ = std::fs::remove_file(&reg);
    }
    println!("plasma: server stopped (pid {pid})");
    Ok(0)
}

pub async fn status(l: &Loaded) -> String {
    let Some(r) = read(&l.paths.registration()).filter(|r| r.pid.is_some_and(alive)) else {
        return "not running (starts with the next `plasma`)".into();
    };
    let mut s = format!("pid {} at {}", r.pid.unwrap_or(0), r.url);
    if let Some(t) = r.started {
        let secs = now_ms().saturating_sub(t) / 1000;
        s.push_str(&format!(", up {}", up(secs)));
    }
    if r.yolo {
        s.push_str(", yolo");
    }
    let ep = plasma_protocol::Endpoint::parse(&r.url).map(|e| e.with_password(&r.password));
    let client = ep
        .ok()
        .and_then(|e| plasma_protocol::Client::new(e).ok())
        .map(|c| c.with_timeout(Duration::from_secs(1)));
    match client {
        Some(c) => match c.active_sessions().await {
            Ok(a) => s.push_str(&format!(", {} running", a.len())),
            Err(_) => s.push_str(", not answering"),
        },
        None => s.push_str(", not answering"),
    }
    s
}

fn up(s: u64) -> String {
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m{}s", s / 60, s % 60),
        3600..86400 => format!("{}h{}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d{}h", s / 86400, s % 86400 / 3600),
    }
}

/// The running server's address, starting one first when none runs.
pub async fn connect() -> Result<(String, String), String> {
    let l = crate::load()?;
    if let Some(r) = read(&l.paths.registration()).filter(|r| r.pid.is_some_and(alive)) {
        return Ok((r.url, r.password));
    }
    ensure(&l, l.yolo).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn registry_rejects_process_group_and_invalid_pids_without_signalling()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("server.toml");
        for pid in ["0", "1", "-1", "2147483648", "'bad'"] {
            std::fs::write(
                &path,
                format!("url='http://127.0.0.1:1'\npassword='synthetic'\npid={pid}\n"),
            )?;
            assert!(super::read(&path).is_none(), "{pid}");
        }
        assert!(!super::alive(0));
        assert!(!super::alive(1));
        assert!(super::signal(0, nix::sys::signal::Signal::SIGTERM).is_err());
        std::fs::write(
            &path,
            "url='http://127.0.0.1:1'\npassword='synthetic'\npid=123\n",
        )?;
        assert_eq!(
            super::read(&path).ok_or("missing valid registry")?.pid,
            Some(123)
        );
        Ok(())
    }
}
