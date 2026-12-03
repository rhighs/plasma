use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::{ACTIVITY, Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Err = Box<dyn std::error::Error>;
type Test = Result<(), Err>;

const HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

enum Reply {
    Text(String),
    Calls(Vec<(String, String, Value)>),
    Status { status: u16, retry_after: u32 },
    Hang,
}

type Handler = Arc<dyn Fn(&Value) -> Reply + Send + Sync>;

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text_chunks(t: &str) -> Vec<String> {
    vec![
        chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
        chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}})),
        "data: [DONE]\n\n".into(),
    ]
}

fn call_chunks(cs: &[(String, String, Value)]) -> Vec<String> {
    let calls: Vec<Value> = cs
        .iter()
        .enumerate()
        .map(|(i, (id, name, args))| {
            json!({
                "index": i,
                "id": id,
                "type": "function",
                "function": {"name": name, "arguments": args.to_string()}
            })
        })
        .collect();
    vec![
        chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":calls}}]})),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
        "data: [DONE]\n\n".into(),
    ]
}

async fn read_body(sock: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = sock.read(&mut tmp).await?;
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        if let Some(end) = text.find("\r\n\r\n") {
            let len = text[..end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                return Ok(buf[end + 4..end + 4 + len].to_vec());
            }
        }
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
    }
}

async fn answer(mut sock: TcpStream, h: Handler) -> std::io::Result<()> {
    let body: Value = serde_json::from_slice(&read_body(&mut sock).await?)?;
    let chunks = match h(&body) {
        Reply::Text(t) => text_chunks(&t),
        Reply::Calls(cs) => call_chunks(&cs),
        Reply::Status {
            status,
            retry_after,
        } => {
            let payload = r#"{"error":{"message":"transient overload"}}"#;
            let resp = format!(
                "HTTP/1.1 {status} Error\r\ncontent-type: application/json\r\nretry-after: {retry_after}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                payload.len()
            );
            sock.write_all(resp.as_bytes()).await?;
            return sock.shutdown().await;
        }
        Reply::Hang => {
            sock.write_all(HEAD.as_bytes()).await?;
            tokio::time::sleep(Duration::from_secs(3600)).await;
            return Ok(());
        }
    };
    sock.write_all(HEAD.as_bytes()).await?;
    for c in chunks {
        sock.write_all(c.as_bytes()).await?;
    }
    sock.shutdown().await
}

async fn serve(h: Handler) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            tokio::spawn(answer(sock, Arc::clone(&h)));
        }
    });
    Ok(url)
}

fn cfg(dir: &Path, url: &str) -> Config {
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: url.into(),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m1".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let mut c = Config::new(vec![provider], dir.join("cred"));
    c.model = Some("fake/m1".into());
    c
}

fn is_parent(b: &Value) -> bool {
    b["tools"]
        .as_array()
        .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"))
}

fn is_activity_call(b: &Value) -> bool {
    b["tools"].as_array().is_none_or(Vec::is_empty)
        && b["messages"].to_string().contains("present participle")
}

fn has_tool_result(b: &Value) -> bool {
    b["messages"]
        .as_array()
        .is_some_and(|m| m.iter().any(|x| x["role"] == "tool"))
}

