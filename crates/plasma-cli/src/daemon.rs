use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

#[cfg(unix)]
use nix::sys::signal::{Signal, kill};
#[cfg(unix)]
use nix::unistd::Pid;

use crate::{Loaded, now_ms, probe};

#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const READY: Duration = Duration::from_secs(15);
/// The wait between readiness checks. A check without a registration is one
/// failed file open, so a server that registers mid-wait is found within it.
const POLL: Duration = Duration::from_millis(10);
const LOG_CAP: u64 = 5 << 20;
/// How long `status` waits for a server that is busy but alive.
const PROBE: Duration = Duration::from_secs(5);

pub struct Reg {
    pub url: String,
    pub password: String,
    pub yolo: bool,
    pub pid: Option<u32>,
    pub started: Option<u64>,
    pub exe: Option<String>,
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
        exe: v["exe"].as_str().map(str::to_owned),
    })
}

#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    if pid < 2 {
        return false;
    }
    let Ok(p) = i32::try_from(pid) else {
        return false;
    };
    !matches!(kill(Pid::from_raw(p), None), Err(nix::errno::Errno::ESRCH))
}

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    pid >= 2 && image(pid).is_some()
}

#[cfg(windows)]
fn hidden(cmd: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
}

/// The image name of process `pid`, from `tasklist`.
#[cfg(windows)]
fn image(pid: u32) -> Option<String> {
    let out = hidden(&mut std::process::Command::new("tasklist"))
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .ok()?;
    tasklist_image(&String::from_utf8_lossy(&out.stdout), pid)
}

/// The image name in the `tasklist /FO CSV /NH` row of `pid`.
#[cfg(any(windows, test))]
fn tasklist_image(out: &str, pid: u32) -> Option<String> {
    let want = pid.to_string();
    out.lines().find_map(|l| {
        let mut f = l.trim().trim_matches('"').split("\",\"");
        let name = f.next()?;
        (f.next()? == want).then(|| name.to_owned())
    })
}

#[cfg(unix)]
fn signal(pid: u32, sig: Signal) -> Result<(), String> {
    if pid < 2 {
        return Err("refusing to signal a process group or init process".into());
    }
    let p = i32::try_from(pid).map_err(|e| e.to_string())?;
    kill(Pid::from_raw(p), sig).map_err(|e| format!("cannot signal pid {pid}: {e}"))
}

#[cfg(unix)]
/// Whether `pid` is still the server that wrote the registration: run by the
/// registration's owner, started no later than it was written, and running the
/// executable it names. A reused pid starts after the old server died and is
/// rarely the same program, so it fails one of the checks.
fn owned(pid: u32, started: Option<u64>, uid: u32, exe: Option<&str>) -> bool {
    let Some(started) = started else {
        return false;
    };
    let Ok(out) = std::process::Command::new("ps")
        .args(["-o", "uid=,etime=,comm=", "-p", &pid.to_string()])
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some((owner, rest)) = text.trim().split_once(char::is_whitespace) else {
        return false;
    };
    let Some((etime, comm)) = rest.trim_start().split_once(char::is_whitespace) else {
        return false;
    };
    let Some(secs) = elapsed(etime) else {
        return false;
    };
    // etime has whole-second resolution and rounds down.
    out.status.success()
        && owner.parse() == Ok(uid)
        && now_ms().saturating_sub(secs * 1000) <= started + 2000
        && exe.is_none_or(|exe| same_program(exe, comm.trim()))
}

/// `comm` is the executable's name, cut to 15 characters on Linux, a path
/// on macOS and the image name (`plasma.exe`, any case) on Windows.
fn same_program(exe: &str, comm: &str) -> bool {
    let name = |p: &str| {
        let n = Path::new(p)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        if cfg!(windows) { n.to_lowercase() } else { n }
    };
    let (want, got) = (name(exe), name(comm));
    !got.is_empty() && (got == want || got == want.chars().take(15).collect::<String>())
}

