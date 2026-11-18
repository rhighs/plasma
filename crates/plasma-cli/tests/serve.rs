//! The `plasma` launcher around the persistent server: it attaches or starts
//! the server detached, and leaving the TUI, however it ends, never stops it.
//! A shell script stands in for `plasma-tui`: it records the handshake and
//! exits when its quit file appears.

use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    let (s2, r2) = (Arc::clone(&seen), Arc::clone(&release));
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (seen, release) = (Arc::clone(&s2), Arc::clone(&r2));
            std::thread::spawn(move || {
                let _ = answer(conn, &seen, &release);
            });
        }
    });
    Ok(Provider { url, seen, release })
}

fn answer(mut conn: TcpStream, seen: &AtomicBool, release: &AtomicBool) -> R {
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
    let cell = env.root.join("home/.config/plasma/cells/fake");
    std::fs::create_dir_all(&cell)?;
    std::fs::write(
        cell.join("cell.toml"),
        format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\n\n[[models]]\nid = \"m\"\n",
            fake.url
        ),
    )?;
    std::fs::create_dir_all(env.root.join("home/.plasma"))?;
    std::fs::write(
        env.root.join("home/.plasma/config.toml"),
        "model = \"fake/m\"\n",
    )?;

    let mut tui = env.plasma(&env.root.join("w"), "tui", &[])?;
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
        "{\"text\":\"go\"}",
    )?;
    assert!(status < 300, "{body}");
    until(|| fake.seen.load(Ordering::SeqCst))?;
    assert!(
        http(&r.url, &r.password, "GET", "/api/session/active", "")?
            .1
            .contains(&id)
    );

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

#[test]
fn simultaneous_launches_start_one_server() -> R {
    let env = Env::new()?;
    let w = env.root.join("w");
    let names = ["a", "b", "c", "d"];
    for n in names {
        env.quit(n)?;
    }
    let mut procs = names
        .iter()
        .map(|n| env.plasma(&w, n, &[]))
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
    assert_eq!(env.log().matches("{\"url\":").count(), 1, "{}", env.log());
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
fn skill_approval_is_local_and_enables_project_commands() -> R {
    let env = Env::new()?;
    let work = env.root.join("w");
    for (folder, text) in [
        (env.root.join("home/.plasma/skills/hello"), "Say hi."),
        (work.join(".plasma/skills/ship"), "Ship it."),
        (work.join(".plasma/skills/draft"), "Draft it."),
    ] {
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join("SKILL.md"), text)?;
    }
    let bin = Path::new(env!("CARGO_BIN_EXE_plasma"));
    let approve = |name| -> R<Output> {
        Ok(env
            .cmd(bin, &work, "approve", &["skill", "approve", name])?
            .output()?)
    };
    assert!(!approve("missing")?.status.success());
    let out = approve("ship")?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!env.registration().exists());

    env.launch_and_leave(&work, "a")?;
    let r = env.reg()?;
    let (status, raw) = http(&r.url, &r.password, "GET", "/api/command", "")?;
    assert_eq!(status, 200, "{raw}");
    let (_, body) = raw.split_once("\r\n\r\n").ok_or("no response body")?;
    let json: Value = serde_json::from_str(body)?;
    let data = json["data"].as_array().ok_or("no command list")?;
    let names: Vec<_> = data.iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(names, ["review", "init", "hello", "ship"]);

    let (status, _) = http(
        &r.url,
        &r.password,
        "POST",
        "/api/skill/settings",
        r#"{"model":true}"#,
    )?;
    assert_eq!(status, 200);
    let cfg = std::fs::read_to_string(env.root.join("home/.plasma/config.toml"))?;
    assert!(cfg.contains("[skills]\nmodel = true\n"), "{cfg}");
    env.run(&["stop"])?;
    Ok(())
}

#[test]
fn diagnostics_are_opt_in_structured_and_do_not_include_content() -> R {
    for level in [None, Some("info"), Some("debug")] {
        let env = Env::new()?;
        let fake = provider()?;
        fake.release.store(true, Ordering::SeqCst);
        let cell = env.root.join("home/.config/plasma/cells/fake");
        std::fs::create_dir_all(&cell)?;
        std::fs::write(
            cell.join("cell.toml"),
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
                http(&url, &password, "POST", &path, "{\"command\":\"sleep 2\"}")
                    .map(|(s, _)| s)
                    .map_err(|e| e.to_string())
            })
        })
        .collect();
    for s in shells {
        assert!(s.join().map_err(|_| "shell request panicked")?? < 300);
    }
    for id in ids {
        let path = format!("/api/session/{id}/message");
        let mut body = String::new();
        until(|| {
            body =
                http(&r.url, &r.password, "GET", &path, "").map_or_else(|_| String::new(), |r| r.1);
            body.contains("Exit code") || body.contains("cannot start")
        })?;
        assert!(body.contains("Exit code: 0"), "{body}");
    }
    Ok(())
}
