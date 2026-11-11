use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aclp::events::{InputSubmittedParams, ToolRequestedParams, WorkspaceChangedParams};
use aclp::{Callbacks, Server, ServerOptions};
use futures_util::future::BoxFuture;
use plasma_kernel::{
    Action, Admission, Binding, Config, Delivery, Error, Hook, Kernel, Lifecycle, NewSession,
    OnError, Outcome, Reply, Rule, Signal, kind, result_schema,
};
use plasma_provider::{Auth, Cell, Effort, Model, Price, Reasoning, Wire};
use plasma_store::{Event, NewEvent, Store};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

type Test = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

struct Script {
    head: &'static str,
    chunks: Vec<String>,
    hang: bool,
}

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text(t: &str) -> Script {
    Script {
        head: SSE_HEAD,
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
            chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn tool(id: &str, name: &str, args: Value) -> Script {
    let args = args.to_string();
    Script {
        head: SSE_HEAD,
        chunks: vec![
            chunk(
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args}}]}}]}),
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
        head: SSE_HEAD,
        chunks: partial
            .iter()
            .map(|t| chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})))
            .collect(),
        hang: true,
    }
}

fn calls(cs: &[(&str, &str, Value)]) -> Script {
    let tool_calls: Vec<Value> = cs
        .iter()
        .enumerate()
        .map(|(i, (id, name, args))| {
            json!({"index": i, "id": id, "type": "function", "function": {"name": name, "arguments": args.to_string()}})
        })
        .collect();
    Script {
        head: SSE_HEAD,
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":tool_calls}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn anthropic(frames: &[Value], hang: bool) -> Script {
    Script {
        head: SSE_HEAD,
        chunks: frames.iter().map(|f| chunk(f.clone())).collect(),
        hang,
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
            if sock.write_all(s.head.as_bytes()).await.is_err() {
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

struct Env {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    work: PathBuf,
}

fn env() -> std::io::Result<Env> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    Ok(Env {
        _tmp: tmp,
        data,
        work,
    })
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
                ..Model::default()
            },
            Model {
                id: "m2".into(),
                price: None,
                ..Model::default()
            },
        ],
        reasoning: Reasoning::default(),
    };
    let mut cfg = Config::new(vec![cell], dir.join("cred"));
    cfg.model = Some("fake/m1".into());
    cfg
}

async fn session(k: &Kernel, e: &Env) -> Result<String, Error> {
    k.create(NewSession {
        title: "t".into(),
        directory: e.work.display().to_string(),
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

async fn opened(rx: &mut broadcast::Receiver<Signal>) -> Result<Value, Box<dyn std::error::Error>> {
    match until(rx, kind::REQUEST_OPENED).await? {
        Signal::Durable(e) => Ok(e.data),
        Signal::Live { .. } => Err("live request".into()),
    }
}

fn request_id(data: &Value) -> Result<String, Box<dyn std::error::Error>> {
    Ok(data["request_id"]
        .as_str()
        .ok_or("no request id")?
        .to_owned())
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

async fn tool_data(k: &Kernel, sid: &str) -> Result<Value, Box<dyn std::error::Error>> {
    let msgs = k.reader().await?.messages(sid)?.val;
    let part = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .find(|p| p.kind == "tool")
        .ok_or("no tool part")?;
    Ok(part.data.clone())
}

#[tokio::test]
async fn a_prompt_runs_one_turn_and_counts_usage_once() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("Hello")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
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
async fn fast_sessions_send_the_priority_tier_to_gpt_models_only() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), text("b"), text("c")]).await?;
    let mut c = cfg(&e.data, &url);
    c.fast = true;
    c.cells[0].models.push(Model {
        id: "gpt-6-fake".into(),
        ..Model::default()
    });
    c.model = Some("fake/gpt-6-fake".into());
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    let r = k.reader().await?;
    assert_eq!(
        r.session(&sid)?.val.and_then(|s| s.metadata),
        Some(json!({ "fast": true }))
    );
    k.prompt(&sid, "r1", "hi").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.set_metadata(&sid, json!({ "fast": false })).await?;
    k.prompt(&sid, "r2", "again").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.set_metadata(&sid, json!({ "fast": true })).await?;
    k.set_model(&sid, "fake/m1").await?;
    k.prompt(&sid, "r3", "third").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b[0]["service_tier"], "priority");
    assert!(b[1].get("service_tier").is_none(), "an explicit off wins");
    assert!(
        b[2].get("service_tier").is_none(),
        "a non-gpt model never gets it"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn tool_calls_loop_until_the_model_stops() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello file\n")?;
    let (url, bodies) = serve(vec![
        tool("call_1", "read", json!({"path": "a.txt"})),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::STEP_FINISHED).len(), 2);
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "completed");
    assert!(
        tool["output"]
            .as_str()
            .is_some_and(|o| o.contains("hello file")),
        "{tool}"
    );

    let bodies = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(bodies.len(), 2);
    let names: Vec<&Value> = bodies[0]["tools"]
        .as_array()
        .ok_or("no tools")?
        .iter()
        .map(|t| &t["function"]["name"])
        .collect();
    assert!(names.contains(&&json!("read")) && names.contains(&&json!("shell")));
    let second = bodies[1]["messages"].as_array().ok_or("no messages")?;
    assert!(
        second
            .iter()
            .any(|m| m["role"] == "tool" && m["tool_call_id"] == "call_1")
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_allowed_permission_runs_the_write() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_1",
            "write",
            json!({"path": "b.txt", "content": "new"}),
        ),
        text("written"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write it").await?;
    let req = opened(&mut rx).await?;
    assert_eq!(req["type"], "permission");
    assert_eq!(req["tool"], "write");
    assert_eq!(req["call_id"], "call_1");
    assert!(k.reply(&request_id(&req)?, Reply::Allow));
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert_eq!(std::fs::read_to_string(e.work.join("b.txt"))?, "new");
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "completed");
    assert!(
        tool["patch"].as_str().is_some_and(|p| p.contains("+new")),
        "{tool}"
    );
    let evs = events(&k, &sid).await?;
    let resolved = of(&evs, kind::REQUEST_RESOLVED);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].data["reply"]["type"], "allow");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_denied_permission_reaches_the_model_and_skips_the_write() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool(
            "call_1",
            "write",
            json!({"path": "b.txt", "content": "new"}),
        ),
        text("ok"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write it").await?;
    let req = opened(&mut rx).await?;
    assert!(k.reply(&request_id(&req)?, Reply::Deny(None)));
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert!(!e.work.join("b.txt").exists());
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "error");
    let bodies = bodies.lock().map_err(|_| "poisoned")?.clone();
    let result = bodies[1]["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .find(|m| m["role"] == "tool")
        .ok_or("no tool result")?;
    assert!(
        result["content"]
            .as_str()
            .is_some_and(|c| c.contains("refused write")),
        "{result}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn interrupt_while_asking_cancels_the_request() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![tool(
        "call_1",
        "write",
        json!({"path": "b.txt", "content": "new"}),
    )])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write it").await?;
    let req = opened(&mut rx).await?;
    assert!(k.interrupt(&sid));
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert!(!k.reply(&request_id(&req)?, Reply::Allow));

    assert!(!e.work.join("b.txt").exists());
    let evs = events(&k, &sid).await?;
    let resolved = of(&evs, kind::REQUEST_RESOLVED);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].data["reply"]["type"], "cancel");
    assert_eq!(
        of(&evs, kind::TURN_FINISHED)[0].data["reason"],
        "interrupted"
    );
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["output"], "interrupted");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_step_interrupted_in_its_tools_keeps_its_usage_and_a_finished_one_its_first_token() -> Test
{
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_1",
            "write",
            json!({"path": "b.txt", "content": "new"}),
        ),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write it").await?;
    opened(&mut rx).await?;
    assert!(k.interrupt(&sid));
    until(&mut rx, kind::TURN_FINISHED).await?;
    let evs = events(&k, &sid).await?;
    let failed = of(&evs, kind::STEP_FAILED);
    assert_eq!(failed[0].data["usage"]["input"], 10, "{:?}", failed[0].data);
    assert_eq!(failed[0].data["usage"]["output"], 3);

    k.prompt(&sid, "r2", "again").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let evs = events(&k, &sid).await?;
    let finished = of(&evs, kind::STEP_FINISHED);
    assert!(
        finished[0].data["first_token_ms"].is_u64(),
        "{:?}",
        finished[0].data
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn interrupt_keeps_partial_text_and_promotes_the_queued_prompt() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![hang(&["Hel"]), text("second")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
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
    let e = env()?;
    let (url, _) = serve(vec![text("once")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Started);
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Duplicate);
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Duplicate);

    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::PROMPT_QUEUED).len(), 1);
    assert_eq!(of(&evs, kind::TURN_STARTED).len(), 1);
    let msgs = k.reader().await?.messages(&sid)?.val;
    assert_eq!(msgs.iter().filter(|m| m.role == "user").count(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_marks_the_turn_interrupted_and_retry_runs_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![hang(&[])]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hi").await?;
    until(&mut rx, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![text("recovered")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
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
    let failed = of(&evs, kind::STEP_FAILED);
    assert_eq!(failed.len(), 1);
    assert_eq!(
        (&failed[0].data["by"], &failed[0].data["aborted"]),
        (&json!("restart"), &json!(true))
    );
    assert_eq!(
        failed[0].data["message_id"],
        of(&evs, kind::STEP_STARTED)[0].data["message_id"]
    );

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
    let e = env()?;
    let mut c = cfg(&e.data, "http://127.0.0.1:9/v1");
    c.model = None;
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let err = k.prompt(&sid, "r1", "hi").await.err().ok_or("admitted")?;
    assert!(
        matches!(&err, Error::NoModel(m) if m.contains("run /models")),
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
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool(
            "call_1",
            "question",
            json!({"questions": [{"question": "ok?"}]}),
        ),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    let req = opened(&mut rx).await?;
    assert_eq!(req["type"], "question");
    assert_eq!(req["questions"][0]["question"], "ok?");
    k.set_model(&sid, "fake/m2").await?;
    assert!(k.reply(&request_id(&req)?, Reply::Answer(json!("yes"))));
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
    assert_eq!(tool_data(&k, &sid).await?["output"], r#""yes""#);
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
    let e = env()?;
    let (url, _) = serve(vec![hang(&[])]).await?;
    let mut c = cfg(&e.data, &url);
    c.idle = Duration::from_millis(200);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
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

/// A hook that answers one method with a fixed outcome after `delay`, and
/// records every method it sees.
#[derive(Debug)]
struct Probe {
    method: &'static str,
    delivery: Delivery,
    outcome: Outcome,
    delay: Duration,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Probe {
    fn new(method: &'static str, outcome: Outcome) -> Self {
        Self {
            method,
            delivery: Delivery::Request,
            outcome,
            delay: Duration::ZERO,
            seen: Arc::default(),
        }
    }
}

impl Hook for Probe {
    fn actor(&self) -> &str {
        "probe"
    }

    fn revision(&self) -> &str {
        "7"
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        (self.method == "*" || method == self.method).then_some(self.delivery)
    }

    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            if let Ok(mut s) = self.seen.lock() {
                s.push(ev.method().to_owned());
            }
            tokio::time::sleep(self.delay).await;
            Ok(self.outcome.clone())
        })
    }
}

fn with_hook(mut c: Config, h: Probe) -> Config {
    c.hooks.push(Arc::new(h));
    c
}

#[tokio::test]
async fn a_hook_rewrite_is_what_runs_and_is_recorded() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "original\n")?;
    std::fs::write(e.work.join("b.txt"), "rewritten\n")?;
    let (url, _) = serve(vec![
        tool("call_1", "read", json!({"path": "a.txt"})),
        text("done"),
    ])
    .await?;
    let probe = Probe::new("tool.requested", Outcome::Rewrite(json!({"path": "b.txt"})));
    let seen = Arc::clone(&probe.seen);
    let k = Kernel::open(&e.data, with_hook(cfg(&e.data, &url), probe))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "read a").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["input"]["path"], "b.txt");
    assert!(
        tool["output"]
            .as_str()
            .is_some_and(|o| o.contains("rewritten")),
        "{tool}"
    );
    let evs = events(&k, &sid).await?;
    let decisions = of(&evs, kind::HOOK_DECISION);
    assert_eq!(decisions.len(), 1);
    let d = &decisions[0].data;
    assert_eq!(d["method"], "tool.requested");
    assert_eq!(d["actor"], "probe");
    assert_eq!(d["revision"], "7");
    assert_eq!(d["outcome"]["type"], "rewrite");
    assert_eq!(d["outcome"]["arguments"]["path"], "b.txt");
    assert_eq!(d["outcome"]["before"]["path"], "a.txt");
    assert_eq!(d["subject"]["tool"], "read");
    assert_eq!(
        seen.lock().map_err(|_| "poisoned")?.clone(),
        ["tool.requested"]
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_hook_deny_skips_the_tool_and_the_model_gets_the_reason() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool("call_1", "write", json!({"path": "b.txt", "content": "x"})),
        text("ok"),
    ])
    .await?;
    let probe = Probe::new("tool.requested", Outcome::Deny("no writes today".into()));
    let k = Kernel::open(&e.data, with_hook(cfg(&e.data, &url), probe))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert!(!e.work.join("b.txt").exists());
    let evs = events(&k, &sid).await?;
    assert!(of(&evs, kind::REQUEST_OPENED).is_empty());
    assert_eq!(
        of(&evs, kind::HOOK_DECISION)[0].data["outcome"]["reason"],
        "no writes today"
    );
    let bodies = bodies.lock().map_err(|_| "poisoned")?.clone();
    let result = bodies[1]["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .find(|m| m["role"] == "tool")
        .ok_or("no tool result")?;
    assert!(
        result["content"]
            .as_str()
            .is_some_and(|c| c.contains("no writes today")),
        "{result}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_permission_hook_answers_before_the_operator_is_asked() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_1",
            "write",
            json!({"path": "b.txt", "content": "new"}),
        ),
        text("ok"),
    ])
    .await?;
    let probe = Probe::new("permission.requested", Outcome::Allow);
    let k = Kernel::open(&e.data, with_hook(cfg(&e.data, &url), probe))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert_eq!(std::fs::read_to_string(e.work.join("b.txt"))?, "new");
    let evs = events(&k, &sid).await?;
    assert!(of(&evs, kind::REQUEST_OPENED).is_empty());
    assert_eq!(
        of(&evs, kind::HOOK_DECISION)[0].data["outcome"]["type"],
        "allow"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_hook_past_its_deadline_is_skipped_without_a_decision() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello\n")?;
    let (url, _) = serve(vec![
        tool("call_1", "read", json!({"path": "a.txt"})),
        text("done"),
    ])
    .await?;
    let mut probe = Probe::new("tool.requested", Outcome::Deny("too late".into()));
    probe.delay = Duration::from_millis(300);
    let mut c = with_hook(cfg(&e.data, &url), probe);
    c.hook_deadline = Duration::from_millis(20);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "read").await?;
    match until(&mut rx, kind::HOOK_SKIPPED).await? {
        Signal::Live { data, .. } => assert_eq!(data["actor"], "probe"),
        Signal::Durable(_) => return Err("skip must be live".into()),
    }
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert_eq!(tool_data(&k, &sid).await?["status"], "completed");
    assert!(of(&events(&k, &sid).await?, kind::HOOK_DECISION).is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_full_notification_queue_drops_and_counts() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("hi")]).await?;
    let mut probe = Probe::new("*", Outcome::Noop);
    probe.delivery = Delivery::Notification;
    probe.delay = Duration::from_secs(30);
    let mut c = with_hook(cfg(&e.data, &url), probe);
    c.hook_queue = 1;
    c.hook_deadline = Duration::from_secs(60);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert!(k.hook_drops() >= 1, "{}", k.hook_drops());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_untitled_session_takes_its_first_prompt_as_title() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("hi")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = k
        .create(NewSession {
            directory: e.work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "\n  Fix the flaky login test\nmore detail")
        .await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let r = k.reader().await?;
    assert_eq!(
        r.session(&sid)?.val.map(|s| s.title),
        Some("Fix the flaky login test".into())
    );
    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::HOOK_DECISION)[0].data["actor"], "title");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_aclp_endpoint_deny_blocks_the_tool() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_1", "write", json!({"path": "b.txt", "content": "x"})),
        text("ok"),
    ])
    .await?;
    let schema = result_schema()?;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let got = Arc::clone(&calls);
    let cbs = Callbacks::new().request(&schema, move |p: ToolRequestedParams| {
        let got = Arc::clone(&got);
        async move {
            if let Ok(mut g) = got.lock() {
                g.push(p.call.name);
            }
            Ok::<_, std::convert::Infallible>(
                json!({ "decision": "deny", "reason": "blocked by policy" }),
            )
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()));

    let mut c = cfg(&e.data, &url);
    c.aclp.push(Binding {
        version: "v1".into(),
        ..Binding::new("policy", &["tool.requested"], &endpoint, Delivery::Request)
    });
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert!(!e.work.join("b.txt").exists());
    assert_eq!(calls.lock().map_err(|_| "poisoned")?.clone(), ["write"]);
    let tool = tool_data(&k, &sid).await?;
    assert!(
        tool["output"]
            .as_str()
            .is_some_and(|o| o.contains("blocked by policy")),
        "{tool}"
    );
    let evs = events(&k, &sid).await?;
    let d = &of(&evs, kind::HOOK_DECISION)[0].data;
    assert_eq!(d["actor"], "policy");
    assert_eq!(d["revision"], "v1");
    assert_eq!(d["subject"]["tool"], "write");
    assert_eq!(d["outcome"]["reason"], "blocked by policy");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_unreachable_aclp_request_endpoint_fails_closed() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_1", "write", json!({"path": "b.txt", "content": "x"})),
        text("ok"),
    ])
    .await?;
    let dead = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", dead.local_addr()?);
    drop(dead);
    let mut c = cfg(&e.data, &url);
    c.aclp.push(Binding {
        deadline_ms: 500,
        ..Binding::new("dead", &["tool.requested"], &endpoint, Delivery::Request)
    });
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert!(!e.work.join("b.txt").exists());
    assert_eq!(
        of(&events(&k, &sid).await?, kind::HOOK_DECISION)[0].data["outcome"]["type"],
        "deny"
    );
    k.shutdown().await;
    Ok(())
}