async fn until<F, Fut>(what: &str, timeout: Duration, mut f: F) -> Test
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<bool, Err>>,
{
    let wait = async {
        loop {
            if f().await? {
                return Ok::<(), Err>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(timeout, wait)
        .await
        .map_err(|_| format!("timed out waiting for {what}"))?
}

async fn session(k: &Kernel, dir: &Path) -> Result<String, Err> {
    Ok(k.create(NewSession {
        title: "t".into(),
        directory: dir.display().to_string(),
        ..NewSession::default()
    })
    .await?)
}

async fn notes(k: &Kernel, sid: &str) -> Result<Vec<String>, Err> {
    let msgs = k.reader().await?.messages(sid)?.val;
    Ok(msgs
        .iter()
        .filter(|m| m.role == "user")
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "text")
        .filter_map(|p| p.data["text"].as_str())
        .filter(|t| t.starts_with("<task-notification>"))
        .map(str::to_owned)
        .collect())
}

#[cfg(unix)]
fn pid_alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
async fn read_pid(path: &Path) -> Result<String, Err> {
    let path = path.to_owned();
    tokio::time::timeout(Duration::from_secs(10), async move {
        loop {
            if let Ok(p) = std::fs::read_to_string(&path)
                && p.ends_with('\n')
            {
                return p.trim().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "timed out waiting for pid file".into())
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_a_subagent_cancels_its_background_shell_and_reaps_the_process() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let h: Handler = Arc::new(|b| {
        if is_parent(b) {
            return if has_tool_result(b) {
                Reply::Text("parent done".into())
            } else {
                Reply::Calls(vec![(
                    "call_agent".into(),
                    "agent".into(),
                    json!({
                        "description": "shell-runner",
                        "prompt": "spawn a background shell",
                        "run_in_background": true,
                    }),
                )])
            };
        }
        if !has_tool_result(b) {
            Reply::Calls(vec![(
                "call_shell".into(),
                "shell".into(),
                json!({
                    "command": "sleep 300 & echo $! > child_pid.txt; wait",
                    "run_in_background": true,
                }),
            )])
        } else {
            Reply::Hang
        }
    });
    let url = serve(h).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let parent = session(&k, &work).await?;
    k.prompt(&parent, "r1", "go").await?;

    let pid = read_pid(&work.join("child_pid.txt")).await?;
    assert!(pid_alive(&pid), "background shell process should be alive");

    until(
        "subagent and nested shell running",
        Duration::from_secs(10),
        || async {
            let parent_tasks = k.tasks(&parent).await?;
            let Some(agent_task) = parent_tasks.first() else {
                return Ok(false);
            };
            let shell_tasks = k.tasks(&agent_task.session_id).await?;
            Ok(agent_task.status == "running"
                && shell_tasks
                    .iter()
                    .any(|t| t.kind == "shell" && t.status == "running"))
        },
    )
    .await?;

    let agent_task = k
        .tasks(&parent)
        .await?
        .into_iter()
        .next()
        .ok_or("no subagent task")?;
    let child_sid = agent_task.session_id.clone();

    assert!(k.cancel_task(&agent_task.id));

    until(
        "subagent and nested shell cancelled",
        Duration::from_secs(10),
        || async {
            let agent_done = k
                .task(&agent_task.id)
                .await?
                .is_some_and(|t| t.status == "cancelled");
            let shells = k.tasks(&child_sid).await?;
            let shell_done = shells
                .iter()
                .any(|t| t.kind == "shell" && t.status == "cancelled");
            Ok(agent_done && shell_done)
        },
    )
    .await?;

    until(
        "nested shell process reaped",
        Duration::from_secs(5),
        || async { Ok(!pid_alive(&pid)) },
    )
    .await?;

    k.shutdown().await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_reaps_background_shell_processes() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let h: Handler = Arc::new(|b| {
        if !has_tool_result(b) {
            Reply::Calls(vec![(
                "call_shell".into(),
                "shell".into(),
                json!({
                    "command": "sleep 300 & echo $! > shutdown_pid.txt; wait",
                    "run_in_background": true,
                }),
            )])
        } else {
            Reply::Text("started".into())
        }
    });
    let url = serve(h).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let sid = session(&k, &work).await?;
    k.prompt(&sid, "r1", "go").await?;

    let pid = read_pid(&work.join("shutdown_pid.txt")).await?;
    assert!(pid_alive(&pid), "background shell process should be alive");

    k.shutdown().await;

    until(
        "shell process reaped on shutdown",
        Duration::from_secs(5),
        || async { Ok(!pid_alive(&pid)) },
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn a_subagent_hitting_a_hanging_provider_fails_releases_its_slot_and_notifies_parent() -> Test
{
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    std::fs::write(work.join("note.txt"), "hello\n")?;

    let hung_attempts = Arc::new(AtomicUsize::new(0));
    let attempts_counter = Arc::clone(&hung_attempts);
    let h: Handler = Arc::new(move |b| {
        if is_activity_call(b) {
            return Reply::Text("searching transcript render code".into());
        }
        if is_parent(b) {
            return if has_tool_result(b) {
                Reply::Text("parent noted".into())
            } else {
                Reply::Calls(vec![
                    (
                        "call_hung".into(),
                        "agent".into(),
                        json!({
                            "description": "hung-child",
                            "prompt": "RUN_HUNG_CHILD",
                            "run_in_background": true,
                        }),
                    ),
                    (
                        "call_good".into(),
                        "agent".into(),
                        json!({
                            "description": "good-child",
                            "prompt": "RUN_GOOD_CHILD",
                            "run_in_background": true,
                        }),
                    ),
                ])
            };
        }
        let msgs = b["messages"].to_string();
        if msgs.contains("RUN_HUNG_CHILD") {
            if !has_tool_result(b) {
                Reply::Calls(vec![(
                    "call_read".into(),
                    "read".into(),
                    json!({"path": "note.txt"}),
                )])
            } else {
                let attempt = attempts_counter.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    Reply::Status {
                        status: 503,
                        retry_after: 0,
                    }
                } else {
                    Reply::Hang
                }
            }
        } else {
            Reply::Text("good-child-answer".into())
        }
    });

    let url = serve(h).await?;
    let mut c = cfg(&data, &url);
    c.idle = Duration::from_millis(200);
    c.max_agents = Some(1);
    c.activity = true;
    let k = Kernel::open(&data, c)?;
    let parent = session(&k, &work).await?;

    let activity_log: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let log_sink = Arc::clone(&activity_log);
    let mut rx = k.subscribe();
    let collector = tokio::spawn(async move {
        while let Ok(sig) = rx.recv().await {
            if let Signal::Live {
                session_id,
                kind,
                data,
                ..
            } = sig
                && kind == ACTIVITY
            {
                let text = data["text"].as_str().unwrap_or_default().to_owned();
                if let Ok(mut guard) = log_sink.lock() {
                    guard.push((session_id, text));
                }
            }
        }
    });

    k.prompt(&parent, "r1", "go").await?;

    until(
        "both subagents settled and parent notified",
        Duration::from_secs(20),
        || async {
            let tasks = k.tasks(&parent).await?;
            if tasks.len() != 2 || !tasks.iter().all(plasma_kernel::Task::done) {
                return Ok(false);
            }
            let delivered = notes(&k, &parent).await?.join("\n");
            Ok(delivered.contains("hung-child") && delivered.contains("good-child-answer"))
        },
    )
    .await?;

    let tasks = k.tasks(&parent).await?;
    let hung = tasks
        .iter()
        .find(|t| t.title == "hung-child")
        .ok_or("missing hung-child task")?;
    let good = tasks
        .iter()
        .find(|t| t.title == "good-child")
        .ok_or("missing good-child task")?;

    assert_eq!(hung.status, "failed", "{hung:?}");
    assert!(
        hung.error.as_deref().is_some_and(|e| {
            let lower = e.to_ascii_lowercase();
            lower.contains("provider sent nothing")
                || lower.contains("timed out")
                || lower.contains("timeout")
        }),
        "expected timeout error, got {:?}",
        hung.error
    );
    let total_attempts = hung_attempts.load(Ordering::SeqCst);
    assert!(
        (2..=3).contains(&total_attempts),
        "expected bounded attempts (2..=3), got {total_attempts}"
    );
    assert_eq!(good.status, "completed", "{good:?}");
    assert_eq!(good.result.as_deref(), Some("good-child-answer"));

    let hung_events = k.reader().await?.aggregate(&hung.session_id)?;
    let retries: Vec<_> = hung_events
        .iter()
        .filter(|e| e.kind == kind::STEP_RETRYING)
        .collect();
    assert!(
        !retries.is_empty() && retries.len() <= 2,
        "expected 1..=2 retry events, got {retries:?}"
    );

    let child_activity: Vec<String> = activity_log
        .lock()
        .map_err(|_| "poisoned")?
        .iter()
        .filter(|(sid, _)| sid == &hung.session_id)
        .map(|(_, text)| text.clone())
        .collect();
    assert_eq!(
        child_activity.last().map(String::as_str),
        Some(""),
        "activity must be cleared on retry and turn end: {child_activity:?}"
    );
    assert!(
        child_activity.iter().filter(|t| t.is_empty()).count() >= 3,
        "expected clear_activity on turn start, retry, and turn end: {child_activity:?}"
    );

    collector.abort();
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_pending_task_completes_when_its_child_already_has_a_turn() -> Test {
    let tmp = tempfile::tempdir()?;
    let url = serve(Arc::new(|b| {
        if is_parent(b) && !has_tool_result(b) {
            return Reply::Calls((1..=2).map(|i| (
                format!("call_{i}"), "agent".into(),
                json!({"description": "child", "prompt": "do assigned work", "run_in_background": true}),
            )).collect());
        }
        if is_parent(b) || is_activity_call(b) {
            return Reply::Text("noted".into());
        }
        if !b["messages"].to_string().contains("operator message") {
            return Reply::Hang;
        }
        if !has_tool_result(b) {
            return Reply::Calls(vec![("q".into(), "question".into(), json!({"questions":[{"question":"continue?"}]}))]);
        }
        if b["messages"].to_string().contains("do assigned work") {
            Reply::Text("task result".into())
        } else {
            Reply::Text("operator result".into())
        }
    })).await?;
    let mut c = cfg(tmp.path(), &url);
    c.max_agents = Some(1);
    let k = Kernel::open(&tmp.path().join("data"), c)?;
    let parent = session(&k, tmp.path()).await?;
    k.prompt(&parent, "spawn", "delegate").await?;
    let limit = Duration::from_secs(5);
    until("two tasks", limit, || async {
        Ok(k.tasks(&parent).await?.len() == 2)
    })
    .await?;
    let tasks = k.tasks(&parent).await?;
    let active = tasks
        .iter()
        .find(|t| t.status == "running")
        .ok_or("no running task")?;
    let pending = tasks
        .iter()
        .find(|t| t.status == "pending")
        .ok_or("no pending task")?;
    let child = &pending.session_id;
    k.prompt(child, "operator", "operator message").await?;
    until("operator question", limit, || async {
        Ok(!k.questions_for(child).await?.is_empty())
    })
    .await?;
    let q = k.questions_for(child).await?.remove(0).question;
    assert!(k.cancel_task(&active.id));
    let rid = format!("task:{}:{}", pending.id, pending.attempt);
    until("task prompt admitted", limit, || async {
        Ok(k.input(child, &rid)
            .await?
            .is_some_and(|r| r["admission"].is_string()))
    })
    .await?;
    assert!(k.reply(&q.id, plasma_kernel::Reply::Answer(json!("yes"))));
    until("child idle", limit, || async { Ok(!k.running(child)) }).await?;
    let receipt = k.input(child, &rid).await?.ok_or("missing task input")?;
    assert_eq!(receipt["state"], "consumed");
    until("task completion", limit, || async {
        Ok(k.task(&pending.id).await?.is_some_and(|t| t.done()))
    })
    .await?;
    assert_eq!(receipt["admission"], "queued", "{receipt}");
    let done = k.task(&pending.id).await?.ok_or("missing task")?;
    assert_eq!(done.result.as_deref(), Some("task result"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_looping_subagent_fails_at_the_step_limit_and_notifies_parent() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    std::fs::write(work.join("note.txt"), "ok\n")?;

    let call_seq = Arc::new(AtomicUsize::new(0));
    let seq = Arc::clone(&call_seq);
    let h: Handler = Arc::new(move |b| {
        if is_parent(b) {
            return if has_tool_result(b) {
                Reply::Text("parent noted".into())
            } else {
                Reply::Calls(vec![(
                    "call_looper".into(),
                    "agent".into(),
                    json!({
                        "description": "looper",
                        "prompt": "keep reading forever",
                        "run_in_background": true,
                    }),
                )])
            };
        }
        let n = seq.fetch_add(1, Ordering::SeqCst);
        Reply::Calls(vec![(
            format!("call_read_{n}"),
            "read".into(),
            json!({"path": "note.txt"}),
        )])
    });

    let url = serve(h).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let parent = session(&k, &work).await?;
    k.prompt(&parent, "r1", "go").await?;

    until(
        "looping subagent failed and parent notified",
        Duration::from_secs(30),
        || async {
            let tasks = k.tasks(&parent).await?;
            let Some(t) = tasks.first() else {
                return Ok(false);
            };
            if !t.done() {
                return Ok(false);
            }
            let delivered = notes(&k, &parent).await?.join("\n");
            Ok(delivered.contains("200-step limit"))
        },
    )
    .await?;

    let task = k
        .tasks(&parent)
        .await?
        .into_iter()
        .next()
        .ok_or("missing looper task")?;
    assert_eq!(task.status, "failed", "{task:?}");
    assert!(
        task.error
            .as_deref()
            .is_some_and(|e| e.contains("200-step limit")),
        "{:?}",
        task.error
    );
    assert_eq!(call_seq.load(Ordering::SeqCst), 200);

    k.shutdown().await;
    Ok(())
}
