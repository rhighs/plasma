use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::{
    Admission, Config, Error, Kernel, NewSession, Signal, ToolCall, ToolFuture, ToolOutput, Tools,
    kind,
};
use plasma_provider::{Auth, Cell, Model, Price, Tool, Wire};
use plasma_store::Event;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Notify, broadcast};

type Test = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

struct Script {
    chunks: Vec<String>,
    hang: bool,
}

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text(t: &str) -> Script {
    Script {
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
            chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn tool(id: &str, args: &str) -> Script {
    Script {
        chunks: vec![
            chunk(
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":"echo","arguments":args}}]}}]}),
            ),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn hang(partial: &[&str]) -> Script {
    Script {
        chunks: partial
            .iter()
            .map(|t| chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})))
            .collect(),
        hang: true,
    }
}

/// Serves one script per connection, in order, and records each request body.
async fn serve(scripts: Vec<Script>) -> std::io::Result<(String, Arc<Mutex<Vec<Value>>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    tokio::spawn(async move {
        for s in scripts {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 8192];
            let body = loop {
                let Ok(n) = sock.read(&mut tmp).await else {
                    return;
                };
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
                        break buf[end + 4..end + 4 + len].to_vec();
                    }
                }
                if n == 0 {
                    return;
                }
            };
            if let (Ok(v), Ok(mut b)) = (serde_json::from_slice(&body), seen.lock()) {
                b.push(v);
            }
            if sock.write_all(SSE_HEAD.as_bytes()).await.is_err() {
                return;
            }
            for c in s.chunks {
                if sock.write_all(c.as_bytes()).await.is_err() {
                    return;
                }
            }
            let _ = sock.flush().await;
            if s.hang {
                tokio::spawn(async move {
                    let _sock = sock;
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                });
            } else {
                let _ = sock.shutdown().await;
            }
        }
    });
    Ok((url, bodies))
}

struct Echo {
    gate: Option<Arc<Notify>>,
}

impl Tools for Echo {
    fn list(&self) -> Vec<Tool> {
        vec![Tool {
            name: "echo".into(),
            description: "Echo the input.".into(),
            schema: json!({"type": "object"}),
        }]
    }

    fn call(&self, call: ToolCall) -> ToolFuture {
        let gate = self.gate.clone();
        Box::pin(async move {
            if let Some(g) = gate {
                g.notified().await;
            }
            ToolOutput {
                output: format!("echo {}", call.input),
                is_error: false,
            }
        })
    }
}

fn cfg(dir: &Path, url: &str) -> Config {
    let price = Price {
        input: 1.0,
        output: 2.0,
        ..Price::default()
    };
    let cell = Cell {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: url.into(),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![
            Model {
                id: "m1".into(),
                price: Some(price),
            },
            Model {
                id: "m2".into(),
                price: None,
            },
        ],
    };
    let mut cfg = Config::new(vec![cell], dir.join("cred"));
    cfg.model = Some("fake/m1".into());
    cfg
}

fn open(dir: &Path, url: &str, gate: Option<Arc<Notify>>) -> Result<Kernel, Error> {
    Kernel::open(dir, cfg(dir, url), Arc::new(Echo { gate }))
}

async fn session(k: &Kernel) -> Result<String, Error> {
    k.create(NewSession {
        title: "t".into(),
        directory: "/tmp".into(),
        ..NewSession::default()
    })
    .await
}

async fn until(
    rx: &mut broadcast::Receiver<Signal>,
    want: &str,
) -> Result<Signal, Box<dyn std::error::Error>> {
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(s) => {
                    let k = match &s {
                        Signal::Durable(e) => e.kind.as_str(),
                        Signal::Live { kind, .. } => kind,
                    };
                    if k == want {
                        return Ok(s);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => return Err(e),
            }
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await??)
}

async fn events(k: &Kernel, sid: &str) -> Result<Vec<Event>, Error> {
    Ok(k.reader().await?.aggregate(sid)?)
}

fn of<'a>(evs: &'a [Event], kind: &str) -> Vec<&'a Event> {
    evs.iter().filter(|e| e.kind == kind).collect()
}

fn texts(msgs: &[plasma_kernel::Message]) -> Vec<(String, String)> {
    msgs.iter()
        .flat_map(|m| {
            m.parts.iter().filter(|p| p.kind == "text").map(|p| {
                (
                    m.role.clone(),
                    p.data["text"].as_str().unwrap_or_default().to_owned(),
                )
            })
        })
        .collect()
}

