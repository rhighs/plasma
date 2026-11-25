//! The `plasma` launcher around the persistent server: it attaches or starts
//! the server detached, and leaving the TUI, however it ends, never stops it.
//! A shell script stands in for `plasma-tui`: it records the handshake and
//! exits when its quit file appears.

#![cfg_attr(not(unix), allow(dead_code))]

#[cfg(unix)]
use std::io::BufRead;
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const FAKE_TUI: &str = "#!/bin/sh\n[ \"$1\" = --version ] && { echo fake-tui; exit 0; }\nIFS= read -r line\nprintf '%s\\n' \"$line\" > \"$TUI_OUT.tmp\"\nmv \"$TUI_OUT.tmp\" \"$TUI_OUT\"\nwhile [ ! -e \"$TUI_QUIT\" ] && [ -d \"${TUI_QUIT%/*}\" ]; do sleep 0.05; done\nexit \"${TUI_CODE:-0}\"\n";

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    tui: PathBuf,
}

/// Killed on drop. `Child` knows when it was reaped, so this never signals a
/// reused pid.
struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The detached server outlives its launcher, so a failing test kills it here.
impl Drop for Env {
    fn drop(&mut self) {
        if let Ok(reg) = self.reg() {
            let _ = Command::new("kill")
                .args(["-KILL", &reg.pid.to_string()])
                .stderr(Stdio::null())
                .status();
        }
    }
}

struct Reg {
    url: String,
    password: String,
    pid: u32,
    json: Value,
}

impl Env {
    fn new() -> R<Self> {
        let tmp = tempfile::tempdir()?;
        let root = std::fs::canonicalize(tmp.path())?;
        let tui = root.join("fake-tui");
        std::fs::write(&tui, FAKE_TUI)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tui, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(Self {
            _tmp: tmp,
            root,
            tui,
        })
    }

    fn data(&self) -> PathBuf {
        self.root.join("home/.local/share/plasma")
    }

    fn registration(&self) -> PathBuf {
        self.data().join("server.toml")
    }

    fn reg(&self) -> R<Reg> {
        let json: Value = toml::from_str(&std::fs::read_to_string(self.registration())?)?;
        Ok(Reg {
            url: json["url"].as_str().ok_or("no url")?.to_owned(),
            password: json["password"].as_str().ok_or("no password")?.to_owned(),
            pid: u32::try_from(json["pid"].as_u64().ok_or("no pid")?)?,
            json,
        })
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.data().join("log/server.log")).unwrap_or_default()
    }

    fn cmd(&self, bin: &Path, cwd: &Path, name: &str, args: &[&str]) -> R<Command> {
        std::fs::create_dir_all(cwd)?;
        let mut c = Command::new(bin);
        c.args(args)
            .current_dir(cwd)
            .env("HOME", self.root.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("PLASMA_MODEL")
            .env_remove("PLASMA_LOG")
            .env_remove("PLASMA_OTLP_LOGS_ENDPOINT")
            .env_remove("PLASMA_OTLP_TRACES_ENDPOINT")
            .env_remove("PLASMA_OTLP_METRICS_ENDPOINT")
            .env("PLASMA_TUI_BIN", &self.tui)
            .env("TUI_OUT", self.root.join(format!("{name}.handshake")))
            .env("TUI_QUIT", self.root.join(format!("{name}.quit")))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(c)
    }

    fn plasma(&self, cwd: &Path, name: &str, args: &[&str]) -> R<Proc> {
        let bin = PathBuf::from(env!("CARGO_BIN_EXE_plasma"));
        Ok(Proc(self.cmd(&bin, cwd, name, args)?.spawn()?))
    }

    fn run(&self, args: &[&str]) -> R<Output> {
        let bin = PathBuf::from(env!("CARGO_BIN_EXE_plasma"));
        Ok(self.cmd(&bin, &self.root, "run", args)?.output()?)
    }

    fn handshake(&self, name: &str) -> R<Value> {
        let p = self.root.join(format!("{name}.handshake"));
        until(|| p.exists())?;
        Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?)
    }

    fn quit(&self, name: &str) -> R {
        Ok(std::fs::write(self.root.join(format!("{name}.quit")), "")?)
    }

    fn launch_and_leave(&self, cwd: &Path, name: &str) -> R<(Value, String)> {
        self.quit(name)?;
        let mut p = self.plasma(cwd, name, &[])?;
        let out = wait(&mut p)?;
        Ok((self.handshake(name)?, out.1))
    }
}

fn until(mut f: impl FnMut() -> bool) -> R {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        if Instant::now() > end {
            return Err("timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn wait(p: &mut Proc) -> R<(Option<i32>, String)> {
    let end = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(s) = p.0.try_wait()? {
            break s;
        }
        if Instant::now() > end {
            return Err("the launcher did not exit".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut err = String::new();
    if let Some(e) = p.0.stderr.as_mut() {
        e.read_to_string(&mut err)?;
    }
    Ok((status.code(), err))
}

fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn signal(sig: &str, pid: u32) -> R {
    Command::new("kill")
        .args([sig, &pid.to_string()])
        .status()?;
    Ok(())
}

fn http(url: &str, password: &str, method: &str, path: &str, body: &str) -> R<(u16, String)> {
    let addr = url.trim_start_matches("http://").trim_end_matches('/');
    let mut s = TcpStream::connect(addr)?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nhost: x\r\nauthorization: {}\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        plasma_protocol::basic_authorization("plasma", password),
        body.len()
    )?;
    let mut out = String::new();
    BufReader::new(s).read_to_string(&mut out)?;
    let status = out
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or("no status")?;
    Ok((status, out))
}

fn answers(r: &Reg) -> bool {
    http(&r.url, &r.password, "GET", "/api/info", "").is_ok_and(|(s, _)| s == 200)
}

struct Provider {
    url: String,
    seen: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    fail: Arc<AtomicBool>,
}

/// An OpenAI-compatible server: one content chunk, then the rest of the
/// stream once the test releases it. Anything but a completion is a 404.
fn provider() -> R<Provider> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let (seen, release) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let fail = Arc::new(AtomicBool::new(false));
    let (s2, r2, f2) = (Arc::clone(&seen), Arc::clone(&release), Arc::clone(&fail));
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (seen, release, fail) = (Arc::clone(&s2), Arc::clone(&r2), Arc::clone(&f2));
            std::thread::spawn(move || {
                let _ = answer(conn, &seen, &release, &fail);
            });
        }
    });
    Ok(Provider {
        url,
        seen,
        release,
        fail,
    })
}

