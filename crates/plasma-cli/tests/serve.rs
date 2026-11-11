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
        let mut p = Proc(self.cmd(&bin, &self.root, "run", args)?.spawn()?);
        let end = Instant::now() + Duration::from_secs(60);
        while p.0.try_wait()?.is_none() {
            if Instant::now() > end {
                return Err(format!("plasma {args:?} did not exit").into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let Proc(child) = &mut p;
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        if let Some(o) = child.stdout.as_mut() {
            o.read_to_end(&mut stdout)?;
        }
        if let Some(e) = child.stderr.as_mut() {
            e.read_to_end(&mut stderr)?;
        }
        Ok(Output {
            status: child.wait()?,
            stdout,
            stderr,
        })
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

fn exited(p: &mut Proc) -> bool {
    matches!(p.0.try_wait(), Ok(Some(_)))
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

#[test]
fn a_second_launch_attaches_to_the_same_server() -> R {
    let env = Env::new()?;
    let (one, two) = (env.root.join("one"), env.root.join("two"));
    let (h1, _) = env.launch_and_leave(&one, "first")?;
    let pid = env.reg()?.pid;
    let (h2, _) = env.launch_and_leave(&two, "second")?;
    assert_eq!(h1["endpoint"]["url"], h2["endpoint"]["url"]);
    assert_eq!(h1["args"]["directory"], one.to_string_lossy().as_ref());
    assert_eq!(h2["args"]["directory"], two.to_string_lossy().as_ref());
    assert_eq!(env.reg()?.pid, pid);
    assert_eq!(
        env.log().lines().filter(|l| l.starts_with('{')).count(),
        1,
        "{}",
        env.log()
    );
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

#[test]
fn doctor_reports_the_server() -> R {
    let env = Env::new()?;
    let out = env.run(&["doctor"])?;
    assert!(String::from_utf8_lossy(&out.stdout).contains("not running"));
    env.launch_and_leave(&env.root.join("w"), "a")?;
    let out = env.run(&["doctor"])?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let pid = env.reg()?.pid;
    assert!(text.contains(&format!("pid {pid}")), "{text}");
    assert!(text.contains("0 running"), "{text}");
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
fn a_launcher_newer_than_the_server_says_so() -> R {
    let env = Env::new()?;
    let w = env.root.join("w");
    let (_, err) = env.launch_and_leave(&w, "first")?;
    assert!(!err.contains("older than this binary"), "{err}");
    let newer = env.root.join("plasma-new");
    std::fs::copy(env!("CARGO_BIN_EXE_plasma"), &newer)?;
    std::fs::File::options()
        .write(true)
        .open(&newer)?
        .set_modified(std::time::SystemTime::now())?;
    env.quit("second")?;
    let mut p = Proc(env.cmd(&newer, &w, "second", &[])?.spawn()?);
    let (code, err) = wait(&mut p)?;
    assert_eq!(code, Some(0));
    assert!(
        err.contains(
            "plasma: the running server is older than this binary; run plasma stop to restart it"
        ),
        "{err}"
    );
    assert!(alive(env.reg()?.pid));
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
    assert_eq!(
        env.log().lines().filter(|l| l.starts_with('{')).count(),
        1,
        "{}",
        env.log()
    );
    Ok(())
}

#[test]
fn a_dead_registration_is_replaced() -> R {
    let env = Env::new()?;
    let mut dead = Command::new("true").spawn()?;
    dead.wait()?;
    std::fs::create_dir_all(env.data())?;
    std::fs::write(
        env.registration(),
        format!(
            "{{\"url\":\"http://127.0.0.1:1/\",\"password\":\"x\",\"pid\":{},\"yolo\":false}}",
            dead.id()
        ),
    )?;
    let (h, _) = env.launch_and_leave(&env.root.join("w"), "a")?;
    assert_ne!(h["endpoint"]["url"], "http://127.0.0.1:1/");
    assert!(answers(&env.reg()?));
    Ok(())
}

#[test]
fn a_different_yolo_mode_is_refused_with_the_way_out() -> R {
    for first_yolo in [false, true] {
        let env = Env::new()?;
        let cwd = env.root.join("project");
        env.quit("first")?;
        let mut first = env.plasma(&cwd, "first", if first_yolo { &["--yolo"] } else { &[] })?;
        wait(&mut first)?;
        let mut second = env.plasma(&cwd, "second", if first_yolo { &[] } else { &["--yolo"] })?;
        let (code, err) = wait(&mut second)?;
        assert_ne!(code, Some(0));
        assert!(err.contains("YOLO mode differs"), "{err}");
        assert!(err.contains("plasma stop"), "{err}");
        assert!(!env.root.join("second.handshake").exists());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn sigterm_stops_serve_and_removes_the_registration() -> R {
    let env = Env::new()?;
    let mut serve = env.plasma(&env.root.join("w"), "serve", &["serve"])?;
    until(|| env.registration().exists())?;
    let r = env.reg()?;
    until(|| answers(&r))?;
    signal("-TERM", serve.0.id())?;
    until(|| exited(&mut serve))?;
    assert!(!env.registration().exists());
    Ok(())
}

#[test]
fn a_registration_that_does_not_answer_is_not_handed_to_the_tui() -> R {
    let env = Env::new()?;
    let serve = env.plasma(&env.root.join("w"), "serve", &["serve"])?;
    until(|| env.registration().exists())?;
    let mut reg: toml::Table = toml::from_str(&std::fs::read_to_string(env.registration())?)?;
    reg.insert("password".into(), "stale".into());
    std::fs::write(env.registration(), toml::to_string(&reg)?)?;
    env.quit("client")?;
    let mut client = env.plasma(&env.root.join("w"), "client", &[])?;
    let (code, err) = wait(&mut client)?;
    assert_ne!(code, Some(0));
    assert!(err.contains("did not start"), "{err}");
    assert!(err.contains("server.log"), "{err}");
    assert!(!env.root.join("client.handshake").exists());
    drop(serve);
    Ok(())
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn stems_are_listed_paused_run_and_removed_through_the_cli() -> R {
    let env = Env::new()?;
    let fake = provider()?;
    let home = env.root.join("home");
    let work = env.root.join("work");
    let stems = home.join(".plasma/stems");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(&stems)?;
    let cell = home.join(".config/plasma/cells/fake");
    std::fs::create_dir_all(&cell)?;
    std::fs::write(
        cell.join("cell.toml"),
        format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\n\n[[models]]\nid = \"m\"\n",
            fake.url
        ),
    )?;
    std::fs::write(home.join(".plasma/config.toml"), "model = \"fake/m\"\n")?;
    let tidy = stems.join("tidy.md");
    std::fs::write(
        &tidy,
        format!(
            "---\ndescription: tidy up\nschedule: 0 3 * * *\ndir: {}\n---\nCheck things.\n",
            work.display()
        ),
    )?;
    std::fs::write(stems.join("bad.md"), "---\nbogus: 1\n---\nx\n")?;

    let rows = |env: &Env| -> R<Value> {
        let out = env.run(&["stem", "list", "--json"])?;
        Ok(serde_json::from_str(&stdout(&out))?)
    };
    let listed = rows(&env)?;
    let find = |v: &Value, n: &str| {
        v.as_array()
            .and_then(|a| a.iter().find(|s| s["name"] == n).cloned())
    };
    let t = find(&listed, "tidy").ok_or("no tidy")?;
    assert_eq!(t["enabled"], true);
    assert_eq!(t["schedule"], "0 3 * * *");
    assert!(t["next"].as_i64().is_some_and(|n| n > 0), "{t}");
    let b = find(&listed, "bad").ok_or("no bad")?;
    assert!(
        b["error"]
            .as_str()
            .is_some_and(|e| e.contains("unknown key bogus") && e.contains("bad.md")),
        "{b}"
    );

    let out = env.run(&["stem", "pause", "tidy"])?;
    assert!(stdout(&out).contains("paused"), "{}", stdout(&out));
    assert!(std::fs::read_to_string(&tidy)?.contains("enabled: false"));
    assert_eq!(find(&rows(&env)?, "tidy").ok_or("gone")?["enabled"], false);
    env.run(&["stem", "resume", "tidy"])?;
    assert_eq!(find(&rows(&env)?, "tidy").ok_or("gone")?["enabled"], true);

    let out = env.run(&["stem", "run", "tidy"])?;
    let text = stdout(&out);
    assert!(
        text.contains("plasma -s "),
        "{text} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    until(|| fake.seen.load(Ordering::SeqCst))?;
    let logs = stdout(&env.run(&["stem", "logs", "tidy"])?);
    assert!(
        logs.contains("manual") && logs.contains("running"),
        "{logs}"
    );
    let human = stdout(&env.run(&["stem", "list"])?);
    assert!(
        human.contains("tidy") && human.contains("0 3 * * *") && human.contains("running"),
        "{human}"
    );
    fake.release.store(true, Ordering::SeqCst);

    let out = env.run(&["stem", "rm", "tidy", "-y"])?;
    assert!(stdout(&out).contains("removed"), "{}", stdout(&out));
    assert!(!tidy.exists());
    assert!(find(&rows(&env)?, "tidy").is_none());
    Ok(())
}

#[test]
fn the_service_files_render_into_a_directory_without_installing_anything() -> R {
    let env = Env::new()?;
    let out = env.root.join("units");
    let o = env.run(&["service", "install", "--dir", &out.display().to_string()])?;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let exe = env!("CARGO_BIN_EXE_plasma");
    let plist = std::fs::read_to_string(out.join("to.superaligned.plasma.plist"))?;
    assert!(
        plist.contains(&format!("<string>{exe}</string><string>serve</string>")),
        "{plist}"
    );
    assert!(plist.contains("<key>KeepAlive</key><true/>"));
    assert!(plist.contains(&format!(
        "<key>HOME</key><string>{}</string>",
        env.root.join("home").display()
    )));
    let unit = std::fs::read_to_string(out.join("plasma.service"))?;
    assert!(
        unit.contains(&format!("ExecStart=\"{exe}\" serve")),
        "{unit}"
    );
    assert!(unit.contains("Restart=always"));
    assert!(
        !env.root.join("home/Library").exists(),
        "nothing is installed"
    );
    assert!(env.reg().is_err(), "no server was started");
    let o = env.run(&["service", "uninstall", "--dir", &out.display().to_string()])?;
    assert!(o.status.success());
    assert!(
        !out.join("plasma.service").exists() && !out.join("to.superaligned.plasma.plist").exists()
    );
    let bad = env.run(&["service", "install", "--dir"])?;
    assert!(
        !bad.status.success()
            && String::from_utf8_lossy(&bad.stderr).contains("usage: plasma service")
    );
    Ok(())
}
