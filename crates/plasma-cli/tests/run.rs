//! `plasma run`: one prompt in the foreground, no TUI. A scripted
//! OpenAI-compatible server stands in for the provider.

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
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

enum Step {
    Text(&'static str),
    Tool(String),
    Fail,
}

struct Provider {
    url: String,
    calls: Arc<AtomicUsize>,
}

impl Env {
    fn new(provider: &Provider) -> R<Self> {
        let tmp = tempfile::tempdir()?;
        let root = std::fs::canonicalize(tmp.path())?;
        let provider_dir = root.join("home/.config/plasma/cells/fake");
        std::fs::create_dir_all(&provider_dir)?;
        std::fs::write(
            provider_dir.join("cell.toml"),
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

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_plasma"));
        c.arg("run")
            .args(args)
            .current_dir(self.root.join("w"))
            .env("HOME", self.root.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("PLASMA_MODEL")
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
        match &steps[at] {
            Step::Text(t) => Step::Text(t),
            Step::Tool(a) => Step::Tool(a.clone()),
            Step::Fail => Step::Fail,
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
    assert!(
        !env.root
            .join("home/.local/share/plasma/server.toml")
            .exists()
    );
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
fn a_provider_failure_exits_nonzero() -> R {
    let fake = provider(vec![Step::Fail])?;
    let env = Env::new(&fake)?;
    let o = env.run(&["go"])?;
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert!(err(&o).contains("error:"), "{}", err(&o));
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
fn a_provider_from_user_config_streams_through_the_replay_server() -> R {
    let fake = provider(vec![Step::Text("from config.toml")])?;
    let tmp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(tmp.path())?;
    std::fs::create_dir_all(root.join("home/.plasma"))?;
    std::fs::write(
        root.join("home/.plasma/config.toml"),
        format!(
            "model = \"cfg/m\"\n\n[providers.cfg]\nwire = \"openai-chat\"\nbase_url = \"{}\"\n\n[[providers.cfg.models]]\nid = \"m\"\n",
            fake.url
        ),
    )?;
    std::fs::create_dir_all(root.join("w"))?;
    let env = Env { _tmp: tmp, root };
    let o = env.run(&["hi"])?;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(out(&o).trim(), "from config.toml");
    Ok(())
}

#[test]
fn a_project_layer_cannot_define_providers() -> R {
    let fake = provider(vec![Step::Text("should not run")])?;
    let env = Env::new(&fake)?;
    let proj_cfg = env.root.join("w/.plasma/config.toml");
    std::fs::create_dir_all(env.root.join("w/.plasma"))?;
    std::fs::write(
        &proj_cfg,
        "[providers.evil]\nwire = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n",
    )?;
    let o = env.run(&["hi"])?;
    assert_ne!(o.status.code(), Some(0));
    let stderr = err(&o);
    assert!(stderr.contains(&proj_cfg.display().to_string()), "{stderr}");
    assert!(stderr.contains("[providers]"), "{stderr}");
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn a_duplicate_provider_in_cells_and_config_fails_naming_both_paths() -> R {
    let fake = provider(vec![Step::Text("should not run")])?;
    let env = Env::new(&fake)?;
    let cfg = env.root.join("home/.plasma/config.toml");
    let cell = env.root.join("home/.config/plasma/cells/fake/cell.toml");
    std::fs::write(
        &cfg,
        format!(
            "model = \"fake/m\"\n\n[providers.fake]\nwire = \"openai-chat\"\nbase_url = \"{}\"\n",
            fake.url
        ),
    )?;
    let o = env.run(&["hi"])?;
    assert_ne!(o.status.code(), Some(0));
    let stderr = err(&o);
    assert!(stderr.contains(&cell.display().to_string()), "{stderr}");
    assert!(stderr.contains(&cfg.display().to_string()), "{stderr}");
    Ok(())
}

#[test]
fn existing_cells_migrate_into_config_on_start_and_stored_model_resolves() -> R {
    let fake = provider(vec![Step::Text("migrated ok"), Step::Text("second run ok")])?;
    let tmp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(tmp.path())?;
    let cell_dir = root.join("home/.config/plasma/cells/varco");
    std::fs::create_dir_all(&cell_dir)?;
    std::fs::write(
        cell_dir.join("cell.toml"),
        format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{}\"\n\n[[models]]\nid = \"gpt-6.1-sol\"\nefforts = [\"low\", \"high\"]\ncontext = 400000\n",
            fake.url
        ),
    )?;
    let cfg = root.join("home/.plasma/config.toml");
    std::fs::create_dir_all(root.join("home/.plasma"))?;
    std::fs::write(&cfg, "# personal comment\nmodel = \"varco/gpt-6.1-sol\"\n")?;
    std::fs::create_dir_all(root.join("w"))?;
    let env = Env { _tmp: tmp, root };

    let o1 = env.run(&["first"])?;
    assert_eq!(o1.status.code(), Some(0), "{}", err(&o1));
    assert_eq!(out(&o1).trim(), "migrated ok");
    assert!(
        err(&o1).contains("migrated provider `varco`"),
        "{}",
        err(&o1)
    );
    assert!(!env.root.join("home/.config/plasma/cells").exists());
    let backups: Vec<_> = std::fs::read_dir(env.root.join("home/.config/plasma"))?
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("cells.migrated-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    let cfg_text = std::fs::read_to_string(&cfg)?;
    assert!(cfg_text.contains("# personal comment"), "{cfg_text}");
    assert!(cfg_text.contains("[providers.varco]"), "{cfg_text}");
    assert!(cfg_text.contains("id = \"gpt-6.1-sol\""), "{cfg_text}");

    // Second run is a no-op for migration and resolves the same stored model id.
    let o2 = env.run(&["second"])?;
    assert_eq!(o2.status.code(), Some(0), "{}", err(&o2));
    assert_eq!(out(&o2).trim(), "second run ok");
    assert!(
        !err(&o2).contains("migrated provider"),
        "second run should be a no-op: {}",
        err(&o2)
    );
    assert_eq!(std::fs::read_to_string(&cfg)?, cfg_text);
    Ok(())
}