fn answer(mut conn: TcpStream, seen: &AtomicBool, release: &AtomicBool, fail: &AtomicBool) -> R {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let (end, len) = loop {
        let n = conn.read(&mut tmp)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        let t = String::from_utf8_lossy(&buf).into_owned();
        if let Some(end) = t.find("\r\n\r\n") {
            let len = t[..end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            break (end, len);
        }
    };
    while buf.len() < end + 4 + len {
        let n = conn.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    if !head.starts_with("POST") || !head.contains("/chat/completions") {
        conn.write_all(
            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        )?;
        return Ok(());
    }
    if fail.load(Ordering::SeqCst) {
        conn.write_all(b"HTTP/1.1 400 Bad Request\r\ncontent-length: 23\r\nconnection: close\r\n\r\nprovider-error-sentinel")?;
        return Ok(());
    }
    let chunk = |v: Value| format!("data: {v}\n\n");
    conn.write_all(
        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
    )?;
    conn.write_all(
        chunk(serde_json::json!({"choices":[{"index":0,"delta":{"content":"working "}}]}))
            .as_bytes(),
    )?;
    conn.flush()?;
    seen.store(true, Ordering::SeqCst);
    let end = Instant::now() + Duration::from_secs(60);
    while !release.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    for c in [
        serde_json::json!({"choices":[{"index":0,"delta":{"content":"survived"}}]}),
        serde_json::json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
        serde_json::json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}}),
    ] {
        conn.write_all(chunk(c).as_bytes())?;
    }
    conn.write_all(b"data: [DONE]\n\n")?;
    conn.flush()?;
    Ok(())
}

#[test]
fn the_managed_server_takes_over_without_interrupting_the_existing_server() -> R {
    let env = Env::new()?;
    let mut first = env.plasma(&env.root, "first", &["serve"])?;
    until(|| env.reg().is_ok_and(|r| answers(&r)))?;
    let pid = env.reg()?.pid;
    let mut managed = env.plasma(&env.root, "managed", &["serve", "--managed"])?;
    let detached = env.run(&["serve", "--detached"])?;
    assert!(detached.status.success());
    assert!(detached.stderr.is_empty());
    assert_eq!(env.reg()?.pid, pid);
    first.0.kill()?;
    first.0.wait()?;
    until(|| {
        env.reg()
            .is_ok_and(|r| r.pid == managed.0.id() && answers(&r))
    })?;
    managed.0.kill()?;
    managed.0.wait()?;
    Ok(())
}

#[test]
fn the_server_outlives_a_tui_that_crashes() -> R {
    let env = Env::new()?;
    env.quit("a")?;
    let mut p = env.cmd(
        Path::new(env!("CARGO_BIN_EXE_plasma")),
        &env.root.join("w"),
        "a",
        &[],
    )?;
    let mut p = Proc(p.env("TUI_CODE", "3").spawn()?);
    let (code, _) = wait(&mut p)?;
    assert_eq!(code, Some(3));
    let r = env.reg()?;
    assert!(alive(r.pid));
    assert!(answers(&r));
    assert_eq!(r.json["exe"], env!("CARGO_BIN_EXE_plasma"));
    assert!(r.json["started"].as_u64().is_some_and(|t| t > 0));
    Ok(())
}