#[tokio::test]
async fn a_prompt_runs_one_turn_and_counts_usage_once() -> Test {
    let dir = tempfile::tempdir()?;
    let (url, _) = serve(vec![text("Hello")]).await?;
    let k = open(dir.path(), &url, None)?;
    let sid = session(&k).await?;
    let mut rx = k.subscribe();
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Started);
    until(&mut rx, kind::PART_DELTA).await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    let order: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        order,
        [
            kind::SESSION_CREATED,
            kind::PROMPT_QUEUED,
            kind::MESSAGE_CREATED,
            kind::MESSAGE_PART_UPDATED,
            kind::TURN_STARTED,
            kind::SESSION_UPDATED,
            kind::STEP_STARTED,
            kind::MESSAGE_CREATED,
            kind::MESSAGE_PART_UPDATED,
            kind::STEP_FINISHED,
            kind::TURN_FINISHED,
            kind::SESSION_UPDATED,
        ]
    );
    let usage: Vec<&Event> = evs
        .iter()
        .filter(|e| e.data.get("usage").is_some())
        .collect();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].data["usage"]["input"], 10);
    assert_eq!(usage[0].data["usage"]["output"], 3);
    let cost = usage[0].data["cost"].as_f64().ok_or("no cost")?;
    assert!((cost - 16.0 / 1_000_000.0).abs() < 1e-12, "{cost}");
    assert_eq!(of(&evs, kind::TURN_FINISHED)[0].data["reason"], "stop");

    let r = k.reader().await?;
    assert_eq!(
        texts(&r.messages(&sid)?.val),
        [
            ("user".into(), "hi".into()),
            ("assistant".into(), "Hello".into())
        ]
    );
    assert_eq!(r.session(&sid)?.val.map(|s| s.status), Some("idle".into()));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn tool_calls_loop_until_the_model_stops() -> Test {
    let dir = tempfile::tempdir()?;
    let (url, bodies) = serve(vec![tool("call_1", r#"{"x":1}"#), text("done")]).await?;
    let k = open(dir.path(), &url, None)?;
    let sid = session(&k).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::STEP_FINISHED).len(), 2);
    let msgs = k.reader().await?.messages(&sid)?.val;
    let tool = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .find(|p| p.kind == "tool")
        .ok_or("no tool part")?;
    assert_eq!(tool.data["status"], "completed");
    assert_eq!(tool.data["output"], r#"echo {"x":1}"#);

    let bodies = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(bodies.len(), 2);
    let second = bodies[1]["messages"].as_array().ok_or("no messages")?;
    assert!(
        second
            .iter()
            .any(|m| m["role"] == "tool" && m["tool_call_id"] == "call_1")
    );
    assert_eq!(bodies[0]["tools"][0]["function"]["name"], "echo");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn interrupt_keeps_partial_text_and_promotes_the_queued_prompt() -> Test {
    let dir = tempfile::tempdir()?;
    let (url, _) = serve(vec![hang(&["Hel"]), text("second")]).await?;
    let k = open(dir.path(), &url, None)?;
    let sid = session(&k).await?;
    let mut rx = k.subscribe();
    assert_eq!(k.prompt(&sid, "r1", "one").await?, Admission::Started);
    until(&mut rx, kind::PART_DELTA).await?;
    assert_eq!(k.prompt(&sid, "r2", "two").await?, Admission::Queued(1));
    assert!(k.interrupt(&sid));
    until(&mut rx, kind::TURN_FINISHED).await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert!(!k.interrupt(&sid));

    let evs = events(&k, &sid).await?;
    let done = of(&evs, kind::TURN_FINISHED);
    assert_eq!(done.len(), 2);
    assert_eq!(done[0].data["reason"], "interrupted");
    assert_eq!(done[0].data["by"], "user");
    assert_eq!(done[1].data["reason"], "stop");
    assert_eq!(of(&evs, kind::TURN_STARTED).len(), 2);
    assert_eq!(
        texts(&k.reader().await?.messages(&sid)?.val),
        [
            ("user".into(), "one".into()),
            ("assistant".into(), "Hel".into()),
            ("user".into(), "two".into()),
            ("assistant".into(), "second".into()),
        ]
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_repeated_request_id_admits_once() -> Test {
    let dir = tempfile::tempdir()?;
    let (url, _) = serve(vec![text("once")]).await?;
    let k = open(dir.path(), &url, None)?;
    let sid = session(&k).await?;
    let mut rx = k.subscribe();
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Started);
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Duplicate);
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Duplicate);

    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::PROMPT_QUEUED).len(), 1);
    assert_eq!(of(&evs, kind::TURN_STARTED).len(), 1);
    let users = k.reader().await?.messages(&sid)?.val;
    assert_eq!(users.iter().filter(|m| m.role == "user").count(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_marks_the_turn_interrupted_and_retry_runs_it() -> Test {
    let dir = tempfile::tempdir()?;
    let (url, _) = serve(vec![hang(&[])]).await?;
    let k = open(dir.path(), &url, None)?;
    let sid = session(&k).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hi").await?;
    until(&mut rx, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![text("recovered")]).await?;
    let k = open(dir.path(), &url, None)?;
    let r = k.reader().await?;
    assert_eq!(r.session(&sid)?.val.map(|s| s.status), Some("idle".into()));
    let evs = r.aggregate(&sid)?;
    let done = of(&evs, kind::TURN_FINISHED);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].data["reason"], "interrupted");
    assert_eq!(done[0].data["by"], "restart");
    assert_eq!(done[0].data["retryable"], true);
    assert_eq!(
        done[0].data["turn_id"],
        of(&evs, kind::TURN_STARTED)[0].data["turn_id"]
    );
    assert_eq!(of(&evs, kind::QUEUE_CLEARED).len(), 1);

    let mut rx = k.subscribe();
    assert_eq!(k.retry(&sid).await?, Admission::Started);
    until(&mut rx, kind::TURN_FINISHED).await?;
    let msgs = k.reader().await?.messages(&sid)?.val;
    assert_eq!(
        texts(&msgs).last(),
        Some(&("assistant".into(), "recovered".into()))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn no_usable_model_is_an_actionable_error() -> Test {
    let dir = tempfile::tempdir()?;
    let mut c = cfg(dir.path(), "http://127.0.0.1:9/v1");
    c.model = None;
    let k = Kernel::open(dir.path(), c, Arc::new(Echo { gate: None }))?;
    let sid = session(&k).await?;
    let err = k.prompt(&sid, "r1", "hi").await.err().ok_or("admitted")?;
    assert!(
        matches!(&err, Error::NoModel(m) if m.contains("connect a provider")),
        "{err}"
    );
    let err = k.set_model(&sid, "nope/x").await.err().ok_or("accepted")?;
    assert!(
        matches!(&err, Error::NoModel(m) if m.contains("unknown provider `nope`")),
        "{err}"
    );
    assert!(of(&events(&k, &sid).await?, kind::PROMPT_QUEUED).is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_model_switch_applies_at_the_next_step() -> Test {
    let dir = tempfile::tempdir()?;
    let (url, bodies) = serve(vec![tool("call_1", "{}"), text("done")]).await?;
    let gate = Arc::new(Notify::new());
    let k = open(dir.path(), &url, Some(Arc::clone(&gate)))?;
    let sid = session(&k).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, "tool.requested").await?;
    k.set_model(&sid, "fake/m2").await?;
    gate.notify_one();
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    let models = |kind: &str| -> Vec<Value> {
        of(&evs, kind)
            .iter()
            .map(|e| e.data["model"].clone())
            .collect()
    };
    assert_eq!(
        models(kind::STEP_STARTED),
        [json!("fake/m1"), json!("fake/m2")]
    );
    assert_eq!(
        models(kind::STEP_FINISHED),
        [json!("fake/m1"), json!("fake/m2")]
    );
    let finished = of(&evs, kind::STEP_FINISHED);
    assert!(finished[0].data["cost"].is_number());
    assert!(finished[1].data["cost"].is_null());
    let sent: Vec<Value> = bodies
        .lock()
        .map_err(|_| "poisoned")?
        .iter()
        .map(|b| b["model"].clone())
        .collect();
    assert_eq!(sent, [json!("m1"), json!("m2")]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_silent_provider_fails_the_step_and_leaves_the_session_readable() -> Test {
    let dir = tempfile::tempdir()?;
    let (url, _) = serve(vec![hang(&[])]).await?;
    let mut c = cfg(dir.path(), &url);
    c.idle = Duration::from_millis(200);
    let k = Kernel::open(dir.path(), c, Arc::new(Echo { gate: None }))?;
    let sid = session(&k).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hi").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    let failed = of(&evs, kind::STEP_FAILED);
    assert_eq!(failed.len(), 1);
    assert!(
        failed[0].data["error"]
            .as_str()
            .is_some_and(|e| e.contains("sent nothing"))
    );
    assert_eq!(of(&evs, kind::TURN_FINISHED)[0].data["reason"], "failed");
    let r = k.reader().await?;
    assert_eq!(r.session(&sid)?.val.map(|s| s.status), Some("idle".into()));
    assert_eq!(r.messages(&sid)?.val.len(), 2);
    k.shutdown().await;
    Ok(())
}
