//! Load test, ignored by default: a parent starts a swarm of background
//! subagents against a local provider that answers them all at once, so their
//! reads burst together. Run it under a low descriptor limit (the provider
//! lives in the same process, so it needs about two per child):
//! `cargo test -p plasma-kernel --test swarm --no-run`, then
//! `sh -c 'ulimit -n 700 && exec <test binary> --ignored --nocapture'`.
//! `PLASMA_SWARM` sets the number of children (default 200). The report
//! includes the process CPU time per child, read from `ps`, so run it at two
//! sizes to see whether the cost per child grows with the swarm.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use plasma_kernel::skills::Scan;
use plasma_kernel::{Config, Kernel, NewSession};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Barrier;

type Test = Result<(), Box<dyn std::error::Error>>;

const HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

fn frame(v: &Value) -> String {
    format!("data: {v}\n\n")
}

fn text(t: &str) -> String {
    [
        frame(&json!({"choices":[{"index":0,"delta":{"content":t}}]})),
        frame(&json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .concat()
}

fn spawn_calls(n: usize) -> String {
    let calls: Vec<Value> = (0..n)
        .map(|i| {
            let args = json!({
                "description": format!("child {i}"),
                "prompt": format!("work {i}"),
                "run_in_background": true,
            });
            json!({"index": i, "id": format!("call_{i}"), "type": "function",
                "function": {"name": "agent", "arguments": args.to_string()}})
        })
        .collect();
    [
        frame(&json!({"choices":[{"index":0,"delta":{"tool_calls":calls}}]})),
        frame(&json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .concat()
}

async fn request_body(sock: &mut TcpStream) -> Option<Value> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = sock.read(&mut tmp).await.ok()?;
        buf.extend_from_slice(&tmp[..n]);
        let head = String::from_utf8_lossy(&buf).to_string();
        if let Some(end) = head.find("\r\n\r\n") {
            let len = head[..end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                return serde_json::from_slice(&buf[end + 4..end + 4 + len]).ok();
            }
        }
        if n == 0 {
            return None;
        }
    }
}

async fn provider(n: usize) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let spawned = Arc::new(AtomicBool::new(false));
    let together = Arc::new(Barrier::new(n));
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                continue;
            };
            let spawned = Arc::clone(&spawned);
            let together = Arc::clone(&together);
            tokio::spawn(async move {
                let Some(body) = request_body(&mut sock).await else {
                    return;
                };
                let is_parent = body["tools"]
                    .as_array()
                    .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"));
                let reply = if is_parent && !spawned.swap(true, Ordering::SeqCst) {
                    spawn_calls(n)
                } else if is_parent {
                    text("noted")
                } else {
                    let _ = tokio::time::timeout(Duration::from_secs(10), together.wait()).await;
                    text("done")
                };
                let _ = sock.write_all(HEAD.as_bytes()).await;
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    Ok(url)
}

fn cpu() -> Duration {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "cputime=", "-p", &pid])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let secs = out
        .split(':')
        .filter_map(|p| p.parse::<f64>().ok())
        .fold(0.0, |acc, p| acc * 60.0 + p);
    Duration::from_secs_f64(secs)
}

fn no_skills(_: &Path) -> Scan {
    Scan::default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "load test; run under a low `ulimit -n`"]
async fn a_swarm_settles_every_child_under_descriptor_pressure() -> Test {
    let n: usize = std::env::var("PLASMA_SWARM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: provider(n).await?,
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m1".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let mut cfg = Config::new(vec![provider], data.join("cred"));
    cfg.model = Some("fake/m1".into());
    cfg.skill_load = no_skills;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "swarm".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let (stop, peak) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicUsize::new(0)),
    );
    let sampler = {
        let (stop, peak) = (Arc::clone(&stop), Arc::clone(&peak));
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let open = std::fs::read_dir("/dev/fd").map_or(0, Iterator::count);
                peak.fetch_max(open, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let (started, cpu0) = (Instant::now(), cpu());
    k.prompt(&sid, "r1", "start the swarm").await?;
    let deadline = started + Duration::from_secs(180);
    let tasks = loop {
        let tasks = k.tasks(&sid).await?;
        if (tasks.len() == n && tasks.iter().all(plasma_kernel::Task::done))
            || Instant::now() > deadline
        {
            break tasks;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let mut by_status: BTreeMap<&str, usize> = BTreeMap::new();
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    for t in &tasks {
        *by_status.entry(t.status.as_str()).or_default() += 1;
        if let Some(e) = &t.error {
            *errors.entry(e.chars().take(80).collect()).or_default() += 1;
        }
    }
    let running = k
        .reader()
        .await?
        .sessions()?
        .val
        .iter()
        .filter(|s| s.parent_id.is_some() && s.status == "running")
        .count();
    let cpu = cpu().saturating_sub(cpu0);
    stop.store(true, Ordering::Relaxed);
    sampler.join().map_err(|_| "sampler panicked")?;
    println!(
        "children {n}: {} tasks in {:?}, by status {by_status:?}, sessions still running {running}, peak descriptors {}, cpu {cpu:?} ({:.1} ms per child)",
        tasks.len(),
        started.elapsed(),
        peak.load(Ordering::Relaxed),
        cpu.as_secs_f64() * 1000.0 / n as f64
    );
    for (e, c) in &errors {
        println!("  {c} x {e}");
    }
    k.shutdown().await;
    assert!(
        tasks.iter().all(plasma_kernel::Task::done) && running == 0,
        "tasks left running"
    );
    Ok(())
}