/// A turn that writes `b.txt` with one unreachable ACLP endpoint bound to
/// `event`; returns whether the write ran, how the turn ended and the hook
/// decisions it recorded.
async fn dead_endpoint(
    event: &str,
    on_error: Option<OnError>,
) -> Result<(bool, Value, String), Box<dyn std::error::Error>> {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_1", "write", json!({"path": "b.txt", "content": "x"})),
        text("ok"),
    ])
    .await?;
    let dead = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", dead.local_addr()?);
    drop(dead);
    let mut c = cfg(&e.data, &url);
    c.rules.set_yolo(true);
    c.aclp.push(Binding {
        deadline_ms: 500,
        on_error,
        ..Binding::new("dead", &[event], &endpoint, Delivery::Request)
    });
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let evs = events(&k, &sid).await?;
    let reason = of(&evs, kind::TURN_FINISHED)[0].data["reason"].clone();
    let decisions = of(&evs, kind::HOOK_DECISION)
        .iter()
        .map(|d| d.data.to_string())
        .collect();
    k.shutdown().await;
    Ok((e.work.join("b.txt").exists(), reason, decisions))
}

#[tokio::test]
async fn a_dead_endpoint_fails_open_on_a_prompt_and_closed_only_where_configured() -> Test {
    let (ran, reason, _) = dead_endpoint("input.submitted", None).await?;
    assert_eq!((ran, reason), (true, json!("stop")));
    let (ran, reason, decisions) = dead_endpoint("input.submitted", Some(OnError::Deny)).await?;
    assert_eq!((ran, reason), (false, json!("denied")));
    assert!(
        decisions.contains("ACLP transport failed: ") && decisions.contains("onnect"),
        "the reason names the cause: {decisions}"
    );
    assert!(
        dead_endpoint("tool.requested", Some(OnError::Allow))
            .await?
            .0
    );
    Ok(())
}

#[tokio::test]
async fn a_request_binding_on_a_non_blocking_event_is_rejected() -> Test {
    let e = env()?;
    let mut c = cfg(&e.data, "http://127.0.0.1:9/v1");
    c.aclp.push(Binding::new(
        "late",
        &["tool.finished"],
        "http://127.0.0.1:9/events",
        Delivery::Request,
    ));
    assert!(matches!(Kernel::open(&e.data, c), Err(Error::Config(_))));
    Ok(())
}

#[tokio::test]
async fn an_aclp_context_decision_records_its_text_and_counts() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("ok")]).await?;
    let schema = result_schema()?;
    let cbs = Callbacks::new().request(&schema, |_: InputSubmittedParams| async {
        Ok::<_, std::convert::Infallible>(json!({ "context": ["use tabs", "be brief"] }))
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()));
    let mut c = cfg(&e.data, &url);
    c.aclp.push(Binding::new(
        "style",
        &["input.submitted"],
        &endpoint,
        Delivery::Request,
    ));
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hello").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    let d = of(&evs, kind::HOOK_DECISION)
        .into_iter()
        .find(|d| d.data["actor"] == "style")
        .ok_or("no decision")?;
    assert_eq!(d.data["method"], "input.submitted");
    assert_eq!(d.data["outcome"]["type"], "context");
    assert_eq!(
        d.data["outcome"]["context"],
        json!(["use tabs", "be brief"])
    );
    assert_eq!(d.data["outcome"]["bytes"], 16);
    let stats = k.aclp_stats();
    let (name, s) = stats.first().ok_or("no stats")?;
    assert_eq!(name, "style");
    assert_eq!((s.contexts, s.denies, s.failures), (1, 0, 0));
    assert!(s.last_ms.is_some());
    k.shutdown().await;
    Ok(())
}

/// The decisions one prompt records with an endpoint that answers `reply`.
async fn context_decisions(reply: Value) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let e = env()?;
    let (url, _) = serve(vec![text("ok")]).await?;
    let schema = result_schema()?;
    let cbs = Callbacks::new().request(&schema, move |_: InputSubmittedParams| {
        let reply = reply.clone();
        async move { Ok::<_, std::convert::Infallible>(reply) }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()));
    let mut c = cfg(&e.data, &url);
    c.aclp.push(Binding::new(
        "memory",
        &["input.submitted"],
        &endpoint,
        Delivery::Request,
    ));
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hello").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let out = of(&events(&k, &sid).await?, kind::HOOK_DECISION)
        .into_iter()
        .filter(|d| d.data["actor"] == "memory")
        .map(|d| d.data["outcome"].clone())
        .collect();
    k.shutdown().await;
    Ok(out)
}

#[tokio::test]
async fn context_items_may_be_objects_with_content_and_an_empty_context_is_no_decision() -> Test {
    let got = context_decisions(json!({ "context": [
        { "id": "mem-1", "content": "use tabs" },
        { "id": "mem-2", "content": "be brief" }
    ] }))
    .await?;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["context"], json!(["use tabs", "be brief"]));
    assert!(
        context_decisions(json!({ "context": [] }))
            .await?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn aclp_servers_learn_the_workspace_and_each_prompt_carries_its_place() -> Test {
    let e = env()?;
    std::fs::create_dir_all(e.work.join(".git"))?;
    std::fs::write(e.work.join(".git/HEAD"), "ref: refs/heads/feature-x\n")?;
    let (url, _) = serve(vec![text("ok")]).await?;
    let schema = result_schema()?;
    let places = Arc::new(Mutex::new(Vec::new()));
    let spaces = Arc::new(Mutex::new(Vec::new()));
    let (p2, s2) = (Arc::clone(&places), Arc::clone(&spaces));
    let cbs = Callbacks::new()
        .request(&schema, move |p: InputSubmittedParams| {
            let got = Arc::clone(&p2);
            async move {
                if let Ok(mut g) = got.lock() {
                    g.push(p.structured_content);
                }
                Ok::<_, std::convert::Infallible>(json!({}))
            }
        })
        .notification(move |p: WorkspaceChangedParams| {
            if let Ok(mut g) = s2.lock() {
                g.push(p.workspace);
            }
            async { Ok::<_, std::convert::Infallible>(()) }
        });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()));
    let mut c = cfg(&e.data, &url);
    c.aclp.push(Binding::new(
        "memory",
        &["input.submitted"],
        &endpoint,
        Delivery::Request,
    ));
    c.aclp.push(Binding::new(
        "observe",
        &["workspace.changed"],
        &endpoint,
        Delivery::Notification,
    ));
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "keep going").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.shutdown().await;

    let place = places.lock().map_err(|_| "poisoned")?[0]
        .clone()
        .ok_or("no place")?;
    let root = e.work.display().to_string();
    assert_eq!(place["cwd"], json!(root));
    assert_eq!(place["root"], json!(root));
    assert_eq!(place["branch"], "feature-x");
    assert_eq!(
        place["repo"].as_str(),
        e.work.file_name().and_then(|n| n.to_str())
    );
    assert_eq!(place["date"].as_str().map(str::len), Some(10));
    let spaces = spaces.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(
        spaces.first().map(|w| w.uri.clone()),
        Some(format!("file://{root}"))
    );
    Ok(())
}

#[tokio::test]
async fn set_aclp_swaps_bindings_for_later_events() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_1", "write", json!({"path": "b.txt", "content": "x"})),
        text("ok"),
    ])
    .await?;
    let schema = result_schema()?;
    let cbs = Callbacks::new().request(&schema, |_: ToolRequestedParams| async {
        Ok::<_, std::convert::Infallible>(json!({ "decision": "deny", "reason": "no" }))
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()));
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    assert!(k.aclp_stats().is_empty());
    k.set_aclp(vec![Binding::new(
        "late",
        &["tool.requested"],
        &endpoint,
        Delivery::Request,
    )])?;
    assert_eq!(k.aclp_stats().len(), 1);
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert!(!e.work.join("b.txt").exists());
    assert_eq!(k.aclp_stats()[0].1.denies, 1);
    assert!(
        k.set_aclp(vec![Binding::new(
            "bad",
            &["tool.finished"],
            &endpoint,
            Delivery::Request
        )])
        .is_err()
    );
    assert_eq!(k.aclp_stats().len(), 1);
    k.set_aclp(vec![Binding::new(
        "late",
        &["tool.requested"],
        &endpoint,
        Delivery::Request,
    )])?;
    assert_eq!(k.aclp_stats()[0].1.denies, 1, "a reload keeps the counters");
    k.set_aclp(Vec::new())?;
    assert!(k.aclp_stats().is_empty());
    k.shutdown().await;
    Ok(())
}

async fn until_in(
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
    want: &str,
) -> Result<Event, Box<dyn std::error::Error>> {
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(Signal::Durable(e)) if e.aggregate_id == sid && e.kind == want => return Ok(e),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => return Err(e),
            }
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await??)
}

