mod common;

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Env {
    test: common::TestEnv,
}

#[derive(Clone)]
enum Step {
    Text(&'static str),
    Burst(Vec<String>),
    Tool(&'static str, String),
    Stall(&'static str),
    Fail,
    FailMidStream,
}

struct Provider {
    url: String,
    calls: Arc<AtomicUsize>,
}

impl Env {
    fn new(provider: &Provider) -> R<Self> {
        let test = common::TestEnv::new()?;
        std::fs::create_dir_all(test.home().join(".plasma"))?;
        std::fs::write(
            test.home().join(".plasma/config.toml"),
            format!(
                "model = \"fake/m\"\n\n[providers.fake]\nwire = \"openai-chat\"\nbase_url = \"{}\"\n\n[[providers.fake.models]]\nid = \"m\"\n",
                provider.url
            ),
        )?;
        std::fs::create_dir_all(test.home().join("w"))?;
        Ok(Self { test })
    }

    fn data_dir(&self) -> PathBuf {
        self.test.home().join("data/plasma")
    }

    fn cmd(&self, command: &str, args: &[&str]) -> Command {
        let mut c = self.test.cmd();
        c.arg(command)
            .args(args)
            .current_dir(self.test.home().join("w"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn git(&self, args: &[&str]) -> R<String> {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(self.test.home().join("w"))
            .env("HOME", self.test.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()?;
        if !o.status.success() {
            return Err(err(&o).into());
        }
        Ok(out(&o))
    }

    fn event_ids(&self) -> R<HashSet<String>> {
        let mut ids = HashSet::new();
        for f in std::fs::read_dir(self.data_dir().join("store/sessions"))? {
            let path = f?.path();
            if path.extension().is_some_and(|e| e == "jsonl") {
                for line in std::fs::read_to_string(path)?.lines() {
                    let ev: Value = serde_json::from_str(line)?;
                    ids.extend(ev["id"].as_str().map(str::to_owned));
                }
            }
        }
        ids.retain(|id| id.starts_with("ev_"));
        Ok(ids)
    }

    fn wait_turn_finished(&self) -> R {
        let end = Instant::now() + Duration::from_secs(90);
        while Instant::now() < end {
            for f in std::fs::read_dir(self.data_dir().join("store/sessions"))
                .into_iter()
                .flatten()
            {
                if std::fs::read_to_string(f?.path())?.contains(plasma_kernel::kind::TURN_FINISHED)
                {
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("the turn did not finish".into())
    }

    fn run(&self, args: &[&str]) -> R<Output> {
        self.invoke("run", args)
    }

    fn invoke(&self, command: &str, args: &[&str]) -> R<Output> {
        let mut p = Proc(self.cmd(command, args).spawn()?);
        let end = Instant::now() + Duration::from_secs(90);
        while p.0.try_wait()?.is_none() {
            if Instant::now() > end {
                return Err(format!("plasma {command} {args:?} did not exit").into());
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

fn provider(steps: Vec<Step>) -> R<Provider> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let p = Provider {
        url,
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let calls = Arc::clone(&p.calls);
    let steps = Arc::new(Mutex::new(steps));
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (steps, calls) = (Arc::clone(&steps), Arc::clone(&calls));
            std::thread::spawn(move || {
                let _ = answer(conn, &steps, &calls);
            });
        }
    });
    Ok(p)
}

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn answer(mut conn: TcpStream, steps: &Mutex<Vec<Step>>, calls: &AtomicUsize) -> R {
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
        steps[at].clone()
    };
    let sent = |name: &str| {
        head.lines()
            .find_map(|l| l.strip_prefix(name))
            .unwrap_or_default()
            .trim()
    };
    let (auth, team) = (sent("authorization:"), sent("x-team:"));
    let key = auth.trim_start_matches("Bearer ");
    let failure = json!({"error":{
        "message": format!("the model is not available\nto {key}, authorization: {auth}, {team}"),
        "type": "invalid_request_error",
    }});
    if matches!(step, Step::Fail) {
        let body = failure.to_string();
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
        Step::Stall(t) => {
            conn.write_all(
                chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})).as_bytes(),
            )?;
            conn.read_to_end(&mut buf)?;
            return Ok(());
        }
        Step::Burst(parts) => {
            let body: String = parts
                .iter()
                .map(|t| chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})))
                .collect();
            conn.write_all(body.as_bytes())?;
            conn.write_all(finish("stop").as_bytes())?;
        }
        Step::Tool(name, args) => {
            conn.write_all(
                chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":[{
                    "index":0,"id":format!("call{i}"),"type":"function",
                    "function":{"name":name,"arguments":args}
                }]}}]}))
                .as_bytes(),
            )?;
            conn.write_all(finish("tool_calls").as_bytes())?;
        }
        Step::FailMidStream => conn.write_all(chunk(failure).as_bytes())?,
        Step::Fail => {}
    }
    conn.write_all(usage.as_bytes())?;
    conn.write_all(b"data: [DONE]\n\n")?;
    conn.flush()?;
    Ok(())
}

