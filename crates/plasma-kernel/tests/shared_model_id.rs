//! Two providers that serve the same model id stay distinct: the provider a session
//! was given is the one that gets its requests, across restarts and children.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Auth, Discovery, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Test = Result<(), Box<dyn std::error::Error>>;
type Routes = Arc<Mutex<Vec<String>>>;

async fn request(socket: &mut TcpStream) -> std::io::Result<(String, Value)> {
    let mut buf = Vec::new();
    loop {
        let mut chunk = [0; 8192];
        let n = socket.read(&mut chunk).await?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
        let head = String::from_utf8_lossy(&buf).into_owned();
        let Some(end) = head.find("\r\n\r\n") else {
            continue;
        };
        let len = head[..end]
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")?
                    .trim()
                    .parse::<usize>()
                    .ok()
            })
            .unwrap_or(0);
        if buf.len() >= end + 4 + len {
            let route = head.lines().next().unwrap_or_default().to_owned();
            return Ok((route, serde_json::from_slice(&buf[end + 4..end + 4 + len])?));
        }
    }
}

async fn serve(delegate: bool) -> std::io::Result<(std::net::SocketAddr, Routes)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let routes: Routes = Arc::default();
    let seen = Arc::clone(&routes);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let Ok((route, body)) = request(&mut socket).await else {
                continue;
            };
            let provider = route.split('/').nth(1).unwrap_or_default().to_owned();
            if let Ok(mut r) = seen.lock() {
                r.push(format!(
                    "{provider} {}",
                    body["model"].as_str().unwrap_or("?")
                ));
            }
            let last = body["messages"]
                .as_array()
                .and_then(|m| m.last())
                .cloned()
                .unwrap_or_default();
            let (delta, finish) = if delegate
                && last["content"]
                    .as_str()
                    .is_some_and(|s| s == "delegate" || s.starts_with("delegate\n<plasma-state "))
            {
                let args = json!({"description": "kid", "prompt": "child work"});
                (
                    json!({"tool_calls": [{
                        "index": 0, "id": "call_kid", "type": "function",
                        "function": {"name": "agent", "arguments": args.to_string()}
                    }]}),
                    "tool_calls",
                )
            } else {
                (json!({"content": "ok"}), "stop")
            };
            let data = json!({"choices": [{"index": 0, "delta": delta}]});
            let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
            let res = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {data}\n\ndata: {end}\n\ndata: [DONE]\n\n"
            );
            let _ = socket.write_all(res.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    Ok((addr, routes))
}

fn provider(name: &str, addr: std::net::SocketAddr) -> Provider {
    Provider {
        name: name.into(),
        wire: Wire::OpenaiChat,
        base_url: format!("http://{addr}/{name}/v1"),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "gpt-5.5".into(),
            wire: Some(Wire::OpenaiChat),
            ..Model::default()
        }],
        reasoning: Reasoning {
            discovery: Discovery::None,
            ..Reasoning::default()
        },
    }
}

fn config(tmp: &std::path::Path, addr: std::net::SocketAddr) -> Config {
    let mut cfg = Config::new(
        vec![provider("chatgpt", addr), provider("gateway", addr)],
        tmp.join("cred"),
    );
    cfg.model = Some("chatgpt/gpt-5.5".into());
    cfg
}

async fn finished(k: &Kernel, sid: &str, turns: usize) -> Test {
    let mut signals = k.subscribe();
    let mut done = 0;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Signal::Durable(e) = signals.recv().await?
                && e.aggregate_id == sid
                && e.kind == kind::TURN_FINISHED
            {
                done += 1;
                if done == turns {
                    return Ok::<(), tokio::sync::broadcast::error::RecvError>(());
                }
            }
        }
    })
    .await??;
    Ok(())
}

async fn turn(k: &Kernel, sid: &str, id: &str, text: &str) -> Test {
    let wait = finished(k, sid, 1);
    k.prompt(sid, id, text).await?;
    wait.await
}

fn seen(routes: &Routes) -> Vec<String> {
    routes.lock().map(|r| r.clone()).unwrap_or_default()
}

#[tokio::test]
async fn the_picked_provider_gets_the_requests_and_keeps_them_across_a_restart() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (addr, routes) = serve(false).await?;

    let k = Kernel::open(&data, config(tmp.path(), addr))?;
    let sid = k
        .create(NewSession {
            title: "pick".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let (_, chosen) = k
        .select_model_for(Some(&sid), Some("gateway/gpt-5.5"), None)
        .await?;
    assert!(chosen.is_some_and(|m| m.starts_with("gateway/gpt-5.5")));
    turn(&k, &sid, "r1", "one").await?;
    assert_eq!(seen(&routes), ["gateway gpt-5.5"]);
    k.shutdown().await;

    let k = Kernel::open(&data, config(tmp.path(), addr))?;
    let stored = k.reader().await?.session(&sid)?.val.and_then(|s| s.model);
    assert!(stored.is_some_and(|m| m.starts_with("gateway/gpt-5.5")));
    assert!(
        k.model_selection()?
            .1
            .is_some_and(|m| m.starts_with("gateway/gpt-5.5"))
    );
    turn(&k, &sid, "r2", "two").await?;
    let fresh = k
        .create(NewSession {
            title: "fresh".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    turn(&k, &fresh, "r3", "three").await?;
    assert_eq!(seen(&routes), ["gateway gpt-5.5"; 3]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_child_runs_on_its_parents_provider() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (addr, routes) = serve(true).await?;

    let k = Kernel::open(&data, config(tmp.path(), addr))?;
    let sid = k
        .create(NewSession {
            title: "parent".into(),
            directory: work.display().to_string(),
            model: Some("gateway/gpt-5.5".into()),
            ..NewSession::default()
        })
        .await?;
    turn(&k, &sid, "r1", "delegate").await?;
    let routes = seen(&routes);
    assert!(routes.len() >= 3, "{routes:?}");
    assert!(routes.iter().all(|r| r == "gateway gpt-5.5"), "{routes:?}");
    k.shutdown().await;
    Ok(())
}
