//! Multi-agent shared checklist (`todo`) end to end: a lead sets a 3-step plan,
//! spawns two named scouts in parallel, each marks its assigned step `done`
//! concurrently without clobbering the other, and the root log retains every
//! owner and status cleanly.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plasma_kernel::skills::Scan;
use plasma_kernel::todo::{TodoStatus, items};
use plasma_kernel::{Config, Kernel, NewSession, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Test = Result<(), Box<dyn std::error::Error>>;
type Seen = Arc<Mutex<Vec<Value>>>;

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

fn calls(list: &[(&str, &str, Value)]) -> String {
    let tc: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(idx, (id, name, args))| {
            json!({
                "index": idx,
                "id": id,
                "type": "function",
                "function": {"name": name, "arguments": args.to_string()}
            })
        })
        .collect();
    [
        frame(&json!({"choices":[{"index":0,"delta":{"tool_calls":tc}}]})),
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

fn is_lead(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"))
}

fn tool_results(body: &Value) -> usize {
    body["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

fn reply(body: &Value) -> String {
    if is_lead(body) {
        return match tool_results(body) {
            0 => calls(&[(
                "call_plan",
                "todo",
                json!({
                    "steps": [
                        { "title": "Audit API routes", "status": "in_progress" },
                        { "title": "Audit TUI layout", "status": "in_progress" },
                        { "title": "Ship release", "status": "pending", "owner": "lead" }
                    ]
                }),
            )]),
            1 => calls(&[
                (
                    "call_api",
                    "agent",
                    json!({"description": "api", "name": "api-scout", "prompt": "step 1"}),
                ),
                (
                    "call_tui",
                    "agent",
                    json!({"description": "tui", "name": "tui-scout", "prompt": "step 2"}),
                ),
            ]),
            3 => calls(&[(
                "call_ship",
                "todo",
                json!({ "step": "3", "status": "done" }),
            )]),
            _ => text("all done"),
        };
    }
    let msg = body["messages"].to_string();
    let step = if msg.contains("step 1") { "1" } else { "2" };
    match tool_results(body) {
        0 => calls(&[(
            "call_done",
            "todo",
            json!({ "step": step, "status": "done" }),
        )]),
        _ => text("slice complete"),
    }
}

async fn provider(seen: Seen) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                continue;
            };
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let Some(body) = request_body(&mut sock).await else {
                    return;
                };
                let out = reply(&body);
                if let Ok(mut s) = seen.lock() {
                    s.push(body);
                }
                let _ = sock.write_all(HEAD.as_bytes()).await;
                let _ = sock.write_all(out.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    Ok(url)
}

fn no_skills(_: &Path) -> Scan {
    Scan::default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_teammates_update_shared_todo_list_without_lost_writes() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let seen: Seen = Arc::default();
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: provider(Arc::clone(&seen)).await?,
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
            title: "lead".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.prompt(&sid, "r1", "coordinate the team").await?;

    let deadline = Instant::now() + Duration::from_secs(20);
    let list = loop {
        let reader = k.reader().await?;
        let log = reader.aggregate_of(&sid, &[kind::TODO_UPDATED])?;
        let cur = items(&log);
        drop(reader);
        if (cur.len() == 3 && cur.iter().all(|i| i.status == TodoStatus::Done))
            || Instant::now() > deadline
        {
            break cur;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    k.shutdown().await;

    assert_eq!(list.len(), 3, "{list:?}");
    assert_eq!(list[0].title, "Audit API routes");
    assert_eq!(list[0].status, TodoStatus::Done);
    assert_eq!(list[0].owner.as_deref(), Some("api-scout"));
    assert_eq!(list[1].title, "Audit TUI layout");
    assert_eq!(list[1].status, TodoStatus::Done);
    assert_eq!(list[1].owner.as_deref(), Some("tui-scout"));
    assert_eq!(list[2].title, "Ship release");
    assert_eq!(list[2].status, TodoStatus::Done);
    assert_eq!(list[2].owner.as_deref(), Some("lead"));
    Ok(())
}