#[cfg(unix)]
#[test]
fn server_log_and_rotated_log_are_private() -> R {
    use std::os::unix::fs::PermissionsExt;

    let env = Env::new()?;
    let log = env.data().join("log/server.log");
    std::fs::create_dir_all(log.parent().ok_or("missing log directory")?)?;
    let file = std::fs::File::create(&log)?;
    file.set_len((5 << 20) + 1)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
    drop(file);

    env.launch_and_leave(&env.root.join("w"), "a")?;
    assert_eq!(std::fs::metadata(&log)?.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::metadata(log.with_extension("log.1"))?
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn existing_rotated_server_log_is_private_without_rotation() -> R {
    use std::os::unix::fs::PermissionsExt;

    let env = Env::new()?;
    let rotated = env.data().join("log/server.log.1");
    std::fs::create_dir_all(rotated.parent().ok_or("missing log directory")?)?;
    std::fs::write(&rotated, "old log")?;
    std::fs::set_permissions(&rotated, std::fs::Permissions::from_mode(0o644))?;

    env.launch_and_leave(&env.root.join("w"), "a")?;
    assert_eq!(
        std::fs::metadata(&rotated)?.permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(std::fs::read_to_string(&rotated)?, "old log");
    Ok(())
}

/// Runs the launcher with a pseudo-terminal as its stdout. What it writes
/// there arrives on the receiver as it is written.
#[cfg(unix)]
fn on_terminal(env: &Env, name: &str, tui: &Path) -> R<(Proc, std::sync::mpsc::Receiver<Vec<u8>>)> {
    let pty = nix::pty::openpty(None, None)?;
    let mut cmd = env.cmd(
        Path::new(env!("CARGO_BIN_EXE_plasma")),
        &env.root.join("w"),
        name,
        &[],
    )?;
    cmd.env("PLASMA_TUI_BIN", tui)
        .stdout(Stdio::from(pty.slave));
    let launcher = Proc(cmd.spawn()?);
    drop(cmd);
    let mut master = std::fs::File::from(pty.master);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = master.read(&mut buf) {
            if tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    Ok((launcher, rx))
}

/// Everything written until `quiet` passes without more.
#[cfg(unix)]
fn written(rx: &std::sync::mpsc::Receiver<Vec<u8>>, quiet: Duration) -> String {
    let mut out = Vec::new();
    while let Ok(chunk) = rx.recv_timeout(quiet) {
        out.extend(chunk);
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(unix)]
#[test]
fn a_killed_tui_cannot_leave_the_terminal_in_the_alt_screen_with_the_mouse_on() -> R {
    use std::os::unix::fs::PermissionsExt;

    let env = Env::new()?;
    let tui = env.root.join("killable-tui");
    std::fs::write(
        &tui,
        "#!/bin/sh\n[ \"$1\" = --version ] && { echo fake-tui; exit 0; }\necho $$ > \"$TUI_OUT\"\nexec sleep 60\n",
    )?;
    std::fs::set_permissions(&tui, std::fs::Permissions::from_mode(0o755))?;
    let (mut launcher, seen) = on_terminal(&env, "killed", &tui)?;
    let pid = env.root.join("killed.handshake");
    until(|| std::fs::read_to_string(&pid).is_ok_and(|s| s.trim().parse::<u32>().is_ok()))?;
    signal("-KILL", std::fs::read_to_string(&pid)?.trim().parse()?)?;
    wait(&mut launcher)?;
    let out = written(&seen, Duration::from_secs(1));
    for reset in ["\x1b[?1049l", "\x1b[?1000l", "\x1b[?1003l", "\x1b[?25h"] {
        assert!(out.contains(reset), "{out:?}");
    }

    env.quit("clean")?;
    let (mut launcher, seen) = on_terminal(&env, "clean", &env.tui)?;
    wait(&mut launcher)?;
    let out = written(&seen, Duration::from_secs(1));
    assert!(!out.contains("\x1b["), "{out:?}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn the_data_dir_database_and_task_logs_are_private() -> R {
    use std::os::unix::fs::PermissionsExt;

    let mode = |p: &Path| -> R<u32> { Ok(std::fs::metadata(p)?.permissions().mode() & 0o777) };
    let env = Env::new()?;
    std::fs::create_dir_all(env.data())?;
    std::fs::set_permissions(env.data(), std::fs::Permissions::from_mode(0o755))?;
    env.launch_and_leave(&env.root.join("w"), "a")?;
    let r = env.reg()?;
    let (status, body) = http(&r.url, &r.password, "POST", "/api/session", "{}")?;
    assert!(status < 300, "{body}");
    let id = body
        .split("\"id\":\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .ok_or("no session id")?
        .to_owned();
    let (status, body) = http(
        &r.url,
        &r.password,
        "POST",
        &format!("/api/session/{id}/shell"),
        "{\"command\":\"sleep 3\"}",
    )?;
    assert!(status < 300, "{body}");
    let tasks = env.data().join("tasks");
    until(|| std::fs::read_dir(&tasks).is_ok_and(|mut d| d.next().is_some()))?;

    assert_eq!(mode(&env.data())?, 0o700);
    assert_eq!(mode(&env.data().join("kernel.db"))? & 0o077, 0);
    for log in std::fs::read_dir(&tasks)? {
        let log = log?.path();
        assert_eq!(mode(&log)? & 0o077, 0, "{}", log.display());
    }
    Ok(())
}

/// A walk blocks in `open()` on `w/z/.gitignore`, a pipe nobody writes to.
#[cfg(unix)]
#[test]
fn stop_is_not_held_up_by_a_walk_stuck_in_open() -> R {
    let env = Env::new()?;
    env.launch_and_leave(&env.root.join("w"), "a")?;
    let r = env.reg()?;
    let w = env.root.join("w");
    std::fs::create_dir_all(w.join("z"))?;
    assert!(
        Command::new("mkfifo")
            .arg(w.join("z/.gitignore"))
            .status()?
            .success()
    );
    let (url, pw, dir) = (r.url.clone(), r.password.clone(), w.display().to_string());
    std::thread::spawn(move || {
        let path = format!("/api/fs/find?query=a&location[directory]={dir}");
        let _ = http(&url, &pw, "GET", &path, "");
    });
    std::thread::sleep(Duration::from_millis(500));
    let start = Instant::now();
    let out = env.run(&["stop"])?;
    let took = start.elapsed();
    let _ = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(w.join("z/.gitignore"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!alive(r.pid));
    assert!(took < Duration::from_secs(8), "stop took {took:?}");
    Ok(())
}

#[test]
fn stop_ends_the_server_and_a_second_stop_says_so() -> R {
    let env = Env::new()?;
    env.launch_and_leave(&env.root.join("w"), "a")?;
    let r = env.reg()?;
    assert!(alive(r.pid));
    let out = env.run(&["stop"])?;
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("stopped"));
    assert!(!env.registration().exists());
    assert!(!alive(r.pid));
    let out = env.run(&["stop"])?;
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("no server running"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn sighup_and_sigkill_of_the_launcher_leave_the_server_running() -> R {
    let env = Env::new()?;
    let w = env.root.join("w");
    let mut hup = env.plasma(&w, "hup", &[])?;
    env.handshake("hup")?;
    let r = env.reg()?;
    signal("-HUP", hup.0.id())?;
    wait(&mut hup)?;
    assert!(alive(r.pid) && answers(&r));

    let mut kill = env.plasma(&w, "kill", &[])?;
    env.handshake("kill")?;
    assert_eq!(env.reg()?.pid, r.pid);
    kill.0.kill()?;
    kill.0.wait()?;
    std::thread::sleep(Duration::from_millis(500));
    assert!(alive(r.pid) && answers(&r));
    env.quit("kill")?;
    Ok(())
}

#[test]
fn a_running_turn_survives_the_tui_exiting() -> R {
    let env = Env::new()?;
    let fake = provider()?;
    let provider = env.root.join("home/.config/plasma/cells/fake");
    std::fs::create_dir_all(&provider)?;
    std::fs::write(
        provider.join("cell.toml"),
        format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\n\n[[models]]\nid = \"m\"\n",
            fake.url
        ),
    )?;
    std::fs::create_dir_all(env.root.join("home/.plasma"))?;
    std::fs::write(
        env.root.join("home/.plasma/config.toml"),
        "model = \"fake/m\"\n[web.search]\nprovider = \"none\"\n",
    )?;

    let mut tui = Proc(
        env.cmd(
            Path::new(env!("CARGO_BIN_EXE_plasma")),
            &env.root.join("w"),
            "tui",
            &[],
        )?
        .env("PLASMA_LOG", "debug")
        .env("NO_PROXY", "*")
        .env("no_proxy", "*")
        .spawn()?,
    );
    env.handshake("tui")?;
    let r = env.reg()?;
    let (status, body) = http(&r.url, &r.password, "POST", "/api/session", "{}")?;
    assert!(status < 300, "{body}");
    let id = body
        .split("\"id\":\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .ok_or("no session id")?
        .to_owned();
    let (status, body) = http(
        &r.url,
        &r.password,
        "POST",
        &format!("/api/session/{id}/prompt"),
        "{\"text\":\"INCIDENT_PRIVATE_PROMPT\"}",
    )?;
    assert!(status < 300, "{body}");
    until(|| fake.seen.load(Ordering::SeqCst))?;
    assert!(
        http(&r.url, &r.password, "GET", "/api/session/active", "")?
            .1
            .contains(&id)
    );

    #[cfg(unix)]
    assert_live_incident(&env, &r, &id, &mut tui)?;

    env.quit("tui")?;
    assert_eq!(wait(&mut tui)?.0, Some(0));
    std::thread::sleep(Duration::from_millis(500));
    assert!(alive(r.pid) && answers(&r));
    assert!(
        http(&r.url, &r.password, "GET", "/api/session/active", "")?
            .1
            .contains(&id)
    );

    fake.release.store(true, Ordering::SeqCst);
    let path = format!("/api/session/{id}/message");
    until(|| {
        http(&r.url, &r.password, "GET", &path, "").is_ok_and(|(_, b)| b.contains("survived"))
    })?;
    assert_eq!(env.reg()?.pid, r.pid);
    Ok(())
}

#[cfg(unix)]
fn assert_live_incident(env: &Env, reg: &Reg, id: &str, tui: &mut Proc) -> R {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let head = || plasma_store::Reader::open_read_only(&env.data())?.head();
    until(|| env.log().contains("provider.response"))?;
    let before = head()?;
    let log = env.data().join("log/tui.log");
    let fake_log = [vec![b'x'; 20 * 1024], b"\n123 transcript INCIDENT_PRIVATE_LOG\n124 start plasma-tui 0.2.0 session=-\n125 connection Connected\n".to_vec()].concat();
    std::fs::write(&log, &fake_log)?;
    let path = env.root.join("incident.json");
    let dest = path.to_str().ok_or("non-UTF-8 fixture path")?;
    let args = ["incident", id, "--output", dest];
    let out = env.run(&args)?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
    let body = std::fs::read_to_string(&path)?;
    for secret in [
        "INCIDENT_PRIVATE_PROMPT",
        "INCIDENT_PRIVATE_LOG",
        "working ",
        &reg.password,
        &reg.url,
    ] {
        assert!(!body.contains(secret));
    }
    let bundle: Value = serde_json::from_str(&body)?;
    assert_eq!(bundle["store_head"], before);
    assert_eq!(head()?, before);
    assert_eq!(bundle["store"]["session"]["id"], id);
    assert_eq!(bundle["store"]["session"]["status"], "running");
    let turn = &bundle["store"]["session"]["active_turn"];
    assert!(turn["id"].as_str().is_some());
    assert_eq!(turn["recorded_phase"], "provider_in_flight");
    assert_eq!(turn["step"]["number"], 1);
    assert_eq!(
        bundle["store"]["transcript"]["messages"][0]["role"],
        "assistant"
    );
    assert_eq!(bundle["processes"]["server_registration"]["pid"], reg.pid);
    assert_eq!(
        bundle["live"]["client_sse_cursor"],
        "unavailable_not_published"
    );
    assert_eq!(bundle["logs"]["tui"]["scanned_bytes"], 16 * 1024);
    assert_eq!(bundle["logs"]["tui"]["truncated"], true);
    assert_eq!(bundle["logs"]["tui"]["events"][1]["state"], "connected");
    assert!(
        bundle["logs"]["server"]["events"]
            .as_array()
            .is_some_and(|events| {
                events
                    .iter()
                    .any(|event| event["event"] == "provider.response")
            })
    );
    assert_eq!(
        std::fs::metadata(&path)?.permissions().mode() & 0o777,
        0o600
    );
    assert!(!env.run(&args)?.status.success());
    let link = env.root.join("existing-link");
    symlink(&path, &link)?;
    assert!(
        !env.run(&[
            "incident",
            "last",
            "--output",
            link.to_str().ok_or("non-UTF-8 fixture path")?
        ])?
        .status
        .success()
    );
    assert_eq!(std::fs::read_to_string(&path)?, body);
    assert_eq!(std::fs::read(log)?, fake_log);
    assert_eq!(head()?, before);
    assert_eq!(env.reg()?.pid, reg.pid);
    assert!(tui.0.try_wait()?.is_none());
    Ok(())
}

#[test]
fn simultaneous_launches_start_one_server() -> R {
    let env = Env::new()?;
    let bin = Path::new(env!("CARGO_BIN_EXE_plasma"));
    let w = env.root.join("w");
    let names = ["a", "b", "c", "d"];
    for n in names {
        env.quit(n)?;
    }
    let mut procs = names
        .iter()
        .map(|n| {
            Ok(Proc(
                env.cmd(bin, &w, n, &[])?
                    .env("PLASMA_LOG", "info")
                    .spawn()?,
            ))
        })
        .collect::<R<Vec<_>>>()?;
    for p in &mut procs {
        let (code, err) = wait(p)?;
        assert_eq!(code, Some(0), "{err}");
    }
    let urls: Vec<Value> = names
        .iter()
        .map(|n| env.handshake(n).map(|h| h["endpoint"]["url"].clone()))
        .collect::<R<_>>()?;
    assert!(urls.windows(2).all(|u| u[0] == u[1]), "{urls:?}");
    let r = env.reg()?;
    assert!(answers(&r));
    let log = env.log();
    let starts = log
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| record["data"]["event"] == "server.start")
        .count();
    assert_eq!(starts, 1, "{log}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn login_stores_a_provider_key_through_the_server_and_logout_removes_it() -> R {
    let env = Env::new()?;
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_plasma"));
    let mut c = env.cmd(&bin, &env.root, "login", &["login", "gemini"])?;
    let mut p = c.stdin(Stdio::piped()).spawn()?;
    p.stdin.take().ok_or("stdin")?.write_all(b"sk-gem\n")?;
    let out = p.wait_with_output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let key = env.data().join("credentials/gemini");
    assert_eq!(std::fs::read_to_string(&key)?, "sk-gem");
    let out = env.run(&["login", "nope"])?;
    assert!(!out.status.success());
    assert!(env.run(&["logout", "gemini"])?.status.success());
    assert!(!key.exists());
    env.run(&["stop"])?;
    Ok(())
}

#[test]
fn plasma_and_claude_skill_folders_load_without_approval_and_a_bundle_adds_its_commands() -> R {
    let env = Env::new()?;
    let work = env.root.join("w");
    for (file, text) in [
        ("home/.plasma/skills/hello/SKILL.md", "Say hi."),
        ("home/.plasma/skills/kit/SKILL.md", "Kit."),
        ("home/.plasma/skills/kit/commands/go.md", "Go."),
        ("home/.claude/skills/apte/SKILL.md", "Write plainly."),
        ("w/.plasma/skills/ship/SKILL.md", "Ship it."),
        (
            "w/.claude/skills/draft/SKILL.md",
            "---\nuser-invocable: false\n---\nDraft it.",
        ),
    ] {
        let file = env.root.join(file);
        std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;
        std::fs::write(file, text)?;
    }

    env.launch_and_leave(&work, "a")?;
    let r = env.reg()?;
    let (status, raw) = http(&r.url, &r.password, "GET", "/api/command", "")?;
    assert_eq!(status, 200, "{raw}");
    let (_, body) = raw.split_once("\r\n\r\n").ok_or("no response body")?;
    let json: Value = serde_json::from_str(body)?;
    let data = json["data"].as_array().ok_or("no command list")?;
    let names: Vec<_> = data.iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(
        names,
        [
            "review", "init", "hello", "kit", "apte", "ship", "kit:go", "go"
        ]
    );

    let (status, _) = http(
        &r.url,
        &r.password,
        "POST",
        "/api/skill/settings",
        r#"{"model":false}"#,
    )?;
    assert_eq!(status, 200);
    let cfg = std::fs::read_to_string(env.root.join("home/.plasma/config.toml"))?;
    assert!(cfg.contains("[skills]\nmodel = false\n"), "{cfg}");
    env.run(&["stop"])?;
    Ok(())
}

#[test]
fn diagnostics_are_opt_in_structured_and_do_not_include_content() -> R {
    for level in [None, Some("info"), Some("debug")] {
        let env = Env::new()?;
        let fake = provider()?;
        fake.release.store(true, Ordering::SeqCst);
        let provider = env.root.join("home/.config/plasma/cells/fake");
        std::fs::create_dir_all(&provider)?;
        std::fs::write(
            provider.join("cell.toml"),
            format!(
                "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\nauth = {{ env = \"FAKE_DIAGNOSTIC_KEY\" }}\n\n[[models]]\nid = \"m\"\n",
                fake.url
            ),
        )?;
        std::fs::create_dir_all(env.root.join("home/.plasma"))?;
        std::fs::write(
            env.root.join("home/.plasma/config.toml"),
            "model = \"fake/m\"\n",
        )?;
        env.quit("diag")?;
        let mut cmd = env.cmd(
            Path::new(env!("CARGO_BIN_EXE_plasma")),
            &env.root,
            "diag",
            &[],
        )?;
        cmd.env("FAKE_DIAGNOSTIC_KEY", "secret-key-sentinel");
        if let Some(level) = level {
            cmd.env("PLASMA_LOG", level);
        }
        let mut p = Proc(cmd.spawn()?);
        wait(&mut p)?;
        let r = env.reg()?;
        let (status, body) = http(&r.url, &r.password, "POST", "/api/session", "{}")?;
        assert!(status < 300, "{body}");
        let id = body
            .split("\"id\":\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .ok_or("no session id")?;
        let (status, _) = http(
            &r.url,
            &r.password,
            "POST",
            &format!("/api/session/{id}/prompt"),
            r#"{"text":"private-prompt-sentinel"}"#,
        )?;
        assert!(status < 300);
        until(|| {
            http(
                &r.url,
                &r.password,
                "GET",
                &format!("/api/session/{id}/message"),
                "",
            )
            .is_ok_and(|(_, b)| b.contains("survived"))
        })?;
        if level.is_some() {
            until(|| env.log().contains("turn.finish"))?;
        }
        let text = env.log();
        assert!(!text.contains("private-prompt-sentinel"));
        assert!(!text.contains("secret-key-sentinel"));
        assert!(!text.contains(&r.password));
        assert!(!text.contains("survived"));
        assert!(!text.contains(&fake.url));
        let records: Vec<Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v.get("data").is_some())
            .collect();
        assert_eq!(
            records.iter().any(|v| v["data"]["event"] == "server.start"),
            level.is_some()
        );
        assert_eq!(
            records.iter().any(|v| v["data"]["event"] == "turn.finish"),
            level.is_some()
        );
        for event in [
            "request.finish",
            "step.start",
            "step.finish",
            "provider.request",
            "provider.response",
            "provider.stream_finished",
        ] {
            assert_eq!(
                records.iter().any(|v| v["data"]["event"] == event),
                level == Some("debug"),
                "{event}: {text}"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(env.data().join("log/server.log"))?
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
    Ok(())
}

#[test]
fn tui_exit_leaves_the_server_and_a_second_launch_reuses_it() -> R {
    let env = Env::new()?;
    let w = env.root.join("w");
    env.launch_and_leave(&w, "first")?;
    let first = env.reg()?;
    assert!(alive(first.pid) && answers(&first));
    env.launch_and_leave(&w, "second")?;
    let second = env.reg()?;
    assert_eq!(second.pid, first.pid);
    assert_eq!(second.json["started"], first.json["started"]);
    assert!(alive(second.pid) && answers(&second));
    Ok(())
}

#[test]
fn the_tui_is_told_to_follow_the_registration_of_a_restarted_server() -> R {
    let env = Env::new()?;
    let (h, _) = env.launch_and_leave(&env.root.join("w"), "tui")?;
    assert_eq!(
        h["registrationFile"].as_str().map(PathBuf::from),
        Some(env.registration())
    );
    Ok(())
}

/// A stopped server leaves the TUI on `reconnecting` only until the launcher
/// starts a detached replacement, whose registration the TUI follows.
#[test]
fn a_gone_server_is_replaced_while_the_tui_runs() -> R {
    let env = Env::new()?;
    let w = env.root.join("w");
    let mut p = env.plasma(&w, "tui", &[])?;
    env.handshake("tui")?;
    let first = env.reg()?;
    assert!(alive(first.pid) && answers(&first));

    let out = env.run(&["stop"])?;
    assert!(out.status.success());
    assert!(!env.registration().exists(), "the server is gone");
    assert!(!alive(first.pid));

    let end = Instant::now() + Duration::from_secs(30);
    let second = loop {
        match env.reg().ok().filter(|r| r.pid != first.pid && answers(r)) {
            Some(r) => break r,
            None if Instant::now() > end => return Err("no replacement server started".into()),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert!(env.registration().exists(), "the TUI can follow the file");

    env.quit("tui")?;
    wait(&mut p)?;
    assert!(
        alive(second.pid) && answers(&second),
        "the TUI exit leaves it"
    );
    Ok(())
}

/// A stopping server removes its registration before it lets go of the store.
/// A server started in between exits with nothing to serve, and the launcher
/// has to start another once the store is free.
#[test]
fn a_launch_during_a_shutdown_ends_with_a_live_server() -> R {
    let env = Env::new()?;
    std::fs::create_dir_all(env.data())?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(env.data().join("kernel.lock"))?;
    lock.lock()?;
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(3500));
        drop(lock);
    });
    let (handshake, err) = env.launch_and_leave(&env.root.join("w"), "a")?;
    release.join().map_err(|_| "the lock holder panicked")?;
    assert!(!err.contains("did not start"), "{err}");
    let r = env.reg()?;
    assert!(alive(r.pid) && answers(&r));
    assert_eq!(handshake["endpoint"]["url"], r.url);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_lone_copy_of_plasma_names_the_installed_tui_it_cannot_find() -> R {
    let env = Env::new()?;
    let lone = env.root.join("lone/plasma");
    std::fs::create_dir_all(lone.parent().ok_or("no parent")?)?;
    std::fs::copy(env!("CARGO_BIN_EXE_plasma"), &lone)?;
    let home = env.root.join("home");
    let installed = home.join(".local/share/plasma/bin/plasma-tui");
    let run = |home: &Path| -> R<String> {
        let out = Command::new(&lone)
            .current_dir(&env.root)
            .env_clear()
            .env("HOME", home)
            .output()?;
        assert!(!out.status.success());
        Ok(String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let err = run(&home)?;
    assert!(err.contains("plasma-tui not found next to"), "{err}");
    assert!(!err.contains("an installed one"), "{err}");
    std::fs::create_dir_all(installed.parent().ok_or("no parent")?)?;
    std::fs::write(&installed, "")?;
    let err = run(&home)?;
    assert!(
        err.contains(&format!("an installed one is at {}", installed.display())),
        "{err}"
    );
    assert!(!env.registration().exists(), "no server was started");
    Ok(())
}

#[test]
fn force_stop_refuses_a_pid_reused_after_the_registration() -> R {
    let env = Env::new()?;
    let mut other = Proc(Command::new("sleep").arg("30").spawn()?);
    std::fs::create_dir_all(env.data())?;
    std::fs::write(
        env.registration(),
        format!(
            "url='http://127.0.0.1:1/'\npassword='synthetic'\npid={}\nstarted=1\n",
            other.0.id()
        ),
    )?;
    let out = env.run(&["stop", "--force"])?;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not killing it"));
    assert!(other.0.try_wait()?.is_none());
    std::fs::remove_file(env.registration())?;
    Ok(())
}

#[test]
fn force_stop_refuses_a_recent_process_of_another_program() -> R {
    let env = Env::new()?;
    let mut other = Proc(Command::new("sleep").arg("30").spawn()?);
    std::fs::create_dir_all(env.data())?;
    std::fs::write(
        env.registration(),
        format!(
            "url='http://127.0.0.1:1/'\npassword='synthetic'\npid={}\nstarted={}\nexe='/opt/plasma/bin/plasma'\n",
            other.0.id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis()
        ),
    )?;
    let out = env.run(&["stop", "--force"])?;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not killing it"));
    assert!(other.0.try_wait()?.is_none());
    std::fs::remove_file(env.registration())?;
    Ok(())
}

#[test]
fn stop_reaps_the_server_while_the_launcher_is_alive() -> R {
    for args in [&["stop"][..], &["stop", "--force"][..]] {
        let env = Env::new()?;
        let mut launcher = env.plasma(&env.root.join("w"), "tui", &[])?;
        env.handshake("tui")?;
        let r = env.reg()?;
        let out = env.run(args)?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!alive(r.pid));
        assert!(!env.registration().exists());
        assert!(launcher.0.try_wait()?.is_none());
        env.quit("tui")?;
        assert_eq!(wait(&mut launcher)?.0, Some(0));
    }
    Ok(())
}

#[cfg(unix)]
fn collect(mut conn: TcpStream) -> R<(String, Value)> {
    conn.set_nonblocking(false)?;
    conn.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(&mut conn);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line
        .trim_end()
        .strip_prefix("POST ")
        .and_then(|s| s.strip_suffix(" HTTP/1.1"))
        .ok_or("unexpected collector request")?
        .to_owned();
    let mut len = 0;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = n.trim().parse()?;
        }
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}")?;
    Ok((path, serde_json::from_slice(&body)?))
}

#[cfg(unix)]
#[test]
fn otlp_exports_safe_lifecycle_to_loopback_collector() -> R {
    let env = Env::new()?;
    let fake = provider()?;
    // Startup discovers models for installed providers. Keep every discovery local.
    let providers = env.root.join("home/.config/plasma/cells");
    for builtin in plasma_provider::builtins() {
        let path = providers.join(builtin.name);
        std::fs::create_dir_all(&path)?;
        std::fs::write(
            path.join("cell.toml"),
            format!(
                "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\n",
                fake.url,
            ),
        )?;
    }
    let provider = env.root.join("home/.config/plasma/cells/fake");
    std::fs::create_dir_all(&provider)?;
    std::fs::write(
        provider.join("cell.toml"),
        format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\nauth = {{ env = \"FAKE_DIAGNOSTIC_KEY\" }}\n\n[[models]]\nid = \"m\"\n",
            fake.url
        ),
    )?;
    std::fs::create_dir_all(env.root.join("home/.plasma"))?;
    std::fs::write(
        env.root.join("home/.plasma/config.toml"),
        "model = \"fake/m\"\n[web.search]\nprovider = \"none\"\n",
    )?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (tx, rx) = std::sync::mpsc::channel();
    let (_lifetime, mut stop) = tokio::sync::oneshot::channel::<()>();
    listener.set_nonblocking(true)?;
    std::thread::spawn(move || {
        while matches!(
            stop.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ) {
            match listener.accept() {
                Ok((conn, _)) => {
                    if tx.send(collect(conn).map_err(|e| e.to_string())).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    let mut cmd = env.cmd(
        Path::new(env!("CARGO_BIN_EXE_plasma")),
        &env.root,
        "otel",
        &["serve"],
    )?;
    let mut child = Proc(
        cmd.env("PLASMA_OTLP_LOGS_ENDPOINT", format!("{endpoint}/v1/logs"))
            .env(
                "PLASMA_OTLP_TRACES_ENDPOINT",
                format!("{endpoint}/v1/traces"),
            )
            .env(
                "PLASMA_OTLP_METRICS_ENDPOINT",
                format!("{endpoint}/v1/metrics"),
            )
            .env("FAKE_DIAGNOSTIC_KEY", "secret-key-sentinel")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .spawn()?,
    );
    until(|| env.reg().is_ok_and(|r| answers(&r)))?;
    let r = env.reg()?;
    let mut records = Vec::<Value>::new();
    let mut traces = Vec::<Value>::new();
    let mut metrics = Vec::<Value>::new();
    let mut ingest = |(path, body): (String, Value), records: &mut Vec<Value>| -> R {
        match path.as_str() {
            "/v1/logs" => {
                let scope = &body["resourceLogs"][0]["scopeLogs"][0];
                assert_eq!(scope["scope"]["name"], "plasma.diagnostics");
                records.extend(
                    scope["logRecords"]
                        .as_array()
                        .ok_or("no logRecords")?
                        .iter()
                        .cloned(),
                );
            }
            "/v1/traces" => traces.push(body),
            "/v1/metrics" => metrics.push(body),
            _ => return Err(format!("unexpected collector path: {path}").into()),
        }
        Ok(())
    };
    let mut receive = |event: &str, attr: Option<(&str, &str)>| -> R<Value> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(row) = records.iter().find(|row| {
                row["body"]["stringValue"] == event
                    && attr.is_none_or(|(key, value)| {
                        row["attributes"].as_array().is_some_and(|attrs| {
                            attrs.iter().any(|a| {
                                a["key"] == key
                                    && (a["value"]["stringValue"] == value
                                        || a["value"]["intValue"] == value)
                            })
                        })
                    })
            }) {
                return Ok(row.clone());
            }
            ingest(
                rx.recv_timeout(end.saturating_duration_since(Instant::now()))
                    .map_err(|e| format!("waiting for {event} {attr:?}: {e}"))??,
                &mut records,
            )?;
        }
    };
    receive("server.start", None)?;
    assert_eq!(http(&r.url, "wrong", "GET", "/api/session", "")?.0, 401);
    assert_eq!(
        http(&r.url, &r.password, "GET", "/fixture-not-found", "")?.0,
        404
    );
    assert_eq!(
        http(&r.url, &r.password, "POST", "/api/session", "{")?.0,
        400
    );
    for status in ["401", "404", "400"] {
        receive("request.finish", Some(("status", status)))?;
    }
    let prompt = || -> R<String> {
        let (status, body) = http(&r.url, &r.password, "POST", "/api/session", "{}")?;
        assert!(status < 300, "{body}");
        let id = body
            .split("\"id\":\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .ok_or("no session id")?;
        let (status, body) = http(
            &r.url,
            &r.password,
            "POST",
            &format!("/api/session/{id}/prompt"),
            r#"{"text":"private-prompt-sentinel"}"#,
        )?;
        assert!(status < 300, "{body}");
        Ok(id.to_owned())
    };
    let id = prompt()?;
    receive("request.finish", Some(("operation", "session.prompt")))?;
    // Interrupt once the local stream has stalled after sending its first chunk.
    until(|| fake.seen.load(Ordering::SeqCst))?;
    let (status, body) = http(
        &r.url,
        &r.password,
        "POST",
        &format!("/api/session/{id}/interrupt"),
        "{}",
    )?;
    assert!(status < 300, "{body}");
    receive("step.finish", Some(("outcome", "cancelled")))?;
    receive("turn.finish", Some(("reason", "interrupted")))?;
    fake.release.store(true, Ordering::SeqCst);
    prompt()?;
    let finished = receive("turn.finish", Some(("reason", "stop")))?;
    let turn = finished["attributes"]
        .as_array()
        .ok_or("missing attributes")?
        .iter()
        .find(|a| a["key"] == "turn_id")
        .and_then(|a| a["value"]["stringValue"].as_str())
        .ok_or("missing turn id")?;
    receive("step.finish", Some(("turn_id", turn)))?;
    receive("provider.stream_finished", None)?;
    fake.fail.store(true, Ordering::SeqCst);
    prompt()?;
    receive("provider.http_error", Some(("status", "400")))?;
    receive("turn.finish", Some(("reason", "failed")))?;
    signal("-TERM", child.0.id())?;
    assert_eq!(wait(&mut child)?.0, Some(0));
    receive("server.stop", None)?;
    for batch in rx.try_iter() {
        ingest(batch?, &mut records)?;
    }
    let spans = traces
        .iter()
        .filter_map(|batch| batch["resourceSpans"][0]["scopeSpans"][0]["spans"].as_array())
        .flatten()
        .collect::<Vec<_>>();
    assert!(spans.iter().any(|span| span["name"] == "plasma.turn"));
    assert!(spans.iter().any(|span| span["name"] == "plasma.step"
        && spans.iter().any(|parent| {
            parent["name"] == "plasma.turn"
                && parent["spanId"] == span["parentSpanId"]
                && parent["traceId"] == span["traceId"]
        })));
    for outcome in ["cancelled", "completed", "failed"] {
        assert!(
            spans
                .iter()
                .any(|span| span["name"] == "plasma.provider.attempt"
                    && span["attributes"]
                        .as_array()
                        .is_some_and(|attrs| attrs.iter().any(|attr| {
                            attr["key"] == "outcome" && attr["value"]["stringValue"] == outcome
                        }))
                    && spans.iter().any(|parent| parent["name"] == "plasma.turn"
                        && parent["spanId"] == span["parentSpanId"]
                        && parent["traceId"] == span["traceId"])),
            "missing attempt: {outcome}"
        );
    }
    assert!(metrics.iter().any(|batch| {
        batch["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .is_some_and(|points| !points.is_empty())
    }));
    let exported = serde_json::to_string(&(records, traces, metrics))?;
    for private in [
        "secret-key-sentinel",
        "private-prompt-sentinel",
        "survived",
        "provider-error-sentinel",
        &r.password,
        &endpoint,
        &fake.url,
        &id,
    ] {
        assert!(
            !exported.contains(private),
            "collector received private data"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn concurrent_shells_start_under_a_low_inherited_descriptor_limit() -> R {
    let env = Env::new()?;
    let bin = env!("CARGO_BIN_EXE_plasma");
    let _server = Proc(
        env.cmd(
            Path::new("sh"),
            &env.root.join("w"),
            "serve",
            &["-c", "ulimit -Sn 64 && exec \"$0\" serve --port 0", bin],
        )?
        .spawn()?,
    );
    until(|| env.registration().exists())?;
    let r = env.reg()?;
    until(|| answers(&r))?;
    let mut ids = Vec::new();
    for _ in 0..30 {
        let (status, body) = http(&r.url, &r.password, "POST", "/api/session", "{}")?;
        assert!(status < 300, "{body}");
        let id = body
            .split("\"id\":\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .ok_or("no session id")?
            .to_owned();
        ids.push(id);
    }
    let shells: Vec<_> = ids
        .iter()
        .map(|id| {
            let (url, password) = (r.url.clone(), r.password.clone());
            let path = format!("/api/session/{id}/shell");
            std::thread::spawn(move || {
                http(&url, &password, "POST", &path, "{\"command\":\"sleep 3\"}")
                    .map(|(s, _)| s)
                    .map_err(|e| e.to_string())
            })
        })
        .collect();
    for s in shells {
        assert!(s.join().map_err(|_| "shell request panicked")?? < 300);
    }
    // An operator shell runs as a background task now; its completion shows
    // on the session's task list.
    for id in ids {
        let path = format!("/api/session/{id}/task");
        let mut body = String::new();
        until(|| {
            body =
                http(&r.url, &r.password, "GET", &path, "").map_or_else(|_| String::new(), |r| r.1);
            body.contains("\"status\":\"completed\"")
        })?;
        assert!(body.contains("exit 0"), "{body}");
    }
    Ok(())
}

/// A streamable-HTTP MCP server that opens a session and then never answers
/// the DELETE that closes it.
fn mcp_without_delete(opened: Arc<AtomicUsize>) -> R<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let opened = Arc::clone(&opened);
            std::thread::spawn(move || {
                let _ = mcp_conn(conn, &opened);
            });
        }
    });
    Ok(url)
}

fn mcp_conn(mut conn: TcpStream, opened: &AtomicUsize) -> R {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let (end, len) = loop {
            if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0usize);
                break (end + 4, len);
            }
            let n = conn.read(&mut tmp)?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&tmp[..n]);
        };
        while buf.len() < end + len {
            let n = conn.read(&mut tmp)?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
        let body: Value = serde_json::from_slice(&buf[end..end + len]).unwrap_or(Value::Null);
        buf.drain(..end + len);
        if head.starts_with("DELETE") || head.starts_with("GET") {
            std::thread::sleep(Duration::from_secs(120));
            return Ok(());
        }
        let Some(id) = body.get("id") else {
            conn.write_all(b"HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n")?;
            continue;
        };
        if body["method"] == "initialize" {
            opened.fetch_add(1, Ordering::SeqCst);
        }
        let res = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-06-18",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "fake", "version": "1" },
                "tools": []
            }
        })
        .to_string();
        write!(
            conn,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nmcp-session-id: s\r\ncontent-length: {}\r\n\r\n{res}",
            res.len()
        )?;
    }
}

#[cfg(unix)]
#[test]
fn stop_is_not_held_up_by_mcp_servers_that_never_close_their_session() -> R {
    let env = Env::new()?;
    let opened = Arc::new(AtomicUsize::new(0));
    let mut cfg = String::new();
    for i in 0..5 {
        cfg += &format!(
            "[mcp.s{i}]\nurl = \"{}\"\n",
            mcp_without_delete(Arc::clone(&opened))?
        );
    }
    std::fs::create_dir_all(env.root.join("home/.plasma"))?;
    std::fs::write(env.root.join("home/.plasma/config.toml"), cfg)?;
    env.launch_and_leave(&env.root.join("w"), "a")?;
    let r = env.reg()?;
    until(|| opened.load(Ordering::SeqCst) >= 5)?;
    let start = Instant::now();
    let out = env.run(&["stop"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        start.elapsed() < Duration::from_secs(7),
        "stop took {:?}",
        start.elapsed()
    );
    assert!(!alive(r.pid));
    Ok(())
}

#[cfg(unix)]
#[test]
fn the_registration_stays_until_a_stopping_server_has_exited() -> R {
    let env = Env::new()?;
    let opened = Arc::new(AtomicUsize::new(0));
    std::fs::create_dir_all(env.root.join("home/.plasma"))?;
    std::fs::write(
        env.root.join("home/.plasma/config.toml"),
        format!(
            "[mcp.s]\nurl = \"{}\"\n",
            mcp_without_delete(Arc::clone(&opened))?
        ),
    )?;
    env.launch_and_leave(&env.root.join("w"), "a")?;
    let r = env.reg()?;
    until(|| opened.load(Ordering::SeqCst) >= 1)?;
    signal("-TERM", r.pid)?;
    std::thread::sleep(Duration::from_millis(1000));
    assert!(alive(r.pid), "the server did not wait for its MCP session");
    assert!(env.registration().exists(), "the registration went early");
    let out = env.run(&["stop", "--force"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!alive(r.pid));
    Ok(())
}

#[cfg(unix)]
#[test]
fn stop_finds_a_server_whose_registration_is_gone_by_the_store_lock() -> R {
    for args in [&["stop"][..], &["stop", "--force"][..]] {
        let env = Env::new()?;
        env.launch_and_leave(&env.root.join("w"), "a")?;
        let r = env.reg()?;
        std::fs::remove_file(env.registration())?;
        let out = env.run(args)?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("registration was gone"),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        until(|| !alive(r.pid))?;
        let out = env.run(&["stop"])?;
        assert!(String::from_utf8_lossy(&out.stdout).contains("no server running"));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn the_server_log_says_why_and_when_the_server_stopped() -> R {
    let env = Env::new()?;
    env.launch_and_leave(&env.root.join("w"), "a")?;
    let r = env.reg()?;
    assert!(env.log().contains(&format!("server pid {} serving", r.pid)));
    let out = env.run(&["stop"])?;
    assert!(out.status.success());
    let log = env.log();
    assert!(
        log.contains(&format!("server pid {} stopping on SIGTERM", r.pid)),
        "{log}"
    );
    assert!(
        log.contains(&format!("server pid {} stopped", r.pid)),
        "{log}"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_low_disk_reaches_the_event_stream_of_the_real_server() -> R {
    let env = Env::new()?;
    let fake = env.root.join("fake.json");
    std::fs::write(
        &fake,
        r#"{"disk":{"free":1048576,"total":107374182400,"place":"/vol"}}"#,
    )?;
    env.quit("a")?;
    let mut c = env.cmd(
        Path::new(env!("CARGO_BIN_EXE_plasma")),
        &env.root.join("w"),
        "a",
        &[],
    )?;
    let mut p = Proc(
        c.env("PLASMA_TEST_RESOURCES_FILE", &fake)
            .env("PLASMA_TEST_RESOURCES_INTERVAL_MS", "100")
            .spawn()?,
    );
    wait(&mut p)?;
    let r = env.reg()?;
    let addr = r.url.trim_start_matches("http://").trim_end_matches('/');
    let mut s = TcpStream::connect(addr)?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        s,
        "GET /api/event HTTP/1.1\r\nhost: x\r\nauthorization: {}\r\n\r\n",
        plasma_protocol::basic_authorization("plasma", &r.password)
    )?;
    let mut seen = String::new();
    let mut buf = [0u8; 4096];
    while !seen.contains("disk low: 1 MiB free") {
        let n = s.read(&mut buf)?;
        if n == 0 {
            return Err(format!("the stream ended: {seen}").into());
        }
        seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(seen.contains("server.resources"), "{seen}");
    Ok(())
}
