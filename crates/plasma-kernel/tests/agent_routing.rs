use std::time::Duration;

use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Auth, Discovery, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Test = Result<(), Box<dyn std::error::Error>>;

async fn request(socket: &mut TcpStream) -> std::io::Result<(String, Value)> {
    let mut buf = Vec::new();
    loop {
        let mut chunk = [0; 8192];
        let n = socket.read(&mut chunk).await?;
        assert_ne!(n, 0, "request ended before its body");
        buf.extend_from_slice(&chunk[..n]);
        let headers = String::from_utf8_lossy(&buf);
        if let Some(end) = headers.find("\r\n\r\n") {
            let len = headers[..end]
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")?
                        .trim()
                        .parse::<usize>()
                        .ok()
                })
                .ok_or_else(|| std::io::Error::other("missing content length"))?;
            let start = end + 4;
            if buf.len() >= start + len {
                let route = headers.lines().next().unwrap_or_default().to_owned();
                return Ok((route, serde_json::from_slice(&buf[start..start + len])?));
            }
        }
    }
}

fn provider(name: &str, addr: std::net::SocketAddr, model: &str) -> Provider {
    Provider {
        name: name.into(),
        wire: Wire::OpenaiChat,
        base_url: format!("http://{addr}/{name}/v1"),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: model.into(),
            ..Model::default()
        }],
        reasoning: Reasoning {
            discovery: Discovery::None,
            ..Reasoning::default()
        },
    }
}

fn delegate(index: usize, id: &str, prompt: &str, model: &str) -> Value {
    let args = json!({"description": id, "prompt": prompt, "model": model});
    json!({
        "index": index, "id": id, "type": "function",
        "function": {"name": "agent", "arguments": args.to_string()}
    })
}

const PARENT: &str = "primary/gpt-5.1#medium";

async fn replay(
    left_choice: &str,
    right_choice: &str,
    right_route: &'static str,
    right_model: &'static str,
    right_effort: &'static str,
    right_selection: &str,
) -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let calls = vec![
        delegate(0, "call_left", "Compute 2 + 3", left_choice),
        delegate(1, "call_right", "Compute 4 + 5", right_choice),
    ];
    let replay_task = tokio::spawn(async move {
        let mut seen = [false; 4];
        while !seen.iter().all(|s| *s) {
            let (mut socket, _) = listener.accept().await?;
            let (route, body) = request(&mut socket).await?;
            if route.contains("/responses") {
                socket
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                    )
                    .await?;
                socket.shutdown().await?;
                continue;
            }
            let messages = body["messages"]
                .as_array()
                .ok_or_else(|| std::io::Error::other("missing messages"))?;
            let last = messages
                .last()
                .ok_or_else(|| std::io::Error::other("missing last message"))?;
            // Match children by their prompts, never by socket arrival order.
            let content = last["content"]
                .as_str()
                .map(|s| s.split("\n<plasma-state ").next().unwrap_or(s));
            let (i, provider, model, effort, delta, finish) = match content {
                Some("Delegate both sums") => (
                    0,
                    "primary",
                    "gpt-5.1",
                    "medium",
                    json!({"tool_calls": calls}),
                    "tool_calls",
                ),
                Some("Compute 2 + 3") => (
                    1,
                    "primary",
                    "gpt-5.1",
                    "medium",
                    json!({"content": "5"}),
                    "stop",
                ),
                Some("Compute 4 + 5") => (
                    2,
                    right_route,
                    right_model,
                    right_effort,
                    json!({"content": "9"}),
                    "stop",
                ),
                _ => {
                    for (id, result) in [("call_left", "5"), ("call_right", "9")] {
                        assert!(
                            messages.iter().any(|m| {
                                m["role"] == "tool"
                                    && m["tool_call_id"] == id
                                    && m["content"]
                                        .as_str()
                                        .map(|s| s.split("\n<plasma-state ").next().unwrap_or(s))
                                        == Some(result)
                            }),
                            "missing result for {id}: {messages:?}"
                        );
                    }
                    (
                        3,
                        "primary",
                        "gpt-5.1",
                        "medium",
                        json!({"content": "5 and 9"}),
                        "stop",
                    )
                }
            };
            assert!(!seen[i], "duplicate request: {body}");
            seen[i] = true;
            assert_eq!(
                route,
                format!("POST /{provider}/v1/chat/completions HTTP/1.1")
            );
            assert_eq!(body["model"], model);
            assert_eq!(body["reasoning_effort"], effort);
            let data = json!({"choices": [{"index": 0, "delta": delta}]});
            let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {data}\n\ndata: {end}\n\ndata: [DONE]\n\n"
            );
            socket.write_all(response.as_bytes()).await?;
            socket.shutdown().await?;
        }
        assert_eq!(seen, [true; 4]);
        Ok::<(), std::io::Error>(())
    });

    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir(&work)?;
    let mut cfg = Config::new(
        vec![
            provider("primary", addr, "gpt-5.1"),
            provider("alternate", addr, "gpt-5-mini"),
        ],
        tmp.path().join("cred"),
    );
    cfg.model = Some("alternate/gpt-5-mini#high".into());
    let kernel = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = kernel
        .create(NewSession {
            title: "route children".into(),
            directory: work.display().to_string(),
            model: Some(PARENT.into()),
            ..NewSession::default()
        })
        .await?;
    let mut signals = kernel.subscribe();
    kernel.prompt(&sid, "replay", "Delegate both sums").await?;
    tokio::time::timeout(Duration::from_secs(10), replay_task).await???;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Signal::Durable(e) = signals.recv().await?
                && e.aggregate_id == sid
                && e.kind == kind::TURN_FINISHED
            {
                return Ok::<(), tokio::sync::broadcast::error::RecvError>(());
            }
        }
    })
    .await??;

    let tasks = kernel.tasks(&sid).await?;
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    assert_ne!(tasks[0].session_id, tasks[1].session_id);
    for (title, result, model) in [
        ("call_left", "5", PARENT),
        ("call_right", "9", right_selection),
    ] {
        let task = tasks
            .iter()
            .find(|t| t.title == title)
            .ok_or("missing child task")?;
        assert_eq!(task.parent_id, sid);
        assert_eq!(task.status, "completed", "{task:?}");
        assert_eq!(task.result.as_deref(), Some(result));
        assert_eq!(task.model.as_deref(), Some(model));
        assert!(!task.background);
    }
    kernel.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn inherit_tier_keeps_the_parent_model_and_configured_model_overrides_it() -> Test {
    replay(
        "inherit",
        "alternate/gpt-5-mini#low",
        "alternate",
        "gpt-5-mini",
        "low",
        "alternate/gpt-5-mini#low",
    )
    .await
}

#[tokio::test]
async fn unlisted_gateway_model_on_configured_provider_overrides_the_parent() -> Test {
    replay(
        "inherit",
        "alternate/openai/gpt-5.2#low",
        "alternate",
        "openai/gpt-5.2",
        "low",
        "alternate/openai/gpt-5.2#low",
    )
    .await
}
