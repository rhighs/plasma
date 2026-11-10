//! `plasma run`: one prompt against the persistent server, no TUI. A scripted
//! OpenAI-compatible server stands in for the provider.

use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const FAKE_TUI: &str = "#!/bin/sh\n[ \"$1\" = --version ] && { echo fake-tui; exit 0; }\nexit 0\n";

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Drop for Env {
    fn drop(&mut self) {
        if let Ok((_, _, pid)) = self.reg() {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .stderr(Stdio::null())
                .status();
        }
    }
}

enum Step {
    Text(&'static str),
    Tool(String),
    Fail,
    Hold(&'static str),
}

struct Provider {
    url: String,
    seen: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
}

impl Env {
    fn new(provider: &Provider) -> R<Self> {
        let tmp = tempfile::tempdir()?;
        let root = std::fs::canonicalize(tmp.path())?;
        let tui = root.join("fake-tui");
        std::fs::write(&tui, FAKE_TUI)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tui, std::fs::Permissions::from_mode(0o755))?;
        }
        let cell = root.join("home/.config/plasma/cells/fake");
        std::fs::create_dir_all(&cell)?;
        std::fs::write(
            cell.join("cell.toml"),
            format!(
                "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\n\n[[models]]\nid = \"m\"\n",
                provider.url
            ),
        )?;
        std::fs::create_dir_all(root.join("home/.plasma"))?;
        std::fs::write(
            root.join("home/.plasma/config.toml"),
            "model = \"fake/m\"\n",
        )?;
        std::fs::create_dir_all(root.join("w"))?;
        Ok(Self { _tmp: tmp, root })
    }

    fn reg(&self) -> R<(String, String, u32)> {
        let p = self.root.join("home/.local/share/plasma/server.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p)?)?;
        Ok((
            v["url"].as_str().ok_or("no url")?.to_owned(),
            v["password"].as_str().ok_or("no password")?.to_owned(),
            u32::try_from(v["pid"].as_u64().ok_or("no pid")?)?,
        ))
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_plasma"));
        c.arg("run")
            .args(args)
            .current_dir(self.root.join("w"))
            .env("HOME", self.root.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("PLASMA_MODEL")
            .env("PLASMA_TUI_BIN", self.root.join("fake-tui"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn run(&self, args: &[&str]) -> R<Output> {
        let mut p = Proc(self.cmd(args).spawn()?);
        let end = Instant::now() + Duration::from_secs(90);
        while p.0.try_wait()?.is_none() {
            if Instant::now() > end {
                return Err(format!("plasma run {args:?} did not exit").into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        collect(&mut p.0)
    }
}

fn collect(child: &mut Child) -> R<Output> {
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

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn until(mut f: impl FnMut() -> bool) -> R {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        if Instant::now() > end {
            return Err("timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn provider(steps: Vec<Step>) -> R<Provider> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let p = Provider {
        url,
        seen: Arc::new(AtomicBool::new(false)),
        release: Arc::new(AtomicBool::new(false)),
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let steps = Arc::new(Mutex::new(steps));
    let (seen, release, calls) = (
        Arc::clone(&p.seen),
        Arc::clone(&p.release),
        Arc::clone(&p.calls),
    );
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (steps, seen, release, calls) = (
                Arc::clone(&steps),
                Arc::clone(&seen),
                Arc::clone(&release),
                Arc::clone(&calls),
            );
            std::thread::spawn(move || {
                let _ = answer(conn, &steps, &seen, &release, &calls);
            });
        }
    });
    Ok(p)
}

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn answer(
    mut conn: TcpStream,
    steps: &Mutex<Vec<Step>>,
    seen: &AtomicBool,
    release: &AtomicBool,
    calls: &AtomicUsize,
) -> R {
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
    let i = calls.fetch_add(1, Ordering::SeqCst);
    let step = {
        let steps = steps.lock().map_err(|_| "poisoned")?;
        let at = i.min(steps.len().saturating_sub(1));
        match &steps[at] {
            Step::Text(t) => Step::Text(t),
            Step::Tool(a) => Step::Tool(a.clone()),
            Step::Fail => Step::Fail,
            Step::Hold(t) => Step::Hold(t),
        }
    };
    if matches!(step, Step::Fail) {
        let body = json!({"error":{"message":"the model is not available","type":"invalid_request_error"}}).to_string();
        write!(
            conn,
            "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )?;
        return Ok(());
    }
    conn.write_all(
        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
    )?;
    let finish =
        |reason: &str| chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]}));
    let usage = chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}}));
    match step {
        Step::Text(t) => {
            conn.write_all(
                chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})).as_bytes(),
            )?;
            conn.write_all(finish("stop").as_bytes())?;
        }
        Step::Tool(args) => {
            conn.write_all(
                chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":[{
                    "index":0,"id":format!("call{i}"),"type":"function",
                    "function":{"name":"shell","arguments":args}
                }]}}]}))
                .as_bytes(),
            )?;
            conn.write_all(finish("tool_calls").as_bytes())?;
        }
        Step::Hold(t) => {
            conn.write_all(
                chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})).as_bytes(),
            )?;
            conn.flush()?;
            seen.store(true, Ordering::SeqCst);
            let end = Instant::now() + Duration::from_secs(60);
            while !release.load(Ordering::SeqCst) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
            conn.write_all(finish("stop").as_bytes())?;
        }
        Step::Fail => {}
    }
    conn.write_all(usage.as_bytes())?;
    conn.write_all(b"data: [DONE]\n\n")?;
    conn.flush()?;
    Ok(())
}