async fn task_status(
    k: &Kernel,
    parent: &str,
    want: &str,
) -> Result<plasma_kernel::Task, Box<dyn std::error::Error>> {
    let wait = async {
        loop {
            if let Some(t) = k.tasks(parent)?.into_iter().find(|t| t.status == want) {
                return Ok::<_, Error>(t);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await??)
}

fn tool_names(body: &Value) -> Vec<String> {
    body["tools"]
        .as_array()
        .map(|ts| {
            ts.iter()
                .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn agent_call(kind: &str, background: bool) -> Script {
    tool(
        "call_a",
        "agent",
        json!({
            "subagent_type": kind,
            "description": "look around",
            "prompt": "find the thing",
            "run_in_background": background,
        }),
    )
}

#[tokio::test]
async fn a_step_cut_off_after_some_text_is_requested_again_whole() -> Test {
    let e = env()?;
    let cut = Script {
        head: SSE_HEAD,
        chunks: vec![chunk(
            json!({"choices":[{"index":0,"delta":{"content":"par"}}]}),
        )],
        hang: false,
    };
    let (url, bodies) = serve(vec![cut, text("whole answer")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hi").await?;
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "stop");
    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::STEP_RETRYING).len(), 1);
    assert!(of(&evs, kind::STEP_FAILED).is_empty());
    let assistant: Vec<_> = evs
        .iter()
        .filter(|e| e.kind == kind::MESSAGE_CREATED && e.data["role"] == "assistant")
        .map(|e| e.data["id"].clone())
        .collect();
    let texts: Vec<_> = evs
        .iter()
        .filter(|e| e.data["id"] == "text" && assistant.contains(&e.data["message_id"]))
        .map(|e| e.data["data"]["text"].clone())
        .collect();
    assert_eq!(
        texts,
        [json!("whole answer")],
        "the cut-off text is not kept"
    );
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 2);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_child_step_cut_off_mid_stream_is_retried_and_the_task_completes() -> Test {
    let e = env()?;
    let cut = Script {
        head: SSE_HEAD,
        chunks: vec![chunk(
            json!({"choices":[{"index":0,"delta":{"content":"par"}}]}),
        )],
        hang: false,
    };
    let (url, bodies) = serve(vec![
        agent_call("general-purpose", false),
        cut,
        text("child answer"),
        text("parent done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "completed", "{tool}");
    assert_eq!(tool["output"], "child answer");
    let tasks = k.tasks(&sid)?;
    assert_eq!(tasks[0].status, "completed");
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 4);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_foreground_agent_returns_the_child_answer() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        agent_call("general-purpose", false),
        text("child answer"),
        text("parent done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "completed", "{tool}");
    assert_eq!(tool["output"], "child answer");
    let tasks = k.tasks(&sid)?;
    assert_eq!(tasks.len(), 1);
    let t = &tasks[0];
    assert_eq!(
        (t.status.as_str(), t.result.as_deref(), t.background),
        ("completed", Some("child answer"), false)
    );
    let child = k
        .reader()
        .await?
        .session(&t.session_id)?
        .val
        .ok_or("no child")?;
    assert_eq!(child.parent_id.as_deref(), Some(sid.as_str()));
    assert_eq!(child.agent.as_deref(), Some("general-purpose"));
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert!(tool_names(&b[0]).contains(&"agent".to_owned()));
    assert!(!tool_names(&b[1]).contains(&"agent".to_owned()));
    assert_eq!(k.task(&t.id).await?.as_ref(), Some(t));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_background_agent_notifies_the_parent() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        agent_call("general-purpose", true),
        text("same"),
        text("same"),
        text("noted"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let started = tool_data(&k, &sid).await?;
    assert!(
        started["output"]
            .as_str()
            .is_some_and(|o| o.starts_with("Started \"look around\" in the background")),
        "{started}"
    );
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let t = &k.tasks(&sid)?[0];
    assert_eq!((t.status.as_str(), t.background), ("completed", true));
    let msgs = k.reader().await?.messages(&sid)?.val;
    let user: Vec<String> = texts(&msgs)
        .into_iter()
        .filter(|(r, _)| r == "user")
        .map(|(_, t)| t)
        .collect();
    assert_eq!(user.len(), 2);
    assert_eq!(
        user[1],
        format!(
            "<task-notification>task {} \"look around\" completed\nsame</task-notification>",
            t.id
        )
    );
    let q = of(&events(&k, &sid).await?, kind::PROMPT_QUEUED)
        .into_iter()
        .find(|e| e.data["metadata"]["source"] == "task")
        .ok_or("no notification")?
        .data
        .clone();
    assert_eq!(q["synthetic"], true);
    assert_eq!(q["description"], "task look around finished");
    assert_eq!(q["metadata"]["task_id"], t.id.as_str());
    assert_eq!(q["metadata"]["status"], "completed");
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    let last = b.last().ok_or("no request")?.to_string();
    assert!(last.contains(&t.id), "{last}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_background_agent_does_not_block_and_resumes_an_idle_parent() -> Test {
    let e = env()?;
    let (parent_url, _) = serve(vec![
        tool(
            "call_a",
            "agent",
            json!({"subagent_type": "general-purpose", "description": "slow", "prompt": "work", "model": "child/m1", "run_in_background": true}),
        ),
        text("parent finished"),
        text("unused"),
    ])
    .await?;
    let (child_url, _) = serve(vec![hang(&[])]).await?;
    let mut config = cfg(&e.data, &parent_url);
    let mut child = config.cells[0].clone();
    child.name = "child".into();
    child.base_url = child_url;
    config.cells.push(child);
    let k = Kernel::open(&e.data, config)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let task = k.tasks(&sid)?.into_iter().next().ok_or("no task")?;
    assert_eq!(task.status, "running");
    assert!(task.background);
    assert!(k.cancel_task(&task.id));
    let wait = async {
        loop {
            let t = texts(&k.reader().await?.messages(&sid)?.val);
            if t.iter()
                .any(|(r, x)| r == "user" && x.contains("cancelled"))
            {
                return Ok::<_, Error>(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await??;
    let task = k.task(&task.id).await?.ok_or("no task")?;
    assert_eq!(task.status, "cancelled");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let msgs = k.reader().await?.messages(&sid)?.val;
    let texts = texts(&msgs);
    assert!(
        texts
            .iter()
            .any(|(role, text)| role == "assistant" && text == "parent finished")
    );
    assert!(texts.iter().any(|(role, text)| role == "user"
        && text.contains(&format!("task {} \"slow\" cancelled", task.id))));
    assert!(!texts.iter().any(|(_, text)| text == "unused"));
    assert_eq!(of(&events(&k, &sid).await?, kind::TURN_STARTED).len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_agent_definition_restricts_the_child_tools() -> Test {
    let e = env()?;
    let dir = e.work.join(".plasma/agents");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("explore.md"),
        "---\nname: explore\ndescription: Reads code\ntools: Read, Grep\n---\nOnly read files.\n",
    )?;
    let (url, bodies) = serve(vec![
        agent_call("explore", false),
        tool("call_w", "write", json!({"path": "x.txt", "content": "no"})),
        text("read only"),
        text("ok"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(tool_names(&b[1]), ["read", "grep"]);
    let system = b[1]["messages"][0]["content"].as_str().unwrap_or_default();
    assert!(system.ends_with("Only read files."), "{system}");
    assert!(!e.work.join("x.txt").exists());
    let child = &k.tasks(&sid)?[0].session_id;
    let write = tool_data(&k, child).await?;
    assert_eq!(write["status"], "error");
    assert!(
        write["output"]
            .as_str()
            .is_some_and(|o| o.contains("unknown tool")),
        "{write}"
    );
    assert!(
        plasma_kernel::agent::defs(&e.work)
            .iter()
            .any(|d| d.name == "explore")
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_child_permission_is_answered_in_the_child() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call("general-purpose", false),
        tool("call_w", "write", json!({"path": "c.txt", "content": "x"})),
        text("child wrote"),
        text("parent done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    let req = match until(&mut rx, kind::REQUEST_OPENED).await? {
        Signal::Durable(ev) => ev,
        Signal::Live { .. } => return Err("live request".into()),
    };
    let t = task_status(&k, &sid, "waiting").await?;
    assert_eq!(req.aggregate_id, t.session_id);
    assert!(of(&events(&k, &sid).await?, kind::REQUEST_OPENED).is_empty());
    assert!(k.reply(&request_id(&req.data)?, Reply::Allow));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    assert_eq!(std::fs::read_to_string(e.work.join("c.txt"))?, "x");
    let t = &k.tasks(&sid)?[0];
    assert_eq!(
        (t.status.as_str(), t.result.as_deref()),
        ("completed", Some("child wrote"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn interrupting_the_parent_cancels_its_foreground_child() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call("general-purpose", false),
        hang(&["partial"]),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    let child = task_status(&k, &sid, "running").await?.session_id;
    until_in(&mut rx, &child, kind::STEP_STARTED).await?;
    assert!(k.interrupt(&sid));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let t = &k.tasks(&sid)?[0];
    assert_eq!(t.status, "cancelled");
    assert!(!k.cancel_task(&t.id));
    let r = k.reader().await?;
    assert_eq!(
        r.session(&child)?.val.map(|s| s.status),
        Some("idle".into())
    );
    assert_eq!(
        of(&r.aggregate(&child)?, kind::TURN_FINISHED)[0].data["reason"],
        "interrupted"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_marks_a_running_task_interrupted_and_restart_reruns_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call("general-purpose", true),
        hang(&[]),
        hang(&[]),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    let child = task_status(&k, &sid, "running").await?.session_id;
    until_in(&mut rx, &child, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![text("second try"), text("noted")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let t = k.tasks(&sid)?.remove(0);
    assert_eq!(t.status, "cancelled");
    assert!(t.error.as_deref().is_some_and(|m| m.contains("restarted")));

    let mut rx = k.subscribe();
    let again = k.restart_task(&t.id).await?;
    assert_eq!((again.attempt, again.status.as_str()), (2, "running"));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let t = k.task(&t.id).await?.ok_or("no task")?;
    assert_eq!(
        (t.status.as_str(), t.result.as_deref()),
        ("completed", Some("second try"))
    );
    k.shutdown().await;
    Ok(())
}

#[test]
fn a_claude_code_agent_file_parses() {
    let d = plasma_kernel::agent::parse(
        "---\nname: reviewer\ndescription: \"Reviews diffs\"\ntools:\n  - Read\n  - Bash\nmodel: sonnet\n---\n\nReview carefully.\n",
    );
    assert_eq!(
        d,
        Some(plasma_kernel::agent::Def {
            name: "reviewer".into(),
            description: "Reviews diffs".into(),
            tools: Some(vec!["read".into(), "shell".into()]),
            model: None,
            prompt: "Review carefully.".into(),
        })
    );
    assert_eq!(plasma_kernel::agent::parse("no frontmatter"), None);
}

#[test]
fn the_agent_tool_lists_each_type_by_its_first_description_line() -> Test {
    let d = plasma_kernel::agent::parse(&format!(
        "---\nname: long\ndescription: Use this agent to review.\\n\\n<example>{}</example>\n---\nbody\n",
        "x".repeat(400)
    ))
    .ok_or("no def")?;
    let wide = plasma_kernel::agent::Def {
        name: "wide".into(),
        description: "y".repeat(200),
        ..d.clone()
    };
    let (desc, _) = plasma_kernel::agent::spec(&[d, wide]);
    assert!(
        desc.contains("\n- long: Use this agent to review.\n"),
        "{desc}"
    );
    assert!(
        desc.ends_with(&format!("- wide: {}…", "y".repeat(120))),
        "{desc}"
    );
    assert!(!desc.contains("<example>") && !desc.contains("body"));
    Ok(())
}

#[tokio::test]
async fn a_step_that_fails_mid_stream_records_the_usage_seen_so_far() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![anthropic(
        &[
            json!({"type":"message_start","message":{"usage":{"input_tokens":50,"output_tokens":1,"cache_read_input_tokens":7,"cache_creation_input_tokens":3}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"partial"}}),
        ],
        true,
    )])
    .await?;
    let mut c = cfg(&e.data, &url);
    c.cells[0].wire = Wire::Anthropic;
    c.idle = Duration::from_millis(200);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let evs = events(&k, &sid).await?;
    let failed = of(&evs, kind::STEP_FAILED);
    assert_eq!(failed.len(), 1);
    let u = &failed[0].data["usage"];
    assert_eq!(
        (&u["input"], &u["cache_read"], &u["cache_write"]),
        (&json!(50), &json!(7), &json!(3)),
        "{u}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_interrupted_partial_tool_call_is_sent_with_an_object_input() -> Test {
    let e = env()?;
    let start =
        json!({"type":"message_start","message":{"usage":{"input_tokens":1,"output_tokens":0}}});
    let (url, bodies) = serve(vec![
        anthropic(
            &[
                start.clone(),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"read","input":{}}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\": \"a"}}),
                json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"x"}}),
            ],
            true,
        ),
        anthropic(
            &[
                start,
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}),
                json!({"type":"message_stop"}),
            ],
            false,
        ),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    c.cells[0].wire = Wire::Anthropic;
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::PART_DELTA).await?;
    assert!(k.interrupt(&sid));
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.prompt(&sid, "r2", "again").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    let uses: Vec<&Value> = b[1]["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|c| c["type"] == "tool_use")
        .collect();
    assert_eq!(uses.len(), 1, "{}", b[1]);
    assert_eq!(uses[0]["input"], json!({}));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_turn_that_errors_after_its_claim_still_finishes() -> Test {
    let e = env()?;
    // A granted subject ending in a backslash is not a valid exact rule, so
    // the next step's permission rules fail to load.
    let (url, _) = serve(vec![
        tool("call_w", "write", json!({"path": "a\\", "content": "x"})),
        tool("call_r", "read", json!({"path": "a\\"})),
        text("after"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    let req = opened(&mut rx).await?;
    assert!(k.grant(&request_id(&req)?, false).await?);
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    if done.data["reason"] == "failed" {
        assert!(done.data["error"].is_string(), "{}", done.data);
    }
    let r = k.reader().await?;
    assert_eq!(r.session(&sid)?.val.map(|s| s.status), Some("idle".into()));
    assert!(!k.interrupt(&sid));
    k.shutdown().await;
    Ok(())
}

async fn notified(
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
) -> Result<Event, Box<dyn std::error::Error>> {
    loop {
        let e = until_in(rx, sid, kind::PROMPT_QUEUED).await?;
        if e.data["request_id"].as_str().is_some() && e.data["metadata"]["source"] == "task" {
            return Ok(e);
        }
    }
}

#[tokio::test]
async fn queued_prompts_and_notifications_survive_a_full_queue_and_a_restart() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        calls(&[
            (
                "call_a",
                "agent",
                json!({"subagent_type": "general-purpose", "description": "bg", "prompt": "work", "run_in_background": true}),
            ),
            ("call_p", "write", json!({"path": "p.txt", "content": "p"})),
        ]),
        tool("call_c", "write", json!({"path": "c.txt", "content": "c"})),
        text("child done"),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    c.queue = 1;
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    let mut child = None;
    for _ in 0..2 {
        let Signal::Durable(req) = until(&mut rx, kind::REQUEST_OPENED).await? else {
            return Err("live request".into());
        };
        if req.aggregate_id != sid {
            child = Some(request_id(&req.data)?);
        }
    }
    assert_eq!(k.prompt(&sid, "r2", "later").await?, Admission::Queued(1));
    assert!(k.reply(&child.ok_or("no child request")?, Reply::Allow));
    notified(&mut rx, &sid).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![text("first"), text("noted")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let wait = async {
        loop {
            let msgs = k.reader().await?.messages(&sid)?.val;
            let t = texts(&msgs);
            if t.last() == Some(&("assistant".into(), "noted".into())) {
                return Ok::<_, Error>(t);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let t = tokio::time::timeout(Duration::from_secs(10), wait).await??;
    let user: Vec<&String> = t
        .iter()
        .filter(|(r, _)| r == "user")
        .map(|(_, x)| x)
        .collect();
    assert_eq!(user.len(), 3, "{t:?}");
    assert_eq!((user[0].as_str(), user[1].as_str()), ("delegate", "later"));
    assert!(user[2].starts_with("<task-notification>"), "{}", user[2]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn foreground_agents_of_one_step_run_together() -> Test {
    let e = env()?;
    let spec =
        |d: &str| json!({"subagent_type": "general-purpose", "description": d, "prompt": "work"});
    let (url, _) = serve(vec![
        calls(&[
            ("call_a", "agent", spec("a")),
            ("call_b", "agent", spec("b")),
        ]),
        hang(&[]),
        hang(&[]),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    let both = async {
        while k.tasks(&sid)?.len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, Error>(())
    };
    tokio::time::timeout(Duration::from_secs(10), both).await??;
    assert!(k.interrupt(&sid));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let tasks = k.tasks(&sid)?;
    assert_eq!(
        tasks.iter().map(|t| t.status.as_str()).collect::<Vec<_>>(),
        ["cancelled", "cancelled"]
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_rate_limited_step_retries_after_the_delay() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        Script {
            head: "HTTP/1.1 429 Too Many Requests\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            chunks: Vec::new(),
            hang: false,
        },
        text("ok"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hi").await?;
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "stop");
    let evs = events(&k, &sid).await?;
    assert!(of(&evs, kind::STEP_FAILED).is_empty());
    let retried = of(&evs, kind::STEP_RETRYING);
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].data["attempt"], 1);
    assert_eq!(retried[0].data["wait_ms"], 0);
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 2);
    k.shutdown().await;
    Ok(())
}

fn too_many(retry_after: Option<u64>) -> Script {
    let after = retry_after.map_or_else(String::new, |s| format!("retry-after: {s}\r\n"));
    Script {
        head: Box::leak(
            format!("HTTP/1.1 429 Too Many Requests\r\n{after}content-length: 0\r\nconnection: close\r\n\r\n")
                .into_boxed_str(),
        ),
        chunks: Vec::new(),
        hang: false,
    }
}

#[tokio::test]
async fn retry_now_ends_the_backoff_of_a_waiting_step() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![too_many(None), text("ok")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    assert!(!k.retry_now(&sid), "nothing waits yet");
    k.prompt(&sid, "r1", "hi").await?;
    let waiting = until_in(&mut rx, &sid, kind::STEP_RETRYING).await?;
    assert_eq!(waiting.data["wait_ms"], 2000, "the first backoff is 2 s");
    let started = std::time::Instant::now();
    while !k.retry_now(&sid) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "stop");
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 2);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_retry_after_beyond_five_minutes_fails_the_step() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![too_many(Some(3600)), text("unused")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hi").await?;
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "failed");
    assert!(of(&events(&k, &sid).await?, kind::STEP_RETRYING).is_empty());
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_prompt_during_delete_is_rejected() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_r", "read", json!({"path": "x.txt"})),
        text("unused"),
    ])
    .await?;
    let mut probe = Probe::new("tool.requested", Outcome::Noop);
    probe.delay = Duration::from_millis(300);
    let seen = Arc::clone(&probe.seen);
    let mut c = with_hook(cfg(&e.data, &url), probe);
    c.hook_deadline = Duration::from_secs(5);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    k.prompt(&sid, "r1", "go").await?;
    let entered = async {
        while !seen
            .lock()
            .is_ok_and(|s| s.iter().any(|m| m == "tool.requested"))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), entered).await?;
    let deleting = tokio::spawn({
        let k = k.clone();
        let sid = sid.clone();
        async move { k.delete(&sid).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(k.prompt(&sid, "r2", "again").await.is_err());
    deleting.await??;
    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::TURN_STARTED).len(), 1);
    assert_eq!(
        evs.last().map(|e| e.kind.as_str()),
        Some(kind::SESSION_DELETED)
    );
    k.shutdown().await;
    Ok(())
}

fn length(t: &str, call: Option<(&str, &str, &str)>) -> Script {
    let delta = match call {
        Some((id, name, args)) => {
            json!({"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args}}]})
        }
        None => json!({"content": t}),
    };
    Script {
        head: SSE_HEAD,
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":delta}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"length"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn bodies_of(b: &Arc<Mutex<Vec<Value>>>) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    Ok(b.lock().map_err(|_| "poisoned")?.clone())
}

#[tokio::test]
async fn a_request_carries_the_models_output_cap_and_the_configured_effort() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), text("b")]).await?;
    let mut c = cfg(&e.data, &url);
    c.cells[0].models[0].max_output = Some(5000);
    c.cells[0].models[0].effort = Some(Effort::MAX);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "one").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.set_model(&sid, "fake/m1#low").await?;
    k.prompt(&sid, "r2", "two").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let b = bodies_of(&bodies)?;
    assert_eq!(b[0]["max_tokens"], 5000);
    assert_eq!(b[0]["reasoning_effort"], "high");
    assert_eq!(b[1]["reasoning_effort"], "low");
    assert_eq!(b[1]["model"], "m1");
    assert!(k.set_model(&sid, "fake/m1#huge").await.is_err());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_explicit_effort_must_be_one_the_model_declares() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a")]).await?;
    let mut c = cfg(&e.data, &url);
    c.cells[0].models[0].efforts = Some(vec!["none".parse()?, "low".parse()?, "xhigh".parse()?]);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let err = k
        .set_model(&sid, "fake/m1#medium-plus")
        .await
        .err()
        .map(|x| x.to_string())
        .unwrap_or_default();
    assert!(err.contains("has no effort `medium-plus`"), "{err}");
    assert!(err.contains("none, low, xhigh"), "{err}");
    assert!(k.set_model(&sid, "fake/m1#high").await.is_ok());
    k.set_model(&sid, "fake/m1#xhigh").await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "one").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert_eq!(bodies_of(&bodies)?[0]["reasoning_effort"], "xhigh");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn read_only_calls_of_one_step_run_together_in_call_order() -> Test {
    let e = env()?;
    for (f, t) in [
        ("a.txt", "alpha\n"),
        ("b.txt", "beta\n"),
        ("c.txt", "gamma\n"),
    ] {
        std::fs::write(e.work.join(f), t)?;
    }
    let (url, bodies) = serve(vec![
        calls(&[
            ("call_a", "read", json!({"path": "a.txt"})),
            ("call_b", "read", json!({"path": "b.txt"})),
            ("call_c", "read", json!({"path": "c.txt"})),
            ("call_g", "grep", json!({"pattern": "beta"})),
        ]),
        text("done"),
    ])
    .await?;
    let mut probe = Probe::new("tool.requested", Outcome::Noop);
    probe.delay = Duration::from_millis(400);
    let mut c = with_hook(cfg(&e.data, &url), probe);
    c.hook_deadline = Duration::from_secs(5);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "look").await?;
    until(&mut rx, kind::STEP_STARTED).await?;
    let t0 = std::time::Instant::now();
    until(&mut rx, kind::STEP_FINISHED).await?;
    let took = t0.elapsed();
    until(&mut rx, kind::TURN_FINISHED).await?;
    eprintln!("4 read-only calls at 400ms each took {took:?}");
    assert!(took < Duration::from_millis(1200), "{took:?}");

    let msgs = k.reader().await?.messages(&sid)?.val;
    let tools: Vec<(String, String)> = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool")
        .map(|p| {
            (
                p.data["call_id"].as_str().unwrap_or_default().to_owned(),
                p.data["status"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        tools,
        ["call_a", "call_b", "call_c", "call_g"].map(|c| (c.to_owned(), "completed".to_owned()))
    );
    let b = bodies_of(&bodies)?;
    let results: Vec<&str> = b[1]["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["tool_call_id"].as_str())
        .collect();
    assert_eq!(results, ["call_a", "call_b", "call_c", "call_g"]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_output_limit_continues_three_times_then_ends_the_turn() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        length("one ", None),
        length("two ", None),
        length("three ", None),
        length("four", None),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write a lot").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::TURN_STARTED).len(), 1);
    assert_eq!(of(&evs, kind::STEP_FINISHED).len(), 4);
    let done = &of(&evs, kind::TURN_FINISHED)[0].data;
    assert_eq!(done["reason"], "length");
    assert!(
        done["message"]
            .as_str()
            .is_some_and(|m| m.contains("output limit")),
        "{done}"
    );
    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 4);
    let last = b[1]["messages"]
        .as_array()
        .and_then(|m| m.last())
        .ok_or("no messages")?;
    assert_eq!(last["role"], "user");
    assert!(
        last["content"]
            .as_str()
            .is_some_and(|t| t.starts_with("Output limit reached")),
        "{last}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_tool_call_cut_off_by_the_output_limit_does_not_run() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        length(
            "",
            Some((
                "call_w",
                "write",
                "{\"path\": \"out.txt\", \"content\": \"par",
            )),
        ),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "write it").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert!(!e.work.join("out.txt").exists());
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "error");
    assert!(
        tool["output"]
            .as_str()
            .is_some_and(|o| o.contains("output limit")),
        "{tool}"
    );
    let b = bodies_of(&bodies)?;
    let call = b[1]["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .find_map(|m| m["tool_calls"].as_array()?.first().cloned())
        .ok_or("no call")?;
    assert_eq!(call["function"]["arguments"], "{}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_steering_prompt_joins_the_running_turn_and_a_queued_one_waits() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "alpha\n")?;
    let (url, bodies) = serve(vec![
        tool("call_r", "read", json!({"path": "a.txt"})),
        text("both seen"),
        text("later"),
    ])
    .await?;
    let mut probe = Probe::new("tool.requested", Outcome::Noop);
    probe.delay = Duration::from_millis(300);
    let seen = Arc::clone(&probe.seen);
    let mut c = with_hook(cfg(&e.data, &url), probe);
    c.hook_deadline = Duration::from_secs(5);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "one").await?;
    let entered = async {
        while !seen
            .lock()
            .is_ok_and(|s| s.iter().any(|m| m == "tool.requested"))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), entered).await?;
    assert_eq!(k.prompt(&sid, "r2", "two").await?, Admission::Queued(1));
    k.prompt_files(&sid, "r3", "three", Vec::new(), false)
        .await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::TURN_STARTED).len(), 2);
    assert_eq!(
        texts(&k.reader().await?.messages(&sid)?.val),
        [
            ("user".into(), "one".into()),
            ("user".into(), "two".into()),
            ("assistant".into(), "both seen".into()),
            ("user".into(), "three".into()),
            ("assistant".into(), "later".into()),
        ]
    );
    let b = bodies_of(&bodies)?;
    let second = b[1]["messages"].as_array().ok_or("no messages")?;
    let n = second.len();
    assert_eq!(second[n - 2]["role"], "tool");
    assert_eq!(second[n - 1], json!({"role": "user", "content": "two"}));
    k.shutdown().await;
    Ok(())
}

const AGENTS_MD: &str = "Run `cargo test` before you report.\nKeep functions short.\n";

const LIB_RS: &str = "use std::fmt;

pub struct Config {
    pub name: String,
    pub retries: u32,
}

impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, \"{} ({})\", self.name, self.retries)
    }
}

/// Parses `name=retries`.
pub fn parse(s: &str) -> Option<Config> {
    let (name, n) = s.split_once('=')?;
    Some(Config {
        name: name.trim().to_owned(),
        retries: n.trim().parse().ok()?,
    })
}

pub fn parse_all(src: &str) -> Vec<Config> {
    src.lines().filter_map(parse).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses() {
        assert_eq!(super::parse(\"a=1\").map(|c| c.retries), Some(1));
        assert!(super::parse(\"a\").is_none());
        assert!(super::parse(\"a=x\").is_none());
    }
}
";

const SIG: &str = "EqQBCkgIARABGAIiQL3m5yWb3r0dQ9mGJ0x3Jx0Qv7oAq1k0n5p8wQyZ8k1d2Vb3R9sX4e7T6u5i4o3p2a1s0d9f8g7h6j5k4l3z2x1c0vBhIM0lB1Q2w3e4r5t6y7uGgwqI1o2p3a4s5d6f7g8h9j0k1l2z3x4c5v6b7n8m9==";

fn workspace(e: &Env) -> std::io::Result<()> {
    std::fs::create_dir_all(e.work.join("src"))?;
    std::fs::create_dir_all(e.work.join(".git"))?;
    std::fs::write(e.work.join("AGENTS.md"), AGENTS_MD)?;
    std::fs::write(e.work.join("src/lib.rs"), LIB_RS)?;
    std::fs::write(
        e.work.join("src/main.rs"),
        "fn main() {\n    let cfgs = demo::parse_all(\"a=1\\nb=2\");\n    let one = demo::parse(\"c=3\");\n    println!(\"{cfgs:?} {one:?}\");\n}\n",
    )
}

/// One Anthropic step: optional thinking, optional text, optional tool call.
fn step(thinking: &str, say: &str, call: Option<(&str, &str, Value)>) -> Script {
    let mut frames = vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":900,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}),
    ];
    let mut i = 0;
    if !thinking.is_empty() {
        frames.extend([
            json!({"type":"content_block_start","index":i,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":i,"delta":{"type":"thinking_delta","thinking":thinking}}),
            json!({"type":"content_block_delta","index":i,"delta":{"type":"signature_delta","signature":SIG}}),
            json!({"type":"content_block_stop","index":i}),
        ]);
        i += 1;
    }
    if !say.is_empty() {
        frames.extend([
            json!({"type":"content_block_start","index":i,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":i,"delta":{"type":"text_delta","text":say}}),
            json!({"type":"content_block_stop","index":i}),
        ]);
        i += 1;
    }
    let stop = match &call {
        Some((id, name, args)) => {
            frames.extend([
                json!({"type":"content_block_start","index":i,"content_block":{"type":"tool_use","id":id,"name":name,"input":{}}}),
                json!({"type":"content_block_delta","index":i,"delta":{"type":"input_json_delta","partial_json":args.to_string()}}),
                json!({"type":"content_block_stop","index":i}),
            ]);
            "tool_use"
        }
        None => "end_turn",
    };
    frames.extend([
        json!({"type":"message_delta","delta":{"stop_reason":stop},"usage":{"output_tokens":40}}),
        json!({"type":"message_stop"}),
    ]);
    anthropic(&frames, false)
}

fn anthropic_cfg(dir: &Path, url: &str) -> Result<Config, Box<dyn std::error::Error>> {
    let mut c = cfg(dir, url);
    c.cells[0].wire = Wire::Anthropic;
    c.rules = plasma_kernel::Rules::new(vec![plasma_kernel::Rule::new(
        "*",
        "*",
        plasma_kernel::Action::Allow,
    )?]);
    Ok(c)
}

fn len(v: &Value) -> usize {
    v.to_string().len()
}

fn without_cache(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("cache_control");
    }
    if let Some(c) = v.get_mut("content").and_then(Value::as_array_mut) {
        for x in c.iter_mut().filter_map(Value::as_object_mut) {
            x.remove("cache_control");
        }
    }
    v
}

/// Bytes per prompt component of one Anthropic request body. `known` are
/// texts inlined into the system prompt (instruction files, agent prompts)
/// that are the user's, not the harness's.
fn components(b: &Value, known: &[&str]) -> Vec<(String, usize)> {
    let system = match &b["system"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };
    let base = system.find("<env>").unwrap_or(system.len());
    let env = system[base..]
        .find("</env>")
        .map_or(0, |e| e + "</env>".len())
        + system
            .lines()
            .find(|l| l.starts_with("date: "))
            .map_or(0, |l| l.len() + 2);
    let user: usize = known
        .iter()
        .filter(|k| system.contains(k.trim_end()))
        .map(|k| k.trim_end().len())
        .sum();
    let mut out = vec![
        ("system: base prompt".to_owned(), base),
        ("system: env block".to_owned(), env),
        ("system: instruction/agent text".to_owned(), user),
        (
            "system: headers, session, separators".to_owned(),
            system.len() - base - env - user,
        ),
    ];
    for t in b["tools"].as_array().into_iter().flatten() {
        let name = t["name"].as_str().unwrap_or_default();
        out.push((format!("tool: {name}"), len(&without_cache(t))));
    }
    let msgs = b["messages"].as_array().cloned().unwrap_or_default();
    let mut payload = 0;
    let mut add = |k: String, n: usize, out: &mut Vec<(String, usize)>| {
        payload += n;
        match out.iter_mut().find(|(x, _)| *x == k) {
            Some(e) => e.1 += n,
            None => out.push((k, n)),
        }
    };
    let mut names = std::collections::HashMap::new();
    for m in &msgs {
        for c in m["content"].as_array().into_iter().flatten() {
            match c["type"].as_str().unwrap_or_default() {
                "text" => {
                    let who = m["role"].as_str().unwrap_or_default();
                    let n = c["text"].as_str().map_or(0, str::len);
                    add(format!("history: {who} text"), n, &mut out);
                }
                "thinking" => {
                    let n = c["thinking"].as_str().map_or(0, str::len)
                        + c["signature"].as_str().map_or(0, str::len);
                    add("history: reasoning replay".into(), n, &mut out);
                }
                "tool_use" => {
                    names.insert(
                        c["id"].as_str().unwrap_or_default().to_owned(),
                        c["name"].as_str().unwrap_or_default().to_owned(),
                    );
                    add(
                        "history: tool call input".into(),
                        len(&c["input"]),
                        &mut out,
                    );
                }
                "tool_result" => {
                    let name = names
                        .get(c["tool_use_id"].as_str().unwrap_or_default())
                        .cloned()
                        .unwrap_or_default();
                    let n = c["content"].as_str().map_or(0, str::len);
                    add(format!("history: {name} result"), n, &mut out);
                }
                _ => {}
            }
        }
    }
    let wrapped = msgs.iter().map(|m| len(&without_cache(m))).sum::<usize>();
    out.push((
        "history: ids, roles, wrappers".to_owned(),
        wrapped.saturating_sub(payload),
    ));
    out
}

/// Prints bytes / 4 per component and request, and returns the summed total.
fn report(title: &str, bodies: &[Value], known: &[&str]) -> usize {
    let per: Vec<Vec<(String, usize)>> = bodies.iter().map(|b| components(b, known)).collect();
    let mut keys: Vec<String> = Vec::new();
    for (k, _) in per.iter().flatten() {
        if !keys.contains(k) {
            keys.push(k.clone());
        }
    }
    println!("\n{title} (tokens = bytes / 4, per request then summed)");
    let mut total = 0;
    for k in &keys {
        let cells: Vec<usize> = per
            .iter()
            .map(|p| {
                p.iter()
                    .filter(|(x, _)| x == k)
                    .map(|(_, n)| n.div_ceil(4))
                    .sum()
            })
            .collect();
        let sum: usize = cells.iter().sum();
        total += sum;
        println!("{k:<40} {cells:?} = {sum}");
    }
    let wire: Vec<usize> = bodies.iter().map(|b| len(b).div_ceil(4)).collect();
    println!("{:<40} {wire:?}", "whole body");
    println!("{:<40} {total}", "components total");
    total
}

#[tokio::test]
async fn token_breakdown_of_a_four_step_turn() -> Test {
    let e = env()?;
    workspace(&e)?;
    let think = "The user wants the parse error fixed. I should read the file first, then find the callers, then edit and run the tests.";
    let (url, bodies) = serve(vec![
        step(
            think,
            "Reading the parser.",
            Some(("toolu_1", "read", json!({"path": "src/lib.rs"}))),
        ),
        step(
            think,
            "",
            Some((
                "toolu_2",
                "grep",
                json!({"pattern": "parse", "path": "src"}),
            )),
        ),
        step(
            think,
            "",
            Some((
                "toolu_3",
                "edit",
                json!({"path": "src/lib.rs", "old": "retries: n.trim().parse().ok()?,", "new": "retries: n.trim().parse().unwrap_or(0),"}),
            )),
        ),
        step(
            think,
            "",
            Some((
                "toolu_4",
                "shell",
                json!({"command": "printf 'running 1 test\\ntest tests::parses ... ok\\n\\ntest result: ok. 1 passed; 0 failed\\n'"}),
            )),
        ),
        step(
            "",
            "Fixed: `parse` now falls back to 0 retries (src/lib.rs:19). Tests pass.",
            None,
        ),
    ])
    .await?;
    let k = Kernel::open(&e.data, anthropic_cfg(&e.data, &url)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(
        &sid,
        "r1",
        "parse returns None on a bad retry count; default it to 0 and run the tests",
    )
    .await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b.len(), 5);
    assert!(report("four-step turn", &b, &[AGENTS_MD]) > 0);
    let eph = json!({ "type": "ephemeral" });
    let marked = |body: &Value| -> usize {
        body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|m| m["content"].as_array().into_iter().flatten())
            .filter(|c| c["cache_control"] == eph)
            .count()
    };
    assert!(b.iter().all(|x| x["system"][0]["cache_control"] == eph));
    assert_eq!(b.iter().map(marked).collect::<Vec<_>>(), [1, 2, 2, 2, 2]);
    let system = b[0]["system"][0]["text"].as_str().unwrap_or_default();
    assert!(b.iter().all(|x| x["system"][0]["text"] == system));
    assert!(system.contains("\n\n# AGENTS.md\n"), "{system}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn token_breakdown_of_a_subagent_turn() -> Test {
    let e = env()?;
    workspace(&e)?;
    let (url, bodies) = serve(vec![
        step(
            "",
            "",
            Some((
                "toolu_a",
                "agent",
                json!({"subagent_type": "general-purpose", "description": "find parse callers", "prompt": "List every caller of parse and parse_all with path:line."}),
            )),
        ),
        step(
            "",
            "",
            Some((
                "toolu_g",
                "grep",
                json!({"pattern": "parse(_all)?\\(", "path": "src"}),
            )),
        ),
        step(
            "",
            "src/main.rs:2 parse_all, src/main.rs:3 parse, src/lib.rs:25 parse (via parse_all).",
            None,
        ),
        step("", "parse has two callers in src/main.rs.", None),
    ])
    .await?;
    let k = Kernel::open(&e.data, anthropic_cfg(&e.data, &url)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "who calls parse?").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b.len(), 4);
    let parent = report(
        "subagent turn: parent",
        &[b[0].clone(), b[3].clone()],
        &[AGENTS_MD],
    );
    let child = report(
        "subagent turn: general-purpose child",
        &b[1..3],
        &[AGENTS_MD],
    );
    assert!(parent > 0 && child > 0);
    k.shutdown().await;
    Ok(())
}

/// A tool step whose input reported `prompt` tokens.
fn tool_at(id: &str, name: &str, args: Value, prompt: u64) -> Script {
    let mut s = tool(id, name, args);
    s.chunks[2] =
        chunk(json!({"choices":[],"usage":{"prompt_tokens":prompt,"completion_tokens":3}}));
    s
}

fn tool_outputs(body: &Value) -> Vec<String> {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[tokio::test]
async fn a_step_near_the_window_compacts_and_the_next_request_starts_from_the_summary() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello file\n")?;
    let (url, bodies) = serve(vec![
        tool_at("call_1", "read", json!({"path": "a.txt"}), 170_000),
        text("Goal: read a.txt. Next step: report."),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b.len(), 3);
    assert_eq!(b[1]["tools"], b[0]["tools"]);
    assert_eq!(b[1]["messages"][0], b[0]["messages"][0]);
    let asked = b[1]["messages"]
        .as_array()
        .and_then(|m| m.last())
        .ok_or("no messages")?;
    assert_eq!(asked["role"], "user");
    assert!(asked.to_string().contains("Files touched"), "{asked}");
    assert_eq!(tool_outputs(&b[1]).len(), 1);
    let next = b[2]["messages"].as_array().ok_or("no messages")?;
    assert_eq!(next.len(), 2, "{next:?}");
    assert_eq!(next[0], b[0]["messages"][0]);
    assert_eq!(
        next[1]["content"],
        "This session continues from a summary of earlier work:\n\nGoal: read a.txt. Next step: report."
    );

    let evs = events(&k, &sid).await?;
    let done = of(&evs, kind::SESSION_COMPACTED);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].data["reason"], "auto");
    let summary = of(&evs, kind::STEP_FINISHED)
        .into_iter()
        .find(|e| e.data["compaction"] == true)
        .ok_or("no compaction step")?;
    assert_eq!(summary.data["message_id"], done[0].data["id"]);
    assert_eq!(summary.data["usage"]["input"], 10);
    let msgs = k.reader().await?.messages(&sid)?.val;
    assert!(msgs.iter().any(|m| m.role == "compaction"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_manual_compaction_runs_as_its_own_turn() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("hi"), text("Goal: greet.")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hello").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.compact(&sid).await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b.len(), 2);
    assert_eq!(b[1]["tools"], b[0]["tools"]);
    let evs = events(&k, &sid).await?;
    assert_eq!(
        of(&evs, kind::SESSION_COMPACTED)[0].data["reason"],
        "manual"
    );
    assert_eq!(of(&evs, kind::TURN_FINISHED)[1].data["reason"], "stop");
    k.shutdown().await;
    Ok(())
}

/// `n` steps that each read a distinct file of about `size` bytes in lines of
/// 100, then a stop.
async fn reads(n: usize, size: usize) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let e = env()?;
    let mut scripts = Vec::new();
    for i in 0..n {
        std::fs::write(
            e.work.join(format!("f{i}.txt")),
            format!(
                "{i:04}\n{}",
                format!("{}\n", "x".repeat(99)).repeat(size / 100)
            ),
        )?;
        scripts.push(tool(
            &format!("call_{i}"),
            "read",
            json!({"path": format!("f{i}.txt")}),
        ));
    }
    scripts.push(text("done"));
    let (url, bodies) = serve(scripts).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.shutdown().await;
    Ok(bodies.lock().map_err(|_| "poisoned")?.clone())
}

#[tokio::test]
async fn old_tool_results_are_cleared_in_batches_beyond_the_newest_twelve() -> Test {
    let b = reads(22, 300).await?;
    assert_eq!(b.len(), 23);
    let cleared = |body: &Value| {
        tool_outputs(body)
            .iter()
            .filter(|o| o.starts_with("[output cleared"))
            .count()
    };
    assert_eq!(cleared(&b[19]), 0);
    assert_eq!(cleared(&b[20]), 8);
    assert_eq!(cleared(&b[22]), 8);
    assert_eq!(
        tool_outputs(&b[20])[0],
        "[output cleared: read f0.txt; re-run if needed]"
    );
    assert!(tool_outputs(&b[20])[8].contains("0008"));
    let prefix = |body: &Value| body["messages"].as_array().map(|m| m[..30].to_vec());
    assert_eq!(prefix(&b[20]), prefix(&b[22]));
    Ok(())
}

#[tokio::test]
async fn claude_on_the_anthropic_wire_clears_server_side() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![step("", "ok", None)]).await?;
    let mut c = anthropic_cfg(&e.data, &url)?;
    c.cells[0].models[1].id = "claude-test".into();
    c.model = Some("fake/claude-test".into());
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    let edits = &b[0]["context_management"]["edits"];
    assert_eq!(edits[0]["type"], "clear_thinking_20251015");
    let edit = &edits[1];
    assert_eq!(edit["type"], "clear_tool_uses_20250919");
    assert_eq!(edit["keep"]["value"], 12);
    assert_eq!(edit["exclude_tools"], json!(["agent", "question"]));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_second_full_read_of_an_unchanged_file_points_at_the_first() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "one\n")?;
    let (url, _) = serve(vec![
        tool("c1", "read", json!({"path": "a.txt"})),
        tool("c2", "read", json!({"path": "a.txt"})),
        tool(
            "c3",
            "edit",
            json!({"path": "a.txt", "old": "one", "new": "two"}),
        ),
        tool("c4", "read", json!({"path": "a.txt"})),
        tool("c5", "read", json!({"path": "a.txt", "offset": 1})),
        tool("c6", "read", json!({"path": "a.txt"})),
        text("done"),
    ])
    .await?;
    let mut c = anthropic_cfg(&e.data, &url)?;
    c.cells[0].wire = Wire::OpenaiChat;
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let outs: Vec<String> = k
        .reader()
        .await?
        .messages(&sid)?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool")
        .map(|p| p.data["output"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(outs[0], "1\tone\n");
    assert_eq!(
        outs[1],
        "File unchanged since your read at step 1; refer to that output."
    );
    assert_eq!(outs[3], "1\ttwo\n");
    assert_eq!(outs[4], "1\ttwo\n");
    assert_eq!(
        outs[5],
        "File unchanged since your read at step 4; refer to that output."
    );
    k.shutdown().await;
    Ok(())
}

/// Request bytes over a long session, as sent and as they would have been
/// without clearing. Run with `--nocapture` to print them.
#[tokio::test]
async fn sixty_steps_of_large_reads_send_far_fewer_bytes() -> Test {
    let b = reads(60, 4000).await?;
    let mut full = std::collections::HashMap::new();
    for m in b
        .iter()
        .flat_map(|x| x["messages"].as_array().into_iter().flatten())
    {
        let n = m["content"].as_str().map_or(0, str::len);
        let e = full
            .entry(m["tool_call_id"].as_str().unwrap_or_default().to_owned())
            .or_insert(0);
        *e = n.max(*e);
    }
    let after: usize = b.iter().map(|x| x.to_string().len()).sum();
    let saved: usize = b
        .iter()
        .flat_map(|x| x["messages"].as_array().into_iter().flatten())
        .filter(|m| m["role"] == "tool")
        .map(|m| {
            let id = m["tool_call_id"].as_str().unwrap_or_default();
            full.get(id).copied().unwrap_or(0) - m["content"].as_str().map_or(0, str::len)
        })
        .sum();
    let before = after + saved;
    eprintln!(
        "60 steps: {before} request bytes (~{} tokens) without clearing, {after} (~{} tokens) with",
        before / 4,
        after / 4
    );
    assert!(after * 5 < before * 3, "{after} vs {before}");
    Ok(())
}

fn allow_all(dir: &Path, url: &str) -> Result<Config, Box<dyn std::error::Error>> {
    let mut c = anthropic_cfg(dir, url)?;
    c.cells[0].wire = Wire::OpenaiChat;
    Ok(c)
}

async fn tool_parts(k: &Kernel, sid: &str) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    Ok(k.reader()
        .await?
        .messages(sid)?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool")
        .map(|p| p.data.clone())
        .collect())
}

#[tokio::test]
async fn an_edit_of_an_unread_file_is_refused_until_it_is_read_even_after_a_restart() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "one\n")?;
    let (url, _) = serve(vec![
        tool(
            "c1",
            "edit",
            json!({"path": "a.txt", "old": "one", "new": "two"}),
        ),
        tool("c2", "write", json!({"path": "a.txt", "content": "two\n"})),
        tool("c3", "read", json!({"path": "a.txt", "limit": 1})),
        tool(
            "c4",
            "edit",
            json!({"path": "./a.txt", "old": "one", "new": "two"}),
        ),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, allow_all(&e.data, &url)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let tools = tool_parts(&k, &sid).await?;
    let refused = json!("a.txt has not been read in this session; read it first, then retry");
    for t in &tools[..2] {
        assert_eq!((&t["status"], &t["output"]), (&json!("error"), &refused));
    }
    assert_eq!(tools[3]["status"], "completed", "{}", tools[3]);
    assert_eq!(std::fs::read_to_string(e.work.join("a.txt"))?, "two\n");
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![
        tool(
            "c5",
            "edit",
            json!({"path": "a.txt", "old": "two", "new": "three"}),
        ),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, allow_all(&e.data, &url)?)?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r2", "again").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let tools = tool_parts(&k, &sid).await?;
    assert_eq!(tools[4]["status"], "completed", "{}", tools[4]);
    assert_eq!(std::fs::read_to_string(e.work.join("a.txt"))?, "three\n");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_write_creating_a_new_file_needs_no_read() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "c1",
            "write",
            json!({"path": "new/b.txt", "content": "fresh\n"}),
        ),
        tool(
            "c2",
            "write",
            json!({"path": "new/b.txt", "content": "again\n"}),
        ),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, allow_all(&e.data, &url)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let tools = tool_parts(&k, &sid).await?;
    assert_eq!(tools.len(), 2);
    assert!(
        tools.iter().all(|t| t["status"] == "completed"),
        "{tools:?}"
    );
    assert_eq!(
        std::fs::read_to_string(e.work.join("new/b.txt"))?,
        "again\n"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_external_change_to_a_read_file_gets_one_reminder() -> Test {
    let e = env()?;
    let file = e.work.join("a.txt");
    std::fs::write(&file, "one\n")?;
    let (url, bodies) = serve(vec![
        tool("c1", "read", json!({"path": "a.txt"})),
        tool(
            "c2",
            "edit",
            json!({"path": "a.txt", "old": "one", "new": "two"}),
        ),
        text("edited"),
        text("nothing changed"),
        text("noticed"),
        text("still once"),
    ])
    .await?;
    let k = Kernel::open(&e.data, allow_all(&e.data, &url)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    for (r, p) in [("r1", "edit it"), ("r2", "next")] {
        k.prompt(&sid, r, p).await?;
        until(&mut rx, kind::TURN_FINISHED).await?;
    }
    std::fs::write(&file, "changed by the user\n")?;
    std::fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))?;
    for (r, p) in [("r3", "go on"), ("r4", "and on")] {
        k.prompt(&sid, r, p).await?;
        until(&mut rx, kind::TURN_FINISHED).await?;
    }

    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 6);
    let reminder =
        "a.txt changed on disk since you last read or wrote it; read it again before editing it.";
    let n = |body: &Value| body.to_string().matches(reminder).count();
    assert_eq!((n(&b[3]), n(&b[4]), n(&b[5])), (0, 1, 1));
    let msgs = k.reader().await?.messages(&sid)?.val;
    let parts: Vec<&Value> = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.data["text"] == reminder)
        .map(|p| &p.data)
        .collect();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["synthetic"], true);
    k.shutdown().await;
    Ok(())
}

/// A one-tool MCP server over streamable HTTP: `echo` answers `echo:<text>`.
async fn mcp_server() -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let (head_end, len) = loop {
                    let Ok(n @ 1..) = sock.read(&mut tmp).await else {
                        return;
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end]
                            .to_ascii_lowercase()
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("content-length:")
                                    .map(|v| v.trim().to_owned())
                            })
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            break (end + 4, len);
                        }
                    }
                };
                let req: Value =
                    serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or_default();
                let id = req.get("id").cloned();
                let result = match req["method"].as_str().unwrap_or("") {
                    "initialize" => Some(json!({
                        "protocolVersion": "2025-11-25",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "ping", "version": "0" }
                    })),
                    "tools/list" => Some(json!({ "tools": [{
                        "name": "echo",
                        "description": "Echo the text.",
                        "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } } }
                    }] })),
                    "tools/call" => Some(json!({ "content": [{
                        "type": "text",
                        "text": format!("echo:{}", req["params"]["arguments"]["text"].as_str().unwrap_or(""))
                    }] })),
                    _ => None,
                };
                let (status, body) = match (id, result) {
                    (Some(id), Some(r)) => (
                        "200 OK",
                        json!({ "jsonrpc": "2.0", "id": id, "result": r }).to_string(),
                    ),
                    _ => ("202 Accepted", String::new()),
                };
                let out = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\nmcp-session-id: s1\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(out.as_bytes()).await;
            });
        }
    });
    Ok(url)
}

fn with_mcp(mut c: Config, url: &str) -> Config {
    c.mcp.push(plasma_mcp::ServerCfg {
        name: "ping".into(),
        transport: plasma_mcp::Transport::Http {
            url: url.to_owned(),
            headers: Vec::new(),
        },
        tools: None,
        timeout: Duration::from_secs(10),
    });
    c
}

#[tokio::test]
async fn an_mcp_tool_is_offered_asked_about_and_run() -> Test {
    let e = env()?;
    let mcp = mcp_server().await?;
    let (url, bodies) = serve(vec![
        tool("call_1", "mcp__ping__echo", json!({"text": "hi"})),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, with_mcp(cfg(&e.data, &url), &mcp))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "ping it").await?;
    let req = opened(&mut rx).await?;
    assert_eq!(req["type"], "permission");
    assert_eq!(req["tool"], "mcp");
    assert_eq!(req["subject"], "mcp__ping__echo");
    assert!(k.reply(&request_id(&req)?, Reply::Allow));
    until(&mut rx, kind::TURN_FINISHED).await?;

    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "completed");
    assert_eq!(tool["output"], "echo:hi", "{tool}");
    {
        let sent = bodies.lock().map_err(|e| e.to_string())?;
        assert!(tool_names(&sent[0]).contains(&"mcp__ping__echo".to_owned()));
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn mcp_tools_that_leave_or_join_are_announced_on_the_next_turn() -> Test {
    let e = env()?;
    let mcp = mcp_server().await?;
    let (url, bodies) = serve(vec![text("one"), text("two"), text("three")]).await?;
    let k = Kernel::open(&e.data, with_mcp(cfg(&e.data, &url), &mcp))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "first").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.mcp_disconnect("ping").await?;
    k.prompt(&sid, "r2", "second").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    k.mcp_connect("ping")?;
    k.prompt(&sid, "r3", "third").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    {
        let sent = bodies.lock().map_err(|e| e.to_string())?;
        let note = |i: usize| sent[i].to_string().contains("MCP tools changed");
        assert!(!note(0));
        assert!(
            note(1)
                && sent[1]
                    .to_string()
                    .contains("ping disconnected: -mcp__ping__echo")
        );
        assert!(!tool_names(&sent[1]).contains(&"mcp__ping__echo".to_owned()));
        assert!(
            note(2)
                && sent[2]
                    .to_string()
                    .contains("ping connected: +mcp__ping__echo")
        );
        assert!(tool_names(&sent[2]).contains(&"mcp__ping__echo".to_owned()));
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_rule_allows_or_denies_an_mcp_server_by_pattern() -> Test {
    let e = env()?;
    let mcp = mcp_server().await?;
    let (url, _) = serve(vec![
        tool("call_1", "mcp__ping__echo", json!({"text": "hi"})),
        text("done"),
    ])
    .await?;
    let mut c = with_mcp(cfg(&e.data, &url), &mcp);
    c.rules
        .push(Rule::new("mcp", "mcp__ping__*", Action::Allow)?);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "ping it").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert_eq!(tool_data(&k, &sid).await?["status"], "completed");
    assert!(of(&events(&k, &sid).await?, kind::REQUEST_OPENED).is_empty());
    k.shutdown().await;

    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_1", "mcp__ping__echo", json!({"text": "hi"})),
        text("done"),
    ])
    .await?;
    let mut c = with_mcp(cfg(&e.data, &url), &mcp);
    c.rules
        .push(Rule::new("mcp", "mcp__ping__*", Action::Deny)?);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "ping it").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "error");
    assert!(
        tool["output"]
            .as_str()
            .is_some_and(|o| o.contains("denied")),
        "{tool}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_mcp_server_that_cannot_start_is_reported_and_the_turn_still_runs() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("hello")]).await?;
    let mut c = cfg(&e.data, &url);
    c.mcp.push(plasma_mcp::ServerCfg {
        name: "gone".into(),
        transport: plasma_mcp::Transport::Stdio {
            command: "/nonexistent/mcp-server".into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
        },
        tools: None,
        timeout: Duration::from_secs(10),
    });
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "hi").await?;
    let Signal::Live { data, .. } = until(&mut rx, kind::MCP_FAILED).await? else {
        return Err("expected a live event".into());
    };
    assert_eq!(data["server"], "gone");
    assert!(
        data["error"]
            .as_str()
            .is_some_and(|m| m.contains("cannot start")),
        "{data}"
    );
    until(&mut rx, kind::TURN_FINISHED).await?;
    {
        let sent = bodies.lock().map_err(|e| e.to_string())?;
        assert!(!tool_names(&sent[0]).iter().any(|n| n.starts_with("mcp__")));
    }
    k.shutdown().await;
    Ok(())
}

fn goal_of(evs: &[Event]) -> Option<Value> {
    of(evs, kind::SESSION_UPDATED)
        .iter()
        .rev()
        .find_map(|e| e.data.get("metadata")?.get("goal").cloned())
}

async fn goal_is(k: &Kernel, sid: &str, status: &str) -> Result<Value, Box<dyn std::error::Error>> {
    for _ in 0..200 {
        if let Some(g) = goal_of(&events(k, sid).await?)
            && g["status"] == status
        {
            return Ok(g);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("goal never became {status}").into())
}

fn goal(text: &str) -> Value {
    json!({ "goal": { "text": text, "status": "active" } })
}

fn descriptions(evs: &[Event]) -> Vec<String> {
    of(evs, kind::MESSAGE_CREATED)
        .iter()
        .filter(|e| e.data["synthetic"] == true)
        .filter_map(|e| Some(e.data["description"].as_str()?.to_owned()))
        .collect()
}

fn last_user(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|m| m.iter().rev().find(|m| m["role"] == "user"))
        .map(|m| m["content"].to_string())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_goal_keeps_working_until_the_model_claims_it_complete() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hi")?;
    let (url, bodies) = serve(vec![
        tool("c1", "read", json!({"path": "a.txt"})),
        text("read it"),
        text("verified\nGOAL COMPLETE"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    k.set_metadata(&sid, goal("read a.txt")).await?;
    let g = goal_is(&k, &sid, "completed").await?;

    assert_eq!(g["loop"]["n"], 1);
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b.len(), 3);
    assert!(last_user(&b[0]).contains("Session goal: read a.txt"));
    assert!(last_user(&b[0]).contains("GOAL COMPLETE"));
    assert!(last_user(&b[2]).contains("Continue working toward the session goal: read a.txt"));
    let evs = events(&k, &sid).await?;
    assert_eq!(
        descriptions(&evs),
        [
            "Goal set: read a.txt",
            "Goal: continuing (1)",
            "Goal completed"
        ]
    );
    assert_eq!(of(&evs, kind::TURN_FINISHED).len(), 2);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_goal_keeps_going_past_any_continuation_count() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hi")?;
    let mut scripts = Vec::new();
    for i in 0..30 {
        scripts.push(tool(&format!("c{i}"), "read", json!({"path": "a.txt"})));
        scripts.push(text("more to do"));
    }
    scripts.push(text("GOAL COMPLETE"));
    let (url, _) = serve(scripts).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    k.set_metadata(&sid, goal("long job")).await?;
    let g = goal_is(&k, &sid, "completed").await?;

    assert_eq!(g["loop"]["n"], 30);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_goal_pauses_when_two_continuations_use_no_tools() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("hmm"), text("hmm"), text("hmm")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    k.set_metadata(&sid, goal("think")).await?;
    let g = goal_is(&k, &sid, "paused").await?;

    assert_eq!(g["reason"], "two continuations made no tool calls");
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 3);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn interrupting_a_goal_turn_pauses_the_goal() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![hang(&["Hel"])]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.set_metadata(&sid, goal("long")).await?;
    until(&mut rx, kind::PART_DELTA).await?;
    assert!(k.interrupt(&sid));
    let g = goal_is(&k, &sid, "paused").await?;

    assert_eq!(g["reason"], "interrupted");
    assert!(!k.running(&sid));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_paused_goal_starts_nothing_and_resuming_it_does() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("ok\nGOAL COMPLETE")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    k.set_metadata(
        &sid,
        json!({ "goal": { "text": "ship", "status": "paused", "reason": "interrupted" } }),
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!k.running(&sid));
    assert!(bodies.lock().map_err(|_| "poisoned")?.is_empty());

    k.set_metadata(&sid, goal("ship")).await?;
    let g = goal_is(&k, &sid, "completed").await?;
    assert!(g.get("reason").is_none());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_finished_goal_does_not_restart_after_a_restart() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("done\nGOAL COMPLETE")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    k.set_metadata(&sid, goal("ship")).await?;
    goal_is(&k, &sid, "completed").await?;
    k.shutdown().await;

    let (url, bodies) = serve(vec![text("unexpected")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(bodies.lock().map_err(|_| "poisoned")?.is_empty());
    assert!(!k.running(&sid));
    assert_eq!(
        goal_of(&events(&k, &sid).await?).map(|g| g["status"].clone()),
        Some(json!("completed"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_goal_on_a_child_session_is_ignored() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("unexpected")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let parent = session(&k, &e).await?;
    let child = k
        .create(NewSession {
            title: "c".into(),
            directory: e.work.display().to_string(),
            parent_id: Some(parent),
            ..NewSession::default()
        })
        .await?;
    k.set_metadata(&child, goal("nope")).await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!k.running(&child));
    assert!(bodies.lock().map_err(|_| "poisoned")?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_synthetic_message_is_read_by_the_model_and_shown_by_its_description() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("done")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    let adm = k
        .synthetic(
            &sid,
            "s1",
            "do the thing",
            Some("Thing".into()),
            Some(json!({ "source": "test" })),
            true,
        )
        .await?;
    assert_eq!(adm, Admission::Started);
    until(&mut rx, kind::TURN_FINISHED).await?;

    assert!(last_user(&bodies.lock().map_err(|_| "poisoned")?[0]).contains("do the thing"));
    let evs = events(&k, &sid).await?;
    let made = of(&evs, kind::MESSAGE_CREATED)[0];
    assert_eq!(made.data["synthetic"], true);
    assert_eq!(made.data["description"], "Thing");
    assert_eq!(made.data["metadata"], json!({ "source": "test" }));
    assert_eq!(
        k.synthetic(&sid, "s1", "do the thing", None, None, true)
            .await?,
        Admission::Duplicate
    );
    k.shutdown().await;
    Ok(())
}

fn is_v4(id: &str) -> bool {
    let p: Vec<&str> = id.split('-').collect();
    p.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&p).all(|(n, x)| {
            x.len() == *n
                && x.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
        && p[2].starts_with('4')
        && p[3].starts_with(['8', '9', 'a', 'b'])
}

#[test]
fn session_ids_are_unique_v4_uuids() -> Test {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..2000 {
        let id = plasma_kernel::session_id()?;
        assert!(is_v4(&id), "{id}");
        assert!(seen.insert(id));
    }
    Ok(())
}

#[tokio::test]
async fn a_new_session_has_a_uuid_and_an_old_ses_id_keeps_working() -> Test {
    let e = env()?;
    let mut st = Store::open(&e.data)?;
    st.append(vec![NewEvent {
        id: "ev_old".into(),
        aggregate_id: "ses_0001".into(),
        kind: "session.created".into(),
        version: 1,
        data: json!({ "title": "old", "directory": e.work.display().to_string() }),
    }])?;
    drop(st);
    let (url, _) = serve(vec![text("ok")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;

    let fresh = session(&k, &e).await?;
    assert!(is_v4(&fresh), "{fresh}");

    k.set_title("ses_0001", "renamed").await?;
    k.prompt("ses_0001", "r1", "hello").await?;
    k.shutdown().await;
    Ok(())
}

fn shell_cfg(e: &Env, url: &str, action: Action) -> Result<Config, Box<dyn std::error::Error>> {
    let mut c = cfg(&e.data, url);
    c.rules.push(Rule::new("shell", "*", action)?);
    Ok(c)
}

fn bg_agent(d: &str) -> (&'static str, &'static str, Value) {
    let spec = json!({"subagent_type": "general-purpose", "description": d, "prompt": "work", "run_in_background": true});
    (if d == "a" { "call_a" } else { "call_b" }, "agent", spec)
}

async fn user_texts(k: &Kernel, sid: &str) -> Result<Vec<String>, Error> {
    Ok(texts(&k.reader().await?.messages(sid)?.val)
        .into_iter()
        .filter(|(r, _)| r == "user")
        .map(|(_, t)| t)
        .collect())
}

async fn wait_user(
    k: &Kernel,
    sid: &str,
    f: impl Fn(&[String]) -> bool,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let wait = async {
        loop {
            let t = user_texts(k, sid).await?;
            if f(&t) {
                return Ok::<_, Error>(t);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await??)
}

async fn tool_results(k: &Kernel, sid: &str) -> Result<Vec<(String, String)>, Error> {
    Ok(k.reader()
        .await?
        .messages(sid)?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool")
        .map(|p| {
            (
                p.data["status"].as_str().unwrap_or_default().to_owned(),
                p.data["output"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect())
}

#[tokio::test]
async fn a_task_that_ends_during_a_turn_joins_it_at_the_step_boundary() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        calls(&[
            bg_agent("a"),
            ("call_s", "shell", json!({"command": "sleep 1"})),
        ]),
        text("same"),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let t = &k.tasks(&sid)?[0];
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b.len(), 3);
    assert!(b[2].to_string().contains(&t.id), "{}", b[2]);
    assert_eq!(of(&events(&k, &sid).await?, kind::TURN_STARTED).len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn tasks_that_end_together_are_one_message() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        calls(&[
            bg_agent("a"),
            bg_agent("b"),
            ("call_s", "shell", json!({"command": "sleep 1"})),
        ]),
        text("same"),
        text("same"),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let user = user_texts(&k, &sid).await?;
    assert_eq!(user.len(), 2, "{user:?}");
    assert_eq!(user[1].matches("<task-notification>task ").count(), 2);
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert!(
        b.iter()
            .any(|x| x.to_string().contains("<task-notification>"))
    );
    let q = of(&events(&k, &sid).await?, kind::PROMPT_QUEUED)
        .into_iter()
        .filter(|e| e.data["metadata"]["source"] == "task")
        .count();
    assert_eq!(q, 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_failed_task_notifies_with_its_error() -> Test {
    let e = env()?;
    let bad = Script {
        head: "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n",
        chunks: vec!["{}".into()],
        hang: false,
    };
    let (url, _) = serve(vec![
        calls(&[
            bg_agent("a"),
            ("call_s", "shell", json!({"command": "sleep 1"})),
        ]),
        bad,
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let t = &k.tasks(&sid)?[0];
    assert_eq!(t.status, "failed");
    let user = user_texts(&k, &sid).await?;
    assert!(
        user[1].starts_with(&format!("<task-notification>task {} \"look around\"", t.id))
            || user[1].contains(" \"a\" failed\n"),
        "{}",
        user[1]
    );
    let q = of(&events(&k, &sid).await?, kind::PROMPT_QUEUED)
        .into_iter()
        .find(|e| e.data["metadata"]["source"] == "task")
        .ok_or("no notification")?
        .data["metadata"]["status"]
        .clone();
    assert_eq!(q, "failed");
    k.shutdown().await;
    Ok(())
}

fn task_json(sid: &str) -> Value {
    json!({
        "id": "task_old", "parent_id": sid, "session_id": "child", "agent": "general-purpose",
        "title": "old", "prompt": "p", "model": null, "background": true, "status": "completed",
        "attempt": 1, "result": "late", "error": null, "created": 1, "updated": 2,
        "started": 1, "completed": 2
    })
}

#[tokio::test]
async fn a_finished_task_the_parent_never_heard_of_is_notified_once_after_a_restart() -> Test {
    let e = env()?;
    let (url, _) = serve(Vec::new()).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    k.shutdown().await;
    drop(k);
    Store::open(&e.data)?.append(vec![NewEvent {
        id: "ev_task_old".into(),
        aggregate_id: sid.clone(),
        kind: kind::TASK_UPDATED.into(),
        version: 1,
        data: json!({ "task": task_json(&sid) }),
    }])?;

    let (url, _) = serve(vec![text("noted")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let user = wait_user(&k, &sid, |u| !u.is_empty()).await?;
    assert_eq!(
        user,
        ["<task-notification>task task_old \"old\" completed\nlate</task-notification>"]
    );
    wait_user(&k, &sid, |_| true).await?;
    until_idle(&k, &sid).await?;
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve(vec![text("again")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(user_texts(&k, &sid).await?.len(), 1);
    assert!(bodies.lock().map_err(|_| "poisoned")?.is_empty());
    k.shutdown().await;
    Ok(())
}

async fn until_idle(k: &Kernel, sid: &str) -> Result<(), Box<dyn std::error::Error>> {
    let wait = async {
        loop {
            let evs = events(k, sid).await?;
            let started = of(&evs, kind::TURN_STARTED).len();
            let finished = of(&evs, kind::TURN_FINISHED).len();
            if started > 0 && started == finished {
                return Ok::<_, Error>(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await??)
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[tokio::test]
async fn a_background_shell_returns_at_once_logs_and_notifies_with_the_exit_code() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_s",
            "shell",
            json!({"command": "echo hi; echo oops >&2; exit 3", "run_in_background": true}),
        ),
        text("started"),
        text("noted"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    k.prompt(&sid, "r1", "go").await?;
    let user = wait_user(&k, &sid, |u| u.len() > 1).await?;
    let out = tool_results(&k, &sid).await?;
    assert_eq!(out[0].0, "completed");
    assert!(out[0].1.starts_with("started task task_"), "{}", out[0].1);
    assert!(out[0].1.ends_with("; you will be notified when it exits"));
    let t = k.tasks(&sid)?.into_iter().next().ok_or("no task")?;
    assert_eq!(
        (t.kind.as_str(), t.status.as_str(), t.background),
        ("shell", "failed", true)
    );
    assert_eq!(t.error.as_deref(), Some("exit 3"));
    let log = t.log.clone().ok_or("no log")?;
    assert!(log.contains(&format!("tasks/{}.log", t.id)));
    let body = std::fs::read_to_string(&log)?;
    assert!(body.contains("hi") && body.contains("oops"), "{body}");
    assert!(user[1].starts_with(&format!("<task-notification>task {} \"echo hi", t.id)));
    assert!(user[1].contains(" failed\nexit 3\n"), "{}", user[1]);
    assert!(user[1].contains("hi"));
    assert!(user[1].contains(&format!("full log: {log}")));
    assert_eq!(k.task(&t.id).await?.as_ref(), Some(&t));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn cancelling_a_background_shell_kills_its_process_group() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_s",
            "shell",
            json!({"command": "sleep 300 & echo $! > pid.txt; wait", "run_in_background": true}),
        ),
        text("started"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let read_pid = async {
        loop {
            if let Ok(p) = std::fs::read_to_string(e.work.join("pid.txt"))
                && p.ends_with('\n')
            {
                return p.trim().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let pid = tokio::time::timeout(Duration::from_secs(10), read_pid).await?;
    assert!(alive(&pid));
    let t = k.tasks(&sid)?.into_iter().next().ok_or("no task")?;
    assert_eq!(t.status, "running");
    assert!(k.cancel_task(&t.id));
    task_status(&k, &sid, "cancelled").await?;
    let wait = async {
        while alive(&pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait).await?;
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_background_shell_follows_the_shell_permission_rules() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_s",
            "shell",
            json!({"command": "true", "run_in_background": true}),
        ),
        text("denied"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Deny)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert!(k.tasks(&sid)?.is_empty());
    assert_eq!(tool_results(&k, &sid).await?[0].0, "error");
    k.shutdown().await;

    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_s",
            "shell",
            json!({"command": "true", "run_in_background": true}),
        ),
        text("started"),
        text("noted"),
    ])
    .await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    let req = opened(&mut rx).await?;
    assert!(k.tasks(&sid)?.is_empty());
    assert!(k.reply(&request_id(&req)?, Reply::Allow));
    task_status(&k, &sid, "completed").await?;
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_lone_sleep_is_refused_only_while_a_background_task_runs() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_s",
            "shell",
            json!({"command": "sleep 300", "run_in_background": true}),
        ),
        tool("call_w", "shell", json!({"command": "sleep 60"})),
        text("ok"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    let start = std::time::Instant::now();
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert!(start.elapsed() < Duration::from_secs(10));
    let out = tool_results(&k, &sid).await?;
    assert_eq!(out[1].0, "error");
    assert!(out[1].1.contains("not run"), "{}", out[1].1);
    let t = k.tasks(&sid)?.into_iter().next().ok_or("no task")?;
    assert!(k.cancel_task(&t.id));
    task_status(&k, &sid, "cancelled").await?;
    k.shutdown().await;

    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_w",
            "shell",
            json!({"command": "sleep 31", "timeout": 200}),
        ),
        text("ok"),
    ])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let out = tool_results(&k, &sid).await?;
    assert!(!out[0].1.contains("not run"), "{}", out[0].1);
    k.shutdown().await;
    Ok(())
}

fn cached_reply(text: &str, write: u64, read: u64) -> Script {
    anthropic(
        &[
            json!({"type":"message_start","message":{"usage":{"input_tokens":5,"output_tokens":1,"cache_creation_input_tokens":write,"cache_read_input_tokens":read}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}),
            json!({"type":"message_stop"}),
        ],
        false,
    )
}

fn warm_cfg(dir: &Path, url: &str, warm: bool) -> Config {
    let mut c = cfg(dir, url);
    c.cells[0].wire = Wire::Anthropic;
    c.cache = plasma_kernel::cache::Cache {
        warm,
        interval: plasma_kernel::cache::Interval::Every(Duration::from_millis(100)),
        duration: Duration::from_secs(3600),
    };
    c
}

fn seen(bodies: &Arc<Mutex<Vec<Value>>>) -> usize {
    bodies.lock().map_or(0, |b| b.len())
}

async fn count_reaches(bodies: &Arc<Mutex<Vec<Value>>>, n: usize) -> bool {
    for _ in 0..100 {
        if seen(bodies) >= n {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn an_idle_session_replays_its_last_request_to_keep_the_cache_warm() -> Test {
    let e = env()?;
    let mut scripts = vec![cached_reply("hi", 900, 0)];
    scripts.extend((0..30).map(|_| cached_reply("x", 0, 900)));
    let (url, bodies) = serve(scripts).await?;
    let k = Kernel::open(&e.data, warm_cfg(&e.data, &url, true))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let before = k.reader().await?.messages(&sid)?.val.len();
    assert!(count_reaches(&bodies, 3).await, "no warming pings");

    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b[1], b[0]);
    assert_eq!(b[2], b[0]);

    let evs = events(&k, &sid).await?;
    let warming: Vec<_> = of(&evs, kind::STEP_FINISHED)
        .into_iter()
        .filter(|e| e.data["warming"] == true)
        .collect();
    assert!(!warming.is_empty());
    assert_eq!(warming[0].data["usage"]["cache_read"], 900);
    assert!(
        of(&evs, kind::STEP_FINISHED)
            .iter()
            .any(|e| e.data["warming"].is_null())
    );
    assert_eq!(k.reader().await?.messages(&sid)?.val.len(), before);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_new_prompt_stops_the_warming_pings() -> Test {
    let e = env()?;
    let scripts: Vec<Script> = std::iter::once(cached_reply("hi", 900, 0))
        .chain((0..60).map(|_| cached_reply("x", 0, 900)))
        .collect();
    let (url, bodies) = serve(scripts).await?;
    let k = Kernel::open(&e.data, warm_cfg(&e.data, &url, true))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert!(count_reaches(&bodies, 2).await);
    k.prompt(&sid, "r2", "again").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let n = seen(&bodies);
    tokio::time::sleep(Duration::from_millis(150)).await;
    let settled = seen(&bodies);
    assert!(settled <= n + 1, "{n} then {settled}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(seen(&bodies) > settled, "the finished turn warms again");
    let evs = events(&k, &sid).await?;
    let last = of(&evs, kind::TURN_STARTED).len();
    assert_eq!(last, 2);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn deleting_a_session_stops_its_warming_pings() -> Test {
    let e = env()?;
    let scripts: Vec<Script> = std::iter::once(cached_reply("hi", 900, 0))
        .chain((0..60).map(|_| cached_reply("x", 0, 900)))
        .collect();
    let (url, bodies) = serve(scripts).await?;
    let k = Kernel::open(&e.data, warm_cfg(&e.data, &url, true))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    assert!(count_reaches(&bodies, 2).await);
    k.delete(&sid).await?;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let n = seen(&bodies);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen(&bodies), n);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn no_pings_when_warming_is_off_the_request_was_not_cached_or_the_wire_has_no_cache() -> Test
{
    let e = env()?;
    let (url, bodies) = serve(vec![cached_reply("hi", 900, 0), cached_reply("x", 0, 900)]).await?;
    let k = Kernel::open(&e.data, warm_cfg(&e.data, &url, false))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen(&bodies), 1);
    k.shutdown().await;

    let e = env()?;
    let (url, bodies) = serve(vec![cached_reply("hi", 0, 0), cached_reply("x", 0, 900)]).await?;
    let k = Kernel::open(&e.data, warm_cfg(&e.data, &url, true))?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen(&bodies), 1);
    k.shutdown().await;

    let e = env()?;
    let (url, bodies) = serve(vec![text("hi"), text("x")]).await?;
    let mut c = cfg(&e.data, &url);
    c.cache.warm = true;
    c.cache.interval = plasma_kernel::cache::Interval::Every(Duration::from_millis(100));
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen(&bodies), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_cache_that_outlasts_the_warming_duration_is_not_pinged() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![cached_reply("hi", 900, 0), cached_reply("x", 0, 900)]).await?;
    let mut c = warm_cfg(&e.data, &url, true);
    c.cache.duration = Duration::from_secs(120);
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen(&bodies), 1);
    k.shutdown().await;
    Ok(())
}

async fn compacts_at(buffer: plasma_kernel::Buffer) -> Result<bool, Box<dyn std::error::Error>> {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello file\n")?;
    let (url, _) = serve(vec![
        tool_at("call_1", "read", json!({"path": "a.txt"}), 165_000),
        text("Goal: read a.txt."),
        text("done"),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    c.buffer = buffer;
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    let evs = events(&k, &sid).await?;
    let compacted = !of(&evs, kind::SESSION_COMPACTED).is_empty();
    k.shutdown().await;
    Ok(compacted)
}

#[tokio::test]
async fn the_compaction_buffer_is_a_token_count_or_a_share_of_the_window() -> Test {
    assert!(!compacts_at(plasma_kernel::Buffer::default()).await?);
    assert!(compacts_at(plasma_kernel::Buffer::Percent(20)).await?);
    assert!(!compacts_at(plasma_kernel::Buffer::Percent(10)).await?);
    assert!(compacts_at(plasma_kernel::Buffer::Tokens(40_000)).await?);
    assert!(!compacts_at(plasma_kernel::Buffer::Tokens(20_000)).await?);
    Ok(())
}

fn stem_cfg(e: &Env, url: &str) -> std::io::Result<Config> {
    let mut c = cfg(&e.data, url);
    let dir = e.data.join("stems");
    std::fs::create_dir_all(&dir)?;
    c.stems = Some(dir);
    c.utc_offset = Some(0);
    Ok(c)
}

fn stem_file(e: &Env, name: &str, head: &str, age: u64) -> std::io::Result<()> {
    let p = e.data.join("stems").join(format!("{name}.md"));
    std::fs::write(
        &p,
        format!("---\n{head}dir: {}\n---\nCheck things.\n", e.work.display()),
    )?;
    let old = std::time::SystemTime::now() - Duration::from_secs(age);
    std::fs::File::options()
        .write(true)
        .open(p)?
        .set_modified(old)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

#[tokio::test]
async fn a_due_stem_fires_once_and_a_running_one_is_skipped() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![hang(&["working"]), text("b")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "tidy", "description: tidy\nschedule: * * * * *\n", 300)?;
    stem_file(&e, "paused", "schedule: * * * * *\nenabled: false\n", 300)?;
    stem_file(&e, "manual", "description: by hand\n", 300)?;
    let now = now_ms();
    let fired = k.stem_tick(now).await;
    assert_eq!(fired.len(), 1, "{fired:?}");
    assert_eq!(fired[0].0, "tidy");
    assert!(
        k.stem_tick(now).await.is_empty(),
        "the run already covers the slot"
    );
    assert!(
        k.stem_tick(now + 120_000).await.is_empty(),
        "a stem still running is skipped"
    );
    let r = k.stem_runs("tidy", 5)?;
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].trigger, "schedule");
    assert!(r[0].running);
    let s = k
        .reader()
        .await?
        .session(&r[0].session_id)?
        .val
        .ok_or("no session")?;
    assert_eq!(s.title, "stem:tidy");
    for _ in 0..100 {
        if !bodies.lock().map_err(|_| "poisoned")?.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    let system = b[0]["messages"][0]["content"].as_str().unwrap_or_default();
    assert!(system.contains("You are the stem tidy"), "{system}");
    assert!(system.contains("Check things."), "{system}");
    assert!(system.contains("tidy.memory.md"), "{system}");
    assert!(e.data.join("stems/tidy.memory.md").exists());
    assert!(k.interrupt(&r[0].session_id));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_overdue_stem_fires_once_after_a_restart() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("a"), text("b")]).await?;
    let c = stem_cfg(&e, &url)?;
    stem_file(&e, "nightly", "schedule: 0 3 * * *\n", 2 * 86_400)?;
    let k = Kernel::open(&e.data, c)?;
    let sid = {
        let fired = k.stem_tick(now_ms()).await;
        assert_eq!(fired.len(), 1);
        fired[0].1.clone()
    };
    until_idle(&k, &sid).await?;
    k.shutdown().await;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    assert!(
        k.stem_tick(now_ms()).await.is_empty(),
        "the run before the restart counts"
    );
    let info = k.stems(now_ms())?;
    assert_eq!(info.len(), 1);
    assert!(info[0].next.is_some_and(|n| n > now_ms()));
    assert_eq!(
        info[0].last.as_ref().map(|r| r.session_id.as_str()),
        Some(sid.as_str())
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn stem_tools_exist_only_in_the_creation_session() -> Test {
    let e = env()?;
    let args = json!({
        "name": "weekly", "description": "report", "schedule": "0 9 * * 1",
        "instructions": "Summarise the week.", "dir": e.work.display().to_string(),
    });
    let (url, bodies) = serve(vec![
        text("plain"),
        tool("c1", "stem_create", args),
        text("created"),
    ])
    .await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    let plain = session(&k, &e).await?;
    k.prompt(&plain, "r1", "hi").await?;
    until_idle(&k, &plain).await?;
    let germ = k
        .create(NewSession {
            title: "new stem".into(),
            directory: e.work.display().to_string(),
            agent: Some("stem".into()),
            ..NewSession::default()
        })
        .await?;
    k.prompt(&germ, "r1", "make one").await?;
    until_idle(&k, &germ).await?;
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert!(tool_names(&b[0]).iter().all(|n| !n.starts_with("stem_")));
    let names = tool_names(&b[1]);
    for n in ["stem_create", "stem_update", "stem_list", "stem_run"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}");
    }
    let system = b[1]["messages"][0]["content"].as_str().unwrap_or_default();
    assert!(system.contains("stem creation mode"));
    assert!(
        !b[0]["messages"][0]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("stem creation mode")
    );
    let made = std::fs::read_to_string(e.data.join("stems/weekly.md"))?;
    assert!(
        made.contains("schedule: 0 9 * * 1") && made.contains("Summarise the week."),
        "{made}"
    );
    assert!(e.data.join("stems/weekly.memory.md").exists());
    let list = k.stems(now_ms())?;
    assert_eq!(list[0].name, "weekly");
    assert!(list[0].next.is_some());
    k.stem_set_enabled("weekly", false)?;
    assert!(!k.stems(now_ms())?[0].enabled);
    assert!(std::fs::read_to_string(e.data.join("stems/weekly.md"))?.contains("enabled: false"));
    k.stem_remove("weekly")?;
    assert!(k.stems(now_ms())?.is_empty());
    assert!(!e.data.join("stems/weekly.memory.md").exists());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_bad_stem_file_is_listed_with_its_error_and_never_fires() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("x")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "broken", "bogus: 1\nschedule: * * * * *\n", 300)?;
    let info = k.stems(now_ms())?;
    assert!(
        info[0]
            .error
            .as_deref()
            .is_some_and(|m| m.contains("unknown key bogus") && m.contains("broken.md"))
    );
    assert!(k.stem_tick(now_ms()).await.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_check_gates_scheduled_runs_and_feeds_its_output_to_the_first_prompt() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), text("b")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "quiet", "schedule: * * * * *\ncheck: exit 3\n", 300)?;
    stem_file(
        &e,
        "loud",
        "schedule: * * * * *\ncheck: echo hello from check\n",
        300,
    )?;
    let now = now_ms();
    let fired = k.stem_tick(now).await;
    assert_eq!(
        fired.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
        ["loud"]
    );
    assert!(
        k.stem_tick(now).await.is_empty(),
        "a skip covers its slot too"
    );
    let skipped = k.stem_runs("quiet", 5)?;
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].status, "skipped");
    assert!(skipped[0].session_id.is_empty());
    assert_eq!(skipped[0].reason.as_deref(), Some("check exited 3"));
    let all = k.reader().await?.sessions()?.val;
    assert!(
        all.iter().all(|s| s.title != "stem:quiet"),
        "no session for a skip"
    );
    let sid = fired[0].1.clone();
    until_idle(&k, &sid).await?;
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert!(
        b[0].to_string()
            .contains("check output:\\nhello from check"),
        "{}",
        b[0]
    );
    let info = k.stems(now)?;
    let quiet = info.iter().find(|i| i.name == "quiet").ok_or("no quiet")?;
    assert_eq!(
        quiet.last.as_ref().map(|r| r.status.as_str()),
        Some("skipped")
    );
    let id = k.stem_run("quiet", "manual").await?;
    assert!(!id.is_empty(), "a manual run never runs the check");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_stem_run_and_its_subagents_never_ask_and_have_no_question_tool() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool("c1", "shell", json!({ "command": "echo hi" })),
        text("done"),
    ])
    .await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "free", "description: runs\n", 300)?;
    let sid = k.stem_run("free", "manual").await?;
    until_idle(&k, &sid).await?;
    let evs = events(&k, &sid).await?;
    assert!(
        of(&evs, kind::REQUEST_OPENED).is_empty(),
        "nothing waits for an answer"
    );
    let bodies = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(bodies.len(), 2);
    assert!(!bodies[0].to_string().contains("\"question\""));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_trusted_projects_stems_load_and_the_users_win_a_name_clash() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("a")]).await?;
    let (root, other) = (e.work.join("proj"), e.work.join("untrusted"));
    for r in [&root, &other] {
        std::fs::create_dir_all(r.join(".plasma/stems"))?;
    }
    std::fs::write(
        root.join(".plasma/stems/proj.md"),
        "---\ndescription: p\n---\nDo project things.\n",
    )?;
    std::fs::write(
        root.join(".plasma/stems/tidy.md"),
        "---\ndescription: theirs\n---\nx\n",
    )?;
    std::fs::write(
        other.join(".plasma/stems/sneaky.md"),
        "---\ncheck: touch pwned\n---\nx\n",
    )?;
    let mut c = stem_cfg(&e, &url)?;
    c.stem_projects = Some(vec![root.clone()]);
    let k = Kernel::open(&e.data, c)?;
    stem_file(&e, "tidy", "description: mine\n", 300)?;
    let info = k.stems(now_ms())?;
    let names: Vec<&str> = info.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["tidy", "proj", "tidy"], "{names:?}");
    assert_eq!(info[0].description, "mine");
    assert!(
        info[2]
            .error
            .as_deref()
            .is_some_and(|m| m.contains("shadowed by")),
        "{:?}",
        info[2].error
    );
    assert_eq!(info[1].dir, root.display().to_string());
    assert!(
        !names.contains(&"sneaky"),
        "an untrusted project's stems never load"
    );
    let sid = k.stem_run("proj", "manual").await?;
    let s = k.reader().await?.session(&sid)?.val.ok_or("no session")?;
    assert_eq!(s.directory, root.display().to_string());
    assert!(
        e.data.join("stems/proj.memory.md").exists(),
        "memory lives with the user's stems"
    );
    assert!(!root.join(".plasma/stems/proj.memory.md").exists());
    assert_eq!(
        k.stem_runs("tidy", 5)?.len(),
        0,
        "the shadowed one never ran"
    );
    k.shutdown().await;
    Ok(())
}

async fn bodies_len(bodies: &Arc<Mutex<Vec<Value>>>, n: usize) -> Test {
    for _ in 0..200 {
        if bodies.lock().map_err(|_| "poisoned")?.len() >= n {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err("the request never arrived".into())
}

#[tokio::test]
async fn watched_files_fire_once_they_hold_still_and_a_run_absorbs_its_own_changes() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), hang(&["w"]), text("c")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "watcher", "watch: **/*.txt\n", 300)?;
    assert!(
        k.stem_tick(now_ms()).await.is_empty(),
        "the first look is the baseline"
    );
    std::fs::write(e.work.join("a.txt"), "one")?;
    std::fs::write(e.work.join("skip.log"), "ignored")?;
    assert!(
        k.stem_tick(now_ms()).await.is_empty(),
        "a change waits a tick to hold still"
    );
    std::fs::write(e.work.join("a.txt"), "one more")?;
    assert!(k.stem_tick(now_ms()).await.is_empty(), "still changing");
    let fired = k.stem_tick(now_ms()).await;
    assert_eq!(fired.len(), 1, "{fired:?}");
    until_idle(&k, &fired[0].1).await?;
    assert_eq!(k.stem_runs("watcher", 1)?[0].trigger, "watch");
    bodies_len(&bodies, 1).await?;
    let first = bodies.lock().map_err(|_| "poisoned")?[0].to_string();
    assert!(first.contains("Run (watch). Changed: a.txt."), "{first}");
    assert!(!first.contains("skip.log"));
    assert!(
        k.stem_tick(now_ms()).await.is_empty(),
        "nothing changed since"
    );

    std::fs::write(e.work.join("a.txt"), "again, longer")?;
    k.stem_tick(now_ms()).await;
    let fired = k.stem_tick(now_ms()).await;
    assert_eq!(fired.len(), 1);
    bodies_len(&bodies, 2).await?;
    std::fs::write(e.work.join("made-by-the-run.txt"), "x")?;
    assert!(k.stem_tick(now_ms()).await.is_empty(), "running: absorbed");
    assert!(k.interrupt(&fired[0].1));
    until_idle(&k, &fired[0].1).await?;
    assert!(k.stem_tick(now_ms()).await.is_empty());
    assert!(
        k.stem_tick(now_ms()).await.is_empty(),
        "its own change never fires it again"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_new_commit_fires_a_git_stem_at_once() -> Test {
    if std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_err()
    {
        return Ok(());
    }
    let e = env()?;
    let (url, bodies) = serve(vec![text("a")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    let git = |args: &[&str]| -> Test {
        let ok = std::process::Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
            .arg(&e.work)
            .args(args)
            .output()?
            .status
            .success();
        ok.then_some(())
            .ok_or_else(|| format!("git {args:?} failed").into())
    };
    git(&["init", "-q"])?;
    git(&["commit", "-q", "--allow-empty", "-m", "one"])?;
    stem_file(&e, "committer", "git: true\n", 300)?;
    assert!(k.stem_tick(now_ms()).await.is_empty(), "baseline");
    assert!(k.stem_tick(now_ms()).await.is_empty());
    git(&["commit", "-q", "--allow-empty", "-m", "two"])?;
    let fired = k.stem_tick(now_ms()).await;
    assert_eq!(fired.len(), 1, "{fired:?}");
    assert_eq!(k.stem_runs("committer", 1)?[0].trigger, "git");
    bodies_len(&bodies, 1).await?;
    assert!(
        bodies.lock().map_err(|_| "poisoned")?[0]
            .to_string()
            .contains("Run (git). New commit ")
    );
    k.shutdown().await;
    Ok(())
}