/// `ps` etime, `[[dd-]hh:]mm:ss`, in seconds.
#[cfg(unix)]
fn elapsed(s: &str) -> Option<u64> {
    let (days, rest) = s.split_once('-').unwrap_or(("0", s));
    let mut secs = days.parse::<u64>().ok()? * 86400;
    let mut parts = rest.split(':').rev();
    for unit in [1, 60, 3600] {
        if let Some(p) = parts.next() {
            secs += p.parse::<u64>().ok()? * unit;
        }
    }
    parts.next().is_none().then_some(secs)
}

async fn live(path: &Path) -> Option<Reg> {
    let r = read(path)?;
    if r.pid.is_some_and(|p| !alive(p)) {
        return None;
    }
    probe(&r.url, &r.password).await.ok()?;
    Some(r)
}

#[cfg(unix)]
pub fn detach() {
    let _ = nix::unistd::setsid();
}

/// Windows detaches the server when the launcher spawns it, with creation flags.
#[cfg(windows)]
pub fn detach() {}

#[cfg(windows)]
pub fn raise_nofile() {}

/// Lifts the soft open-file limit toward the hard one: launchd hands a
/// detached server 256, which concurrent agent shells and model calls exhaust.
#[cfg(unix)]
pub fn raise_nofile() {
    use nix::sys::resource::{Resource, getrlimit, setrlimit};
    let Ok((soft, hard)) = getrlimit(Resource::RLIMIT_NOFILE) else {
        return;
    };
    let want = if cfg!(target_os = "macos") {
        hard.min(10240)
    } else {
        hard
    };
    if soft < want {
        let _ = setrlimit(Resource::RLIMIT_NOFILE, want, hard);
    }
}

pub async fn ensure(l: &Loaded, yolo: bool) -> Result<(String, String), String> {
    let r = attach(l, yolo).await?;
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

/// A live registration, else a server the managed service is about to
/// register, else a fresh detached server. The rules a launch and a revival
/// share.
async fn attach(l: &Loaded, yolo: bool) -> Result<Reg, String> {
    let reg = l.paths.registration();
    match live(&reg).await {
        Some(r) => Ok(r),
        None => match crate::service::active_for_store() {
            Some(log) => {
                let deadline = Instant::now() + READY;
                loop {
                    if let Some(r) = live(&reg).await {
                        break Ok(r);
                    }
                    if Instant::now() >= deadline {
                        break Err(format!(
                            "the managed server is not answering; see {}",
                            log.display()
                        ));
                    }
                    tokio::time::sleep(POLL).await;
                }
            }
            None => spawn(l, yolo).await,
        },
    }
}

/// Starts a server for clients that are already attached: a launcher whose
/// TUI outlived its server calls this while the registration is gone and no
/// service owns the store, so the clients follow the new registration.
pub async fn revive(l: &Loaded, yolo: bool) -> Result<(), String> {
    attach(l, yolo).await.map(|_| ())
}

/// Mode 0600; Windows files stay as the profile's access rules make them.
fn private(file: &std::fs::File) -> std::io::Result<()> {
    #[cfg(unix)]
    return file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600));
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