fn http(url: &str, password: &str, path: &str) -> R<String> {
    let addr = url.trim_start_matches("http://").trim_end_matches('/');
    let mut s = TcpStream::connect(addr)?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        s,
        "GET {path} HTTP/1.1\r\nhost: x\r\nauthorization: {}\r\nconnection: close\r\n\r\n",
        plasma_protocol::basic_authorization("plasma", password),
    )?;
    let mut out = String::new();
    BufReader::new(s).read_to_string(&mut out)?;
    Ok(out)
}

fn ensure_dir(p: &Path) -> R {
    Ok(std::fs::create_dir_all(p)?)
}

#[test]
fn a_prompt_streams_the_answer_and_exits_zero() -> R {
    let fake = provider(vec![Step::Text("hello from the model")])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["say", "hi"])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(out(&o).trim(), "hello from the model");
    assert!(err(&o).contains("plasma -s "), "{}", err(&o));
    Ok(())
}

#[test]
fn the_prompt_can_come_from_stdin() -> R {
    let fake = provider(vec![Step::Text("ok")])?;
    let env = Env::new(&fake)?;
    let mut c = env.cmd(&["-"]);
    c.stdin(Stdio::piped());
    let mut p = Proc(c.spawn()?);
    if let Some(mut i) = p.0.stdin.take() {
        i.write_all(b"from stdin\n")?;
    }
    let end = Instant::now() + Duration::from_secs(60);
    while p.0.try_wait()?.is_none() {
        if Instant::now() > end {
            return Err("did not exit".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let o = collect(&mut p.0)?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(out(&o).trim(), "ok");
    Ok(())
}

#[test]
fn a_provider_failure_exits_nonzero() -> R {
    let fake = provider(vec![Step::Fail])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["go"])?;
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert!(err(&o).contains("error:"), "{}", err(&o));
    Ok(())
}

#[test]
fn json_prints_one_event_per_line_and_a_final_outcome() -> R {
    let fake = provider(vec![Step::Text("json answer")])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["--json", "go"])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    let lines: Vec<Value> = out(&o)
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    assert!(lines.iter().any(|v| v["type"] == "session.text.delta"));
    let last = lines.last().ok_or("no output")?;
    assert_eq!(last["type"], "run.finished");
    assert_eq!(last["outcome"], "succeeded");
    Ok(())
}

#[test]
fn a_background_shell_is_waited_for_and_its_result_reaches_the_model() -> R {
    let tmp = tempfile::tempdir()?;
    let marker = std::fs::canonicalize(tmp.path())?.join("done");
    let args = json!({
        "command": format!("sleep 2; echo ok > {}", marker.display()),
        "run_in_background": true,
    })
    .to_string();
    let fake = provider(vec![
        Step::Tool(args),
        Step::Text("started it"),
        Step::Text("all done"),
    ])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["--yolo", "go"])?;
    assert_eq!(o.status.code(), Some(0), "{} {}", err(&o), out(&o));
    assert!(marker.exists(), "the run exited before the shell finished");
    assert!(out(&o).contains("all done"), "{}", out(&o));
    assert!(fake.calls.load(Ordering::SeqCst) >= 3);
    Ok(())
}

