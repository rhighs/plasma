//! The team board end to end: a lead starts a named background scout, the
//! scout posts to `@lead` and reads the board back, and the post wakes the
//! lead without any polling.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plasma_kernel::skills::Scan;
use plasma_kernel::{Config, Kernel, NewSession};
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

fn call(id: &str, name: &str, args: &Value) -> String {
    let c = json!({"index": 0, "id": id, "type": "function",
        "function": {"name": name, "arguments": args.to_string()}});
    [
        frame(&json!({"choices":[{"index":0,"delta":{"tool_calls":[c]}}]})),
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
        if tool_results(body) == 0 {
            return call(
                "call_spawn",
                "agent",
                &json!({"description": "scout", "name": "scout", "prompt": "scout it", "run_in_background": true}),
            );
        }
        return text("noted");
    }
    match tool_results(body) {
        0 => call(
            "call_post",
            "board",
            &json!({"action": "post", "text": "found the bug in a.rs", "to": ["lead"], "channel": "bugs"}),
        ),
        1 => call(
            "call_read",
            "board",
            &json!({"action": "read", "channel": "bugs"}),
        ),
        _ => text("done"),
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

fn mentions(body: &Value, needle: &str) -> bool {
    body["messages"].to_string().contains(needle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scout_post_to_the_lead_wakes_it_and_reads_back() -> Test {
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
    k.prompt(&sid, "r1", "start the team").await?;
    let post = r##"<board-post n="1" from="scout" to="lead" channel="#bugs">found the bug in a.rs</board-post>"##;
    let deadline = Instant::now() + Duration::from_secs(30);
    let (woke, read_back) = loop {
        let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
        let woke = bodies
            .iter()
            .any(|b| is_lead(b) && mentions(b, "from=\\\"scout\\\""));
        let read_back = bodies
            .iter()
            .any(|b| !is_lead(b) && tool_results(b) == 2 && mentions(b, "found the bug in a.rs"));
        if (woke && read_back) || Instant::now() > deadline {
            break (woke, read_back);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let reader = k.reader().await?;
    let log = reader.aggregate_of(&sid, &[plasma_kernel::kind::BOARD_POSTED])?;
    let posts = plasma_kernel::board::posts(&log);
    drop(reader);
    k.shutdown().await;
    assert!(woke, "the lead never saw the scout's post");
    assert!(read_back, "the scout's read did not return its own post");
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(posts[0].from, "scout");
    assert_eq!(posts[0].to, vec!["lead".to_owned()]);
    assert_eq!(posts[0].channel, "bugs");
    assert_eq!(
        plasma_kernel::board::render(&posts[0]),
        post,
        "the rendered post is what the lead reads"
    );
    Ok(())
}