async fn spawn(l: &Loaded, yolo: bool) -> Result<Reg, String> {
    use std::process::Stdio;
    let reg = l.paths.registration();
    if let Some(r) = live(&reg).await {
        return Ok(r);
    }
    let log = l.paths.data.join("log");
    std::fs::create_dir_all(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let log = log.join("server.log");
    let rotated = log.with_extension("log.1");
    match std::fs::File::open(&rotated) {
        Ok(file) => private(&file).map_err(|e| format!("{}: {e}", rotated.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", rotated.display())),
    }
    let open_log = || {
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let file = opts.open(&log)?;
        private(&file)?;
        Ok::<_, std::io::Error>(file)
    };
    let mut out = open_log().map_err(|e| format!("{}: {e}", log.display()))?;
    if out.metadata().is_ok_and(|m| m.len() > LOG_CAP)
        && std::fs::rename(&log, log.with_extension("log.1")).is_ok()
    {
        out = open_log().map_err(|e| format!("{}: {e}", log.display()))?;
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let launch = || {
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(["serve", "--detached"]);
        if yolo {
            cmd.arg("--yolo");
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(
            &mut cmd,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW,
        );
        cmd.stdin(Stdio::null())
            .stdout(out.try_clone().map_err(|e| e.to_string())?)
            .stderr(out.try_clone().map_err(|e| e.to_string())?)
            .spawn()
            .map_err(|e| format!("cannot start the server: {e}"))
    };
    let mut child = launch()?;
    let mut deadline = Instant::now() + READY;
    let mut exited = false;
    loop {
        if let Some(r) = live(&reg).await {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(r);
        }
        if !exited && let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if status.success() && Instant::now() < deadline {
                // Exit 0 means another process held the store. Its registration
                // is not there yet, or is already gone while it shuts down.
                child = launch()?;
            } else {
                exited = true;
                if !status.success() {
                    deadline = deadline.min(Instant::now() + Duration::from_secs(3));
                }
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    Err(format!("the server did not start; see {}", log.display()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Graceful,
    Force,
}

pub async fn stop(l: &Loaded, mode: Stop) -> Result<u8, String> {
    let reg = l.paths.registration();
    let file = read(&reg);
    let found = file
        .as_ref()
        .and_then(|r| r.pid.filter(|p| alive(*p)).map(|pid| (r, pid)));
    let Some((r, pid)) = found else {
        if file.is_some() {
            let _ = std::fs::remove_file(&reg);
        }
        return stop_unregistered(l, mode).await;
    };
    if mode == Stop::Graceful && probe(&r.url, &r.password).await.is_err() {
        return Err(format!(
            "pid {pid} is alive but does not answer at {}; plasma stop --force kills it",
            r.url
        ));
    }
    if mode == Stop::Force && !confirmed(&reg, pid, r)? {
        return Err(format!(
            "pid {pid} cannot be confirmed as the server registered in {}; not killing it",
            reg.display()
        ));
    }
    end(pid, mode).await?;
    if read(&reg).is_some_and(|x| x.pid == Some(pid)) {
        let _ = std::fs::remove_file(&reg);
    }
    println!("plasma: server stopped (pid {pid})");
    Ok(0)
}

#[cfg(unix)]
fn confirmed(reg: &Path, pid: u32, r: &Reg) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(reg).map_err(|e| format!("{}: {e}", reg.display()))?;
    Ok(owned(pid, r.started, meta.uid(), r.exe.as_deref()))
}

#[cfg(windows)]
fn confirmed(_: &Path, pid: u32, r: &Reg) -> Result<bool, String> {
    Ok(r.exe
        .as_deref()
        .is_none_or(|exe| image(pid).is_some_and(|i| same_program(exe, &i))))
}

/// Windows has no signal a detached, console-less server can catch, so both
/// modes end the process and its children with `taskkill /T /F`. The store
/// survives a kill.
#[cfg(windows)]
fn terminate(pid: u32) -> Result<(), String> {
    let out = hidden(&mut std::process::Command::new("taskkill"))
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .output()
        .map_err(|e| format!("cannot run taskkill: {e}"))?;
    if out.status.success() || !alive(pid) {
        return Ok(());
    }
    Err(format!(
        "cannot stop pid {pid}: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

#[cfg(unix)]
fn terminate(pid: u32, mode: Stop) -> Result<(), String> {
    signal(
        pid,
        if mode == Stop::Force {
            Signal::SIGKILL
        } else {
            Signal::SIGTERM
        },
    )
}

async fn end(pid: u32, mode: Stop) -> Result<(), String> {
    #[cfg(unix)]
    terminate(pid, mode)?;
    #[cfg(windows)]
    terminate(pid)?;
    let deadline = Instant::now() + Duration::from_secs(if mode == Stop::Force { 5 } else { 15 });
    while alive(pid) {
        if Instant::now() >= deadline {
            return Err(format!(
                "server pid {pid} did not stop; plasma stop --force kills it"
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// A server that removed its registration (a stop that hangs removes it
/// first) still holds the store and its lock names it, so it can be stopped
/// and the next one can start. Only a program of the same name run by the same
/// user is signalled.
async fn stop_unregistered(l: &Loaded, mode: Stop) -> Result<u8, String> {
    let Some(pid) = plasma_store::lock_holder(&l.paths.data).filter(|p| alive(*p)) else {
        println!("plasma: no server running");
        return Ok(0);
    };
    let exe = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .display()
        .to_string();
    if !ran_by(&l.paths.data, pid, &exe)? {
        return Err(format!(
            "pid {pid} holds the store but cannot be confirmed as a plasma of yours; not signalling it"
        ));
    }
    end(pid, mode).await?;
    println!("plasma: server stopped (pid {pid}, registration was gone)");
    Ok(0)
}

#[cfg(unix)]
fn ran_by(data: &Path, pid: u32, exe: &str) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata(data)
        .map_err(|e| format!("{}: {e}", data.display()))?
        .uid();
    let Ok(out) = std::process::Command::new("ps")
        .args(["-o", "uid=,comm=", "-p", &pid.to_string()])
        .output()
    else {
        return Ok(false);
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some((owner, comm)) = text.trim().split_once(char::is_whitespace) else {
        return Ok(false);
    };
    Ok(out.status.success() && owner.parse() == Ok(uid) && same_program(exe, comm.trim()))
}

#[cfg(windows)]
fn ran_by(_: &Path, pid: u32, exe: &str) -> Result<bool, String> {
    Ok(image(pid).is_some_and(|i| same_program(exe, &i)))
}

pub async fn status(l: &Loaded) -> String {
    let Some(r) = read(&l.paths.registration()).filter(|r| r.pid.is_some_and(alive)) else {
        return "not running (starts with the next `plasma`)".into();
    };
    report(&r, PROBE).await
}

/// The line starts with `answering <latency>` or `not answering (<why>)`, then
/// the registered server. The latency is how long a probe took, so a busy host
/// shows as seconds, not as an outage; only `not answering` is a failed probe.
async fn report(r: &Reg, probe: Duration) -> String {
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
        .map(|c| c.with_timeout(probe));
    let Some(c) = client else {
        return format!("not answering (the registration is unusable), {s}");
    };
    let sent = Instant::now();
    match c.active_sessions().await {
        Ok(a) => format!(
            "answering {}, {s}, {} running",
            took(sent.elapsed()),
            a.len()
        ),
        Err(plasma_protocol::Error::Retryable(m)) if m.ends_with("did not answer in time") => {
            format!("not answering (no answer in {}), {s}", took(probe))
        }
        Err(plasma_protocol::Error::Retryable(m)) if m.ends_with("is not reachable") => {
            format!("not answering (not reachable), {s}")
        }
        Err(e) => format!("not answering ({e}), {s}"),
    }
}

fn took(d: Duration) -> String {
    if d < Duration::from_secs(1) {
        format!("{}ms", d.as_millis())
    } else {
        format!("{:.1}s", d.as_secs_f64())
    }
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
    fn tasklist_rows_name_the_image_of_a_pid() {
        let out = "\"plasma.exe\",\"4242\",\"Console\",\"1\",\"12,345 K\"\r\n";
        assert_eq!(
            super::tasklist_image(out, 4242).as_deref(),
            Some("plasma.exe")
        );
        assert_eq!(super::tasklist_image(out, 424), None);
        let none = "INFO: No tasks are running which match the specified criteria.\r\n";
        assert_eq!(super::tasklist_image(none, 4242), None);
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
    #[test]
    fn force_stop_only_trusts_a_pid_started_before_its_registration()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::MetadataExt;
        let me = std::fs::metadata(std::env::current_exe()?)?.uid();
        let mut child = std::process::Command::new("sleep").arg("30").spawn()?;
        let pid = child.id();
        let now = crate::now_ms();
        let checks = [
            super::owned(pid, Some(now), me, None),
            super::owned(pid, Some(now - 60_000), me, None),
            super::owned(pid, None, me, None),
            super::owned(pid, Some(now), me + 1, None),
            super::owned(pid, Some(now), me, Some("/opt/plasma/bin/sleep")),
            super::owned(pid, Some(now), me, Some("/opt/plasma/bin/plasma")),
        ];
        child.kill()?;
        child.wait()?;
        assert_eq!(checks, [true, false, false, false, true, false]);
        assert!(super::same_program("/a b/plasma", "/c d/plasma"));
        assert!(super::same_program(
            "/x/plasma-with-a-long-name",
            "plasma-with-a-l"
        ));
        assert!(!super::same_program("/x/plasma", "plasma-tui"));
        assert!(!super::same_program("/x/plasma", ""));
        assert_eq!(super::elapsed("05"), Some(5));
        assert_eq!(super::elapsed("01:02"), Some(62));
        assert_eq!(
            super::elapsed("2-03:04:05"),
            Some(2 * 86400 + 3 * 3600 + 245)
        );
        assert_eq!(super::elapsed("1:2:3:4"), None);
        Ok(())
    }

    #[test]
    fn readiness_is_checked_often_enough_not_to_delay_the_handoff() {
        let checks_per_old_poll = 100 / super::POLL.as_millis();
        assert!(checks_per_old_poll >= 5, "{checks_per_old_poll}");
    }

    /// Answers `GET /api/session/active` after `delay`, or never.
    async fn registered(
        delay: Option<std::time::Duration>,
    ) -> Result<super::Reg, Box<dyn std::error::Error>> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/", listener.local_addr()?);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    match delay {
                        Some(d) => tokio::time::sleep(d).await,
                        None => std::future::pending().await,
                    }
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"data\":{}}")
                        .await;
                });
            }
        });
        Ok(super::Reg {
            url,
            password: "synthetic".into(),
            yolo: false,
            pid: Some(std::process::id()),
            started: Some(crate::now_ms() - 5_000),
            exe: None,
        })
    }

    fn states(line: &str) -> Vec<&str> {
        line.split(' ').take(3).collect()
    }

    #[tokio::test]
    async fn the_server_line_tells_a_slow_answer_from_a_timeout_and_from_a_refusal()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::time::Duration;
        let probe = Duration::from_secs(3);
        let r = registered(Some(Duration::ZERO)).await?;
        let line = super::report(&r, probe).await;
        assert_eq!(states(&line)[0], "answering", "{line}");
        assert!(line.contains(&format!(", pid {} at {}, up ", std::process::id(), r.url)));
        assert!(line.ends_with(", 0 running"), "{line}");

        let r = registered(Some(Duration::from_millis(1200))).await?;
        let line = super::report(&r, probe).await;
        assert_eq!(states(&line)[0], "answering", "{line}");
        assert!(line.starts_with("answering 1."), "{line}");

        let r = registered(None).await?;
        let line = super::report(&r, Duration::from_millis(300)).await;
        assert_eq!(states(&line), ["not", "answering", "(no"], "{line}");
        assert!(
            line.starts_with("not answering (no answer in 300ms), pid "),
            "{line}"
        );

        let r = registered(None).await?;
        let gone = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/", gone.local_addr()?);
        drop(gone);
        let line = super::report(&super::Reg { url, ..r }, probe).await;
        assert!(
            line.starts_with("not answering (not reachable), pid "),
            "{line}"
        );
        Ok(())
    }
}