#[test]
fn without_yolo_a_permission_ask_is_denied_instead_of_hanging() -> R {
    let args = json!({ "command": "echo hi" }).to_string();
    let fake = provider(vec![Step::Tool(args), Step::Text("gave up")])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["go"])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert!(err(&o).contains("denied shell"), "{}", err(&o));
    Ok(())
}

#[test]
fn sigterm_cancels_the_session_and_exits_143() -> R {
    let fake = provider(vec![Step::Hold("working ")])?;
    let env = Env::new(&fake)?;
    let mut p = Proc(env.cmd(&["go"]).spawn()?);
    until(|| fake.seen.load(Ordering::SeqCst))?;
    Command::new("kill")
        .args(["-TERM", &p.0.id().to_string()])
        .status()?;
    let end = Instant::now() + Duration::from_secs(30);
    while p.0.try_wait()?.is_none() {
        if Instant::now() > end {
            return Err("plasma run ignored SIGTERM".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let o = collect(&mut p.0)?;
    assert_eq!(o.status.code(), Some(143), "{}", err(&o));
    assert!(err(&o).contains("plasma -s "), "{}", err(&o));
    let (url, password, _) = env.reg()?;
    until(|| {
        http(&url, &password, "/api/session/active").is_ok_and(|r| r.contains("\"data\":{}"))
    })?;
    fake.release.store(true, Ordering::SeqCst);
    Ok(())
}

#[test]
fn an_archived_run_stays_out_of_the_session_list() -> R {
    let fake = provider(vec![Step::Text("quiet")])?;
    let env = Env::new(&fake)?;
    let shown = env.run(&["visible"])?;
    assert_eq!(shown.status.code(), Some(0), "{}", err(&shown));
    let hidden = env.run(&["--archived", "hidden"])?;
    assert_eq!(hidden.status.code(), Some(0), "{}", err(&hidden));
    let id = |o: &Output| {
        err(o)
            .lines()
            .find_map(|l| l.strip_prefix("plasma -s ").map(str::to_owned))
    };
    let (shown, hidden) = (id(&shown).ok_or("no id")?, id(&hidden).ok_or("no id")?);
    let (url, password, _) = env.reg()?;
    let list = http(&url, &password, "/api/session")?;
    assert!(list.contains(&shown) && !list.contains(&hidden), "{list}");
    let all = http(&url, &password, "/api/session?archived=true")?;
    assert!(all.contains(&shown) && all.contains(&hidden), "{all}");
    Ok(())
}

#[test]
fn a_worktree_gets_its_own_directory_and_refuses_to_resume() -> R {
    let fake = provider(vec![Step::Text("in a worktree")])?;
    let env = Env::new(&fake)?;
    let repo = env.root.join("repo");
    ensure_dir(&repo)?;
    let git = |args: &[&str]| -> R {
        let s = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        assert!(s.success(), "git {args:?}");
        Ok(())
    };
    git(&["init", "-q"])?;
    std::fs::write(repo.join("a.txt"), "a")?;
    git(&["add", "."])?;
    git(&["commit", "-q", "-m", "init"])?;
    let o = env.run(&[
        "--dir",
        repo.to_str().ok_or("path")?,
        "--worktree=feat",
        "go",
    ])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    let wt = env.root.join("repo-feat");
    assert!(wt.join("a.txt").exists(), "{}", err(&o));
    assert!(err(&o).contains("worktree"), "{}", err(&o));
    let bad = env.run(&["-w", "-c", "go"])?;
    assert_ne!(bad.status.code(), Some(0));
    assert!(err(&bad).contains("--worktree cannot be combined"));
    Ok(())
}
