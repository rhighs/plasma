use std::collections::HashSet;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

type Err = Box<dyn std::error::Error>;
type Test = Result<(), Err>;

const HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

enum Reply {
    Text(String),
    Calls(Vec<(String, Value)>),
    Hang,
    After(Duration, String),
    Gated(watch::Receiver<bool>, String),
    Held(Arc<Gauge>, String),
}

#[derive(Default)]
struct Gauge {
    open: AtomicUsize,
    peak: AtomicUsize,
}

type Handler = Arc<dyn Fn(&Value) -> Reply + Send + Sync>;
type Seen = Arc<Mutex<Vec<Value>>>;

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

fn call_chunks(cs: &[(String, Value)]) -> Vec<String> {
    let calls: Vec<Value> = cs
        .iter()
        .enumerate()
        .map(|(i, (id, args))| {
            json!({"index": i, "id": id, "type": "function", "function": {"name": "agent", "arguments": args.to_string()}})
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

async fn answer(mut sock: TcpStream, h: Handler, seen: Seen) -> std::io::Result<()> {
    let body: Value = serde_json::from_slice(&read_body(&mut sock).await?)?;
    if let Ok(mut s) = seen.lock() {
        s.push(body.clone());
    }
    let chunks = match h(&body) {
        Reply::Text(t) => text_chunks(&t),
        Reply::Calls(cs) => call_chunks(&cs),
        Reply::After(d, t) => {
            tokio::time::sleep(d).await;
            text_chunks(&t)
        }
        Reply::Gated(mut rx, t) => {
            let _ = rx.wait_for(|open| *open).await;
            text_chunks(&t)
        }
        Reply::Held(g, t) => {
            let open = g.open.fetch_add(1, Ordering::SeqCst) + 1;
            g.peak.fetch_max(open, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(60)).await;
            g.open.fetch_sub(1, Ordering::SeqCst);
            text_chunks(&t)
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

async fn serve(h: Handler) -> std::io::Result<(String, Seen)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            tokio::spawn(answer(sock, Arc::clone(&h), Arc::clone(&log)));
        }
    });
    Ok((url, seen))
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

fn index(b: &Value, pat: &str) -> Option<usize> {
    let s = b["messages"].to_string();
    let i = s.find(pat)? + pat.len();
    s.get(i..i + 3)?.parse().ok()
}

fn launched(b: &Value) -> bool {
    b["messages"]
        .as_array()
        .is_some_and(|m| m.iter().any(|x| x["role"] == "tool"))
}

fn launch(n: usize) -> Reply {
    Reply::Calls(
        (0..n)
            .map(|i| {
                (
                    format!("call_{i:03}"),
                    json!({
                        "description": format!("child-{i:03}"),
                        "prompt": format!("swarm-task-{i:03}"),
                        "run_in_background": true,
                    }),
                )
            })
            .collect(),
    )
}

fn done(i: usize) -> String {
    format!("swarm-done-{i:03}")
}

async fn until<F, Fut>(what: &str, mut f: F) -> Test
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
    tokio::time::timeout(Duration::from_secs(40), wait)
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

async fn delivered(k: &Kernel, sid: &str, n: usize) -> Result<bool, Err> {
    let all = notes(k, sid).await?.join("\n");
    Ok((0..n).all(|i| all.contains(&done(i))))
}

fn parents(seen: &Seen) -> Result<Vec<Value>, Err> {
    let s = seen.lock().map_err(|_| "poisoned")?;
    Ok(s.iter().filter(|b| is_parent(b)).cloned().collect())
}

async fn queued_tasks(k: &Kernel, sid: &str) -> Result<Vec<(String, u64)>, Err> {
    let evs = k.reader().await?.aggregate(sid)?;
    Ok(evs
        .iter()
        .filter(|e| e.kind == kind::PROMPT_QUEUED)
        .filter_map(|e| e.data.pointer("/metadata/tasks")?.as_array())
        .flatten()
        .filter_map(|t| Some((t["id"].as_str()?.to_owned(), t["attempt"].as_u64()?)))
        .collect())
}

async fn exactly_once(k: &Kernel, sid: &str, seen: &Seen, n: usize) -> Test {
    let tasks = k.tasks(sid).await?;
    assert_eq!(tasks.len(), n);
    let all = notes(k, sid).await?.join("\n");
    for t in &tasks {
        let head = format!("task {} \"{}\" ", t.id, t.title);
        assert_eq!(all.matches(&head).count(), 1, "{head}");
    }
    for i in 0..n {
        assert_eq!(all.matches(&done(i)).count(), 1, "{}", done(i));
    }
    assert!(!all.contains("task list"), "{all}");
    let q = queued_tasks(k, sid).await?;
    let ids: HashSet<&(String, u64)> = q.iter().collect();
    assert_eq!((q.len(), ids.len()), (n, n), "{q:?}");
    let last = parents(seen)?.pop().ok_or("no parent request")?;
    let hist = last["messages"].to_string();
    for i in 0..n {
        assert_eq!(hist.matches(&done(i)).count(), 1, "{}", done(i));
    }
    Ok(())
}

fn swarm_handler(n: usize, wait: fn(usize) -> Duration) -> Handler {
    Arc::new(move |b| {
        if is_parent(b) {
            return if launched(b) {
                Reply::Text("noted".into())
            } else {
                launch(n)
            };
        }
        let i = index(b, "swarm-task-").unwrap_or(0);
        Reply::After(wait(i), done(i))
    })
}

async fn swarm(
    n: usize,
    wait: fn(usize) -> Duration,
) -> Result<(Kernel, String, Seen, tempfile::TempDir), Err> {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (url, seen) = serve(swarm_handler(n, wait)).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let sid = session(&k, &work).await?;
    k.prompt(&sid, "r1", "go").await?;
    until("every result", || delivered(&k, &sid, n)).await?;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    Ok((k, sid, seen, tmp))
}

#[tokio::test]
async fn a_burst_of_children_delivers_every_result_once_in_few_wakeups() -> Test {
    let (k, sid, seen, _tmp) = swarm(60, |_| Duration::ZERO).await?;
    exactly_once(&k, &sid, &seen, 60).await?;
    let calls = parents(&seen)?.len();
    assert!(calls <= 6, "{calls} parent model calls");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn staggered_completions_wake_the_parent_a_bounded_number_of_times() -> Test {
    let (k, sid, seen, _tmp) = swarm(60, |i| Duration::from_millis(100 * (i % 30) as u64)).await?;
    exactly_once(&k, &sid, &seen, 60).await?;
    let calls = parents(&seen)?.len();
    assert!(calls <= 8, "{calls} parent model calls");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn long_results_are_clipped_and_messages_stay_bounded() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let h: Handler = Arc::new(|b| {
        if is_parent(b) {
            return if launched(b) {
                Reply::Text("noted".into())
            } else {
                launch(12)
            };
        }
        let i = index(b, "swarm-task-").unwrap_or(0);
        Reply::Text(format!("{} {}", done(i), "x".repeat(9000)))
    });
    let (url, _) = serve(h).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let sid = session(&k, &work).await?;
    k.prompt(&sid, "r1", "go").await?;
    until("every result", || delivered(&k, &sid, 12)).await?;
    let msgs = notes(&k, &sid).await?;
    assert!(msgs.len() >= 2, "{}", msgs.len());
    assert!(msgs.iter().all(|m| m.len() <= 32_000));
    let all = msgs.join("\n");
    for i in 0..12 {
        assert_eq!(all.matches(&done(i)).count(), 1);
    }
    assert_eq!(all.matches("(truncated, 5").count(), 12);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_mid_burst_neither_repeats_nor_drops_a_result() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (open_a, gate_a) = watch::channel(false);
    let (open_b, gate_b) = watch::channel(false);
    let (open_c, gate_c) = watch::channel(false);
    let hung = Arc::new(Mutex::new(false));
    let h: Handler = Arc::new(move |b| {
        if is_parent(b) {
            if !launched(b) {
                return launch(60);
            }
            let wake = b["messages"].to_string().contains("<task-notification>");
            let first = hung
                .lock()
                .is_ok_and(|mut h| wake && !std::mem::replace(&mut *h, true));
            return if first {
                Reply::Hang
            } else {
                Reply::Text("noted".into())
            };
        }
        let i = index(b, "swarm-task-").unwrap_or(0);
        let gate = match i / 20 {
            0 => &gate_a,
            1 => &gate_b,
            _ => &gate_c,
        };
        Reply::Gated(gate.clone(), done(i))
    });
    let (url, seen) = serve(h).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let sid = session(&k, &work).await?;
    k.prompt(&sid, "r1", "go").await?;
    until("every child", || async {
        Ok(k.tasks(&sid).await?.len() == 60)
    })
    .await?;
    open_a.send(true)?;
    until("the first wake", || async {
        Ok(parents(&seen)?
            .iter()
            .any(|b| b["messages"].to_string().contains("<task-notification>")))
    })
    .await?;
    open_b.send(true)?;
    until("the queued note", || async {
        Ok(queued_tasks(&k, &sid).await?.len() >= 40)
    })
    .await?;
    open_c.send(true)?;
    until("every task done", || async {
        Ok(k.tasks(&sid).await?.iter().all(|t| t.done()))
    })
    .await?;
    let (first, queued) = (
        notes(&k, &sid).await?.len(),
        queued_tasks(&k, &sid).await?.len(),
    );
    assert!(
        first >= 1 && queued < 60,
        "{first} delivered, {queued} queued"
    );
    k.shutdown().await;
    drop(k);

    let h: Handler = Arc::new(|_| Reply::Text("noted".into()));
    let (url, seen) = serve(h).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    until("every result", || delivered(&k, &sid, 60)).await?;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    exactly_once(&k, &sid, &seen, 60).await?;
    let calls = parents(&seen)?.len();
    assert!(calls <= 6, "{calls} parent model calls");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_lone_completion_reaches_the_parent_within_the_coalescing_window() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (url, _) = serve(swarm_handler(1, |_| Duration::from_millis(300))).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let sid = session(&k, &work).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    let wait = async {
        let (mut ended, mut told) = (None, None);
        while told.is_none() {
            let Signal::Durable(e) = rx.recv().await? else {
                continue;
            };
            if e.aggregate_id != sid {
                continue;
            }
            if e.kind == kind::TASK_UPDATED && e.data["task"]["status"] == "completed" {
                ended.get_or_insert(Instant::now());
            }
            if e.kind == kind::PROMPT_QUEUED && e.data["metadata"]["source"] == "task" {
                told = Some(Instant::now());
            }
        }
        Ok::<_, Err>((ended, told))
    };
    let (ended, told) = tokio::time::timeout(Duration::from_secs(10), wait).await??;
    let lag = told.zip(ended).map(|(t, e)| t.duration_since(e));
    assert!(lag.is_some_and(|l| l < Duration::from_secs(1)), "{lag:?}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_cap_runs_at_most_that_many_children_and_every_one_completes() -> Test {
    let (cap, n) = (3, 14);
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let gauge = Arc::new(Gauge::default());
    let g = Arc::clone(&gauge);
    let h: Handler = Arc::new(move |b| {
        if is_parent(b) {
            return if launched(b) {
                Reply::Text("noted".into())
            } else {
                launch(n)
            };
        }
        let i = index(b, "swarm-task-").unwrap_or(0);
        Reply::Held(Arc::clone(&g), done(i))
    });
    let (url, _) = serve(h).await?;
    let mut c = cfg(&data, &url);
    c.max_agents = Some(cap);
    let k = Kernel::open(&data, c)?;
    let sid = session(&k, &work).await?;
    k.prompt(&sid, "r1", "go").await?;
    let (running, waiting) = (AtomicUsize::new(0), AtomicUsize::new(0));
    until("every result", || async {
        let tasks = k.tasks(&sid).await?;
        let count = |s: &str| tasks.iter().filter(|t| t.status == s).count();
        running.fetch_max(count("running"), Ordering::SeqCst);
        waiting.fetch_max(count("pending"), Ordering::SeqCst);
        delivered(&k, &sid, n).await
    })
    .await?;
    assert_eq!(
        running.load(Ordering::SeqCst),
        cap,
        "children running at once"
    );
    assert!(waiting.load(Ordering::SeqCst) > 0, "no child read pending");
    assert_eq!(
        gauge.peak.load(Ordering::SeqCst),
        cap,
        "model calls at once"
    );
    let tasks = k.tasks(&sid).await?;
    assert_eq!(tasks.len(), n);
    assert!(tasks.iter().all(|t| t.status == "completed"), "{tasks:?}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_child_cancelled_while_it_waits_for_a_place_never_runs() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (open, gate) = watch::channel(false);
    let h: Handler = Arc::new(move |b| {
        if is_parent(b) {
            return if launched(b) {
                Reply::Text("noted".into())
            } else {
                launch(2)
            };
        }
        let i = index(b, "swarm-task-").unwrap_or(0);
        Reply::Gated(gate.clone(), done(i))
    });
    let (url, seen) = serve(h).await?;
    let mut c = cfg(&data, &url);
    c.max_agents = Some(1);
    let k = Kernel::open(&data, c)?;
    let sid = session(&k, &work).await?;
    k.prompt(&sid, "r1", "go").await?;
    until("one child running and one waiting", || async {
        let tasks = k.tasks(&sid).await?;
        let count = |s: &str| tasks.iter().filter(|t| t.status == s).count();
        Ok(count("running") == 1 && count("pending") == 1)
    })
    .await?;
    let tasks = k.tasks(&sid).await?;
    let waiting = tasks
        .iter()
        .find(|t| t.status == "pending")
        .ok_or("no waiting task")?;
    assert!(k.cancel_task(&waiting.id));
    until("the waiting task cancelled", || async {
        Ok(k.task(&waiting.id)
            .await?
            .is_some_and(|t| t.status == "cancelled"))
    })
    .await?;
    open.send(true)?;
    until("the other task completed", || async {
        Ok(k.tasks(&sid).await?.iter().any(|t| t.status == "completed"))
    })
    .await?;
    let children = seen
        .lock()
        .map_err(|_| "poisoned")?
        .iter()
        .filter(|b| !is_parent(b))
        .count();
    assert_eq!(children, 1, "the cancelled child sent a request");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn running_children_add_no_receivers_to_the_event_bus() -> Test {
    let n = 40;
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (open, gate) = watch::channel(false);
    let h: Handler = Arc::new(move |b| {
        if is_parent(b) {
            return if launched(b) {
                Reply::Text("noted".into())
            } else {
                launch(n)
            };
        }
        let i = index(b, "swarm-task-").unwrap_or(0);
        Reply::Gated(gate.clone(), done(i))
    });
    let (url, seen) = serve(h).await?;
    let k = Kernel::open(&data, cfg(&data, &url))?;
    let base = k.bus_receivers();
    let sid = session(&k, &work).await?;
    k.prompt(&sid, "r1", "go").await?;
    until("every child's request", || async {
        Ok(seen
            .lock()
            .map_err(|_| "poisoned")?
            .iter()
            .filter(|b| !is_parent(b))
            .count()
            == n)
    })
    .await?;
    assert_eq!(k.bus_receivers(), base, "{n} running children");
    open.send(true)?;
    until("every result", || delivered(&k, &sid, n)).await?;
    k.shutdown().await;
    Ok(())
}