#[test]
fn a_prompt_streams_the_answer_and_exits_zero() -> R {
    let fake = provider(vec![Step::Text("hello from the model")])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["say", "hi"])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(out(&o).trim(), "hello from the model");
    assert!(err(&o).contains("plasma -s "), "{}", err(&o));
    assert!(!env.data_dir().join("server.toml").exists());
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
fn a_burst_with_an_unread_stdout_still_prints_the_whole_answer() -> R {
    let parts: Vec<String> = (0..12_000).map(|i| format!("[{i:015}]")).collect();
    let full = parts.concat();
    for (command, args) in [
        ("run", &["go"][..]),
        ("run", &["--json", "go"]),
        ("ask", &["go"]),
    ] {
        let fake = provider(vec![Step::Burst(parts.clone())])?;
        let env = Env::new(&fake)?;
        let mut p = Proc(env.cmd(command, args).spawn()?);
        env.wait_turn_finished()?;
        let o = collect(&mut p.0)?;
        assert_eq!(o.status.code(), Some(0), "{command} {args:?}: {}", err(&o));
        if args.contains(&"--json") {
            let lines: Vec<Value> = out(&o)
                .lines()
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()?;
            let ended: Vec<&Value> = lines
                .iter()
                .filter(|v| v["type"] == "session.text.ended")
                .collect();
            assert_eq!(ended.len(), 1);
            assert!(ended[0]["data"]["text"] == full.as_str());
            assert_eq!(lines.last().ok_or("no output")?["type"], "run.finished");
        } else {
            let got = out(&o);
            assert!(
                got.strip_suffix('\n') == Some(full.as_str()),
                "{command} printed {} bytes, expected {}",
                got.len(),
                full.len() + 1
            );
        }
    }
    Ok(())
}

#[test]
fn run_and_ask_preserve_questions_without_a_user_answer() -> R {
    for (command, blocking) in [("run", false), ("run", true), ("ask", true)] {
        let fake = provider(vec![
            Step::Tool(
                "question",
                json!({"blocking": blocking, "questions": [{"question": "Which database?"}]})
                    .to_string(),
            ),
            Step::Text("Waiting for a choice."),
        ])?;
        let env = Env::new(&fake)?;
        let args = if command == "run" {
            vec!["--json", "go"]
        } else {
            vec!["go"]
        };
        let o = env.invoke(command, &args)?;
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        let reader = plasma_store::Reader::open(&env.data_dir())?;
        let sid = &reader.sessions()?.val[0].id;
        let opened = reader.aggregate_of(sid, &[plasma_kernel::kind::REQUEST_OPENED])?;
        assert_eq!(opened.len(), 1);
        let id = opened[0].data["request_id"]
            .as_str()
            .ok_or("missing question ID")?;
        let status = if blocking { "deferred" } else { "posted" };
        assert!(
            reader
                .aggregate_of(sid, &[plasma_kernel::kind::REQUEST_RESOLVED])?
                .is_empty()
        );
        if command == "ask" {
            assert!(err(&o).is_empty(), "{}", err(&o));
            assert_eq!(out(&o).trim(), "Waiting for a choice.");
        } else {
            assert!(
                err(&o).contains(&format!("question {id} {status}"))
                    && err(&o).contains("/questions"),
                "{}",
                err(&o)
            );
            assert!(
                out(&o)
                    .lines()
                    .filter_map(|s| serde_json::from_str::<Value>(s).ok())
                    .any(|v| v["type"] == "run.question" && v["id"] == id && v["status"] == status)
            );
        }
    }
    Ok(())
}

#[test]
fn continue_finds_the_project_after_199_and_200_newer_sessions_elsewhere() -> R {
    let fake = provider(vec![Step::Fail])?;
    let env = Env::new(&fake)?;
    std::fs::remove_file(env.test.home().join(".plasma/config.toml"))?;
    let first = env.run(&["hello"])?;
    assert!(!first.status.success());
    let stderr = err(&first);
    assert!(stderr.contains("no model selected"), "{stderr}");
    let resume = stderr
        .lines()
        .find(|line| line.starts_with("plasma -s "))
        .ok_or("missing resume command")?;
    let other = env.test.home().join("other");
    std::fs::create_dir(&other)?;
    for batch in [0..199, 199..200] {
        let events = batch
            .map(|n| plasma_store::NewEvent {
                id: format!("event-{n}"),
                aggregate_id: format!("other-{n}"),
                kind: plasma_store::kind::SESSION_CREATED.into(),
                version: 1,
                data: json!({"title": "other", "directory": other}),
            })
            .collect();
        plasma_store::Store::open(&env.data_dir())?.append(events)?;
        let continued = env.run(&["-c", "check"])?;
        let stderr = err(&continued);
        assert!(stderr.lines().any(|line| line == resume), "{stderr}");
        assert!(stderr.contains("no model selected"), "{stderr}");
    }
    Ok(())
}

fn resume_line(o: &Output) -> R<String> {
    Ok(err(o)
        .lines()
        .find(|l| l.starts_with("plasma -s "))
        .ok_or_else(|| format!("missing resume line: {}", err(o)))?
        .to_owned())
}

#[test]
fn continue_with_archived_resumes_an_archived_session() -> R {
    let fake = provider(vec![Step::Text("one"), Step::Text("two")])?;
    let env = Env::new(&fake)?;
    let first = env.run(&["--archived", "x"])?;
    assert_eq!(first.status.code(), Some(0), "{}", err(&first));
    let plain = env.run(&["-c", "y"])?;
    assert!(!plain.status.success());
    assert!(
        err(&plain).contains("no session to continue"),
        "{}",
        err(&plain)
    );
    let next = env.run(&["--archived", "-c", "y"])?;
    assert_eq!(next.status.code(), Some(0), "{}", err(&next));
    assert_eq!(resume_line(&next)?, resume_line(&first)?);
    assert_eq!(
        plasma_store::Reader::open(&env.data_dir())?
            .sessions()?
            .val
            .len(),
        1
    );
    Ok(())
}

#[test]
fn a_worktree_missing_the_dir_subdirectory_is_removed() -> R {
    let fake = provider(vec![Step::Text("unused")])?;
    let env = Env::new(&fake)?;
    env.git(&["init", "-q"])?;
    env.git(&["commit", "-q", "--allow-empty", "-m", "init"])?;
    std::fs::create_dir(env.test.home().join("w/sub"))?;
    let o = env.run(&["-w=t", "--dir", "sub", "go"])?;
    assert!(!o.status.success());
    assert!(
        err(&o).contains("`--dir` subdirectory sub does not exist in the worktree"),
        "{}",
        err(&o)
    );
    assert_eq!(env.git(&["worktree", "list"])?.lines().count(), 1);
    assert!(!env.test.home().join("w-t").exists());
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn a_second_run_keeps_the_first_runs_worktree_and_makes_its_own_ids() -> R {
    let spawn = json!({
        "name": "writer",
        "description": "do the work",
        "prompt": "write it",
        "workspace": "worktree",
    });
    let steps = [
        Step::Tool("agent", spawn.to_string()),
        Step::Tool(
            "write",
            json!({ "path": "work.txt", "content": "work\n" }).to_string(),
        ),
        Step::Text("written"),
        Step::Text("done"),
    ];
    let fake = provider([steps.clone(), steps].concat())?;
    let env = Env::new(&fake)?;
    env.git(&["init", "-q"])?;
    env.git(&["commit", "-q", "--allow-empty", "-m", "init"])?;

    let o = env.run(&["go"])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    let first = env.event_ids()?;
    let o = env.run(&["go"])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    let both = env.event_ids()?;

    let roots = std::fs::read_dir(env.data_dir().join("worktrees"))?
        .map(|e| Ok(e?.path()))
        .collect::<R<Vec<_>>>()?;
    assert_eq!(roots.len(), 2, "{roots:?}");
    for root in &roots {
        assert_eq!(std::fs::read_to_string(root.join("work.txt"))?, "work\n");
    }
    assert_eq!(env.git(&["worktree", "list"])?.lines().count(), 3);
    let branches = env.git(&["branch", "--list", "plasma/writer-*"])?;
    assert_eq!(branches.lines().count(), 2, "{branches}");

    let after_time = |id: &String| id["ev_".len() + 11..].to_owned();
    let used: HashSet<String> = first.iter().map(after_time).collect();
    let shared: Vec<&String> = both
        .difference(&first)
        .filter(|id| used.contains(&after_time(id)))
        .collect();
    assert!(!first.is_empty() && both.len() > first.len());
    assert!(shared.is_empty(), "{shared:?}");
    Ok(())
}

#[test]
fn a_provider_failure_exits_nonzero_and_logs_the_providers_message_without_secrets() -> R {
    const MESSAGE: &str = "the model is not available to [redacted]";
    for (step, shown) in [
        (
            Step::Fail,
            "error: provider returned HTTP 400 (invalid_request_error)",
        ),
        (Step::FailMidStream, "error: provider rejected the request"),
    ] {
        let fake = provider(vec![step])?;
        let env = Env::new(&fake)?;
        let cfg = env.test.home().join(".plasma/config.toml");
        let auth = "[providers.fake]\nauth = { env = \"FAKE_KEY\" }\nheaders = { x-team = \"team-secret\" }";
        std::fs::write(
            &cfg,
            std::fs::read_to_string(&cfg)?.replace("[providers.fake]", auth),
        )?;
        for level in ["", "info"] {
            let o = env
                .cmd("run", &["go"])
                .env("FAKE_KEY", "key-secret")
                .env("PLASMA_LOG", level)
                .output()?;
            let stderr = err(&o);
            assert_eq!(o.status.code(), Some(1), "{stderr}");
            assert!(stderr.contains(shown), "{stderr}");
            assert_eq!(stderr.contains(MESSAGE), level == "info", "{stderr}");
            let log = std::fs::read_to_string(env.data_dir().join("log/tui.log"))?;
            assert!(log.contains(MESSAGE), "{log}");
            for secret in ["key-secret", "team-secret"] {
                assert!(!stderr.contains(secret), "{stderr}");
                assert!(!log.contains(secret), "{log}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_background_shell_is_waited_for_and_its_result_reaches_the_model() -> R {
    let args = json!({
        "command": "sleep 2; echo ok > done",
        "run_in_background": true,
    })
    .to_string();
    let fake = provider(vec![
        Step::Tool("shell", args),
        Step::Text("started it"),
        Step::Text("all done"),
    ])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["go"])?;
    assert_eq!(o.status.code(), Some(0), "{} {}", err(&o), out(&o));
    assert!(
        env.test.home().join("w/done").exists(),
        "the run exited before the shell finished"
    );
    assert!(out(&o).contains("all done"), "{}", out(&o));
    assert!(fake.calls.load(Ordering::SeqCst) >= 3);
    Ok(())
}

#[test]
fn tools_run_directly_without_any_permission_prompt() -> R {
    let args = json!({ "command": "echo always-yolo" }).to_string();
    let fake = provider(vec![Step::Tool("shell", args), Step::Text("ran ok")])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["go"])?;
    assert_eq!(o.status.code(), Some(0), "{} {}", err(&o), out(&o));
    assert!(out(&o).contains("ran ok"), "{}", out(&o));
    assert!(!err(&o).contains("tool failed"), "{}", err(&o));
    Ok(())
}

#[test]
fn a_project_layer_cannot_define_providers() -> R {
    let fake = provider(vec![Step::Text("should not run")])?;
    let env = Env::new(&fake)?;
    let proj_cfg = env.test.home().join("w/.plasma/config.toml");
    std::fs::create_dir_all(env.test.home().join("w/.plasma"))?;
    std::fs::write(
        &proj_cfg,
        "[providers.evil]\nwire = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n",
    )?;
    let o = env.run(&["hi"])?;
    assert_ne!(o.status.code(), Some(0));
    let stderr = err(&o);
    let named = stderr
        .trim()
        .strip_prefix("plasma: ")
        .and_then(|s| s.split_once(": [providers]"))
        .ok_or_else(|| stderr.clone())?
        .0;
    assert_eq!(std::fs::canonicalize(named)?, proj_cfg.canonicalize()?);
    assert!(stderr.contains("[providers]"), "{stderr}");
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn a_damaged_index_is_named_on_stderr_and_the_session_continues() -> R {
    let fake = provider(vec![Step::Text("one"), Step::Text("two")])?;
    let env = Env::new(&fake)?;
    let first = env.run(&["x"])?;
    assert_eq!(first.status.code(), Some(0), "{}", err(&first));
    let index = env.data_dir().join("store/index.json");
    std::fs::write(&index, [0; 64])?;
    let next = env.run(&["-c", "y"])?;
    assert_eq!(next.status.code(), Some(0), "{}", err(&next));
    assert!(
        err(&next).contains(&format!("{} is damaged", index.display())),
        "{}",
        err(&next)
    );
    assert_eq!(resume_line(&next)?, resume_line(&first)?);
    Ok(())
}

#[cfg(unix)]
fn pid_alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn assert_stops_when_the_reader_leaves(child: Child, reader: impl Read, case: &str) -> R<Output> {
    let mut p = Proc(child);
    let left = Instant::now();
    drop(reader);
    while p.0.try_wait()?.is_none() {
        assert!(
            left.elapsed() < Duration::from_secs(5),
            "{case} kept running"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let o = collect(&mut p.0)?;
    assert_eq!(o.status.code(), Some(141), "{case}: {}", err(&o));
    assert!(!err(&o).contains("panicked"), "{case}: {}", err(&o));
    Ok(o)
}

#[cfg(unix)]
#[test]
fn a_closed_reader_stops_a_turn_whose_provider_is_silent() -> R {
    for (command, args) in [
        ("run", &["go"][..]),
        ("run", &["--json", "go"]),
        ("ask", &["go"]),
    ] {
        let case = format!("{command} {args:?}");
        let fake = provider(vec![Step::Stall("partial")])?;
        let env = Env::new(&fake)?;
        let mut child = env.cmd(command, args).spawn()?;
        let mut stdout = child.stdout.take().ok_or("no stdout")?;
        if command == "run" {
            let mut seen = Vec::new();
            while !String::from_utf8_lossy(&seen).contains("partial") {
                let mut buf = [0; 4096];
                let n = stdout.read(&mut buf)?;
                assert!(n > 0, "{case} ended early");
                seen.extend_from_slice(&buf[..n]);
            }
        } else {
            let end = Instant::now() + Duration::from_secs(90);
            while fake.calls.load(Ordering::SeqCst) == 0 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert_stops_when_the_reader_leaves(child, stdout, &case)?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_closed_reader_stops_the_running_shell_tool() -> R {
    for (args, merged) in [
        (&["go"][..], false),
        (&["--json", "go"], false),
        (&["go"], true),
    ] {
        let case = format!("run {args:?} merged={merged}");
        let shell = json!({ "command": "echo $$ > pid.tmp; mv pid.tmp pid; exec sleep 60" });
        let fake = provider(vec![Step::Tool("shell", shell.to_string())])?;
        let env = Env::new(&fake)?;
        let (reader, writer) = std::io::pipe()?;
        let mut cmd = env.cmd("run", args);
        if merged {
            cmd.stderr(writer.try_clone()?);
        }
        let child = cmd.stdout(writer).spawn()?;
        drop(cmd);
        let pidfile = env.test.home().join("w/pid");
        let end = Instant::now() + Duration::from_secs(90);
        while !pidfile.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
        assert_stops_when_the_reader_leaves(child, reader, &case)?;
        assert!(!pid_alive(&pid), "{case}: shell {pid} leaked");
    }
    Ok(())
}

#[test]
fn a_discarded_stdout_does_not_stop_the_turn() -> R {
    let fake = provider(vec![Step::Text("hello")])?;
    let env = Env::new(&fake)?;
    for args in [&["go"][..], &["--json", "go"]] {
        let o = env.cmd("run", args).stdout(Stdio::null()).output()?;
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", err(&o));
    }
    Ok(())
}

#[test]
fn a_failed_ask_prints_the_providers_error_and_the_resume_hint() -> R {
    let fake = provider(vec![Step::Fail])?;
    let env = Env::new(&fake)?;
    let o = env.invoke("ask", &["go"])?;
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert!(o.stdout.is_empty(), "{}", out(&o));
    assert!(
        err(&o).contains(
            "the turn failed: provider returned HTTP 400 (invalid_request_error); see plasma -s "
        ),
        "{}",
        err(&o)
    );
    Ok(())
}
