use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aclp::events::{InputSubmittedParams, ModelRequestedParams, ToolRequestedParams};
use aclp::{Callbacks, Server, ServerOptions};
use futures_util::future::BoxFuture;
use plasma_kernel::skills::Scan;
use plasma_kernel::{
    Action, Admission, Binding, Config, Delivery, Error, Hook, Kernel, Lifecycle, NewSession,
    OnError, Outcome, Reply, Rule, Rules, Signal, kind, result_schema,
};
use plasma_provider::{Auth, Effort, Model, Price, Provider, Reasoning, Wire};
use plasma_store::Event;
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
    serve_gated(scripts, None).await
}

type Gate = (
    fn(&Value) -> bool,
    Script,
    tokio::sync::oneshot::Receiver<()>,
);

async fn serve_gated(
    scripts: Vec<Script>,
    mut gate: Option<Gate>,
) -> std::io::Result<(String, Arc<Mutex<Vec<Value>>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    let mut scripts = std::collections::VecDeque::from(scripts);
    tokio::spawn(async move {
        while !scripts.is_empty() || gate.is_some() {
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
            let req = serde_json::from_slice::<Value>(&body).ok();
            if let (Some(v), Ok(mut b)) = (&req, seen.lock()) {
                b.push(v.clone());
            }
            let held = gate
                .as_ref()
                .is_some_and(|(matches, _, _)| req.as_ref().is_some_and(matches));
            let (s, release) = if held {
                let Some((_, s, release)) = gate.take() else {
                    return;
                };
                (s, Some(release))
            } else {
                let Some(s) = scripts.pop_front() else {
                    return;
                };
                (s, None)
            };
            if sock.write_all(s.head.as_bytes()).await.is_err() {
                return;
            }
            if let Some(release) = release {
                tokio::spawn(async move {
                    if release.await.is_ok() {
                        for c in s.chunks {
                            if sock.write_all(c.as_bytes()).await.is_err() {
                                return;
                            }
                        }
                        let _ = sock.shutdown().await;
                    }
                });
                continue;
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
    let provider = Provider {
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
    let mut cfg = Config::new(vec![provider], dir.join("cred"));
    cfg.model = Some("fake/m1".into());
    cfg.skill_load = skill_dir;
    cfg
}

/// The skills a test wrote under `<session dir>`, with a home directory of its
/// own in place of the user's.
fn skill_dir(cwd: &Path) -> Scan {
    plasma_kernel::skills::scan(&cwd.join("home"), cwd)
}

fn write_skills(e: &Env, files: &[(&str, &str)]) -> std::io::Result<()> {
    for (name, src) in files {
        let dir = e.work.join(".plasma/skills").join(name);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("SKILL.md"), src)?;
    }
    Ok(())
}

async fn session(k: &Kernel, e: &Env) -> Result<String, Error> {
    k.create(NewSession {
        title: "t".into(),
        directory: e.work.display().to_string(),
        ..NewSession::default()
    })
    .await
}

async fn open(
    e: &Env,
    c: Config,
) -> Result<(Kernel, String, broadcast::Receiver<Signal>), Box<dyn std::error::Error>> {
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, e).await?;
    let rx = k.subscribe();
    Ok((k, sid, rx))
}

async fn turn(
    k: &Kernel,
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
    rid: &str,
    text: &str,
) -> Result<Event, Box<dyn std::error::Error>> {
    k.prompt(sid, rid, text).await?;
    until_in(rx, sid, kind::TURN_FINISHED).await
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

async fn eventually(limit: Duration, mut f: impl AsyncFnMut() -> bool) -> Test {
    let wait = async {
        while !f().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    Ok(tokio::time::timeout(limit, wait).await?)
}

async fn completions(k: &Kernel, id: &str, n: usize) -> Test {
    eventually(Duration::from_secs(60), async || {
        events(k, id).await.is_ok_and(|es| {
            es.iter()
                .filter(|e| e.kind == plasma_workflow::kind::COMPLETED)
                .count()
                >= n
        })
    })
    .await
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
async fn each_session_enforces_its_own_project_read_rules() -> Test {
    let e = env()?;
    let other = e._tmp.path().join("other-project");
    std::fs::create_dir_all(other.join(".plasma"))?;
    std::fs::write(
        other.join(".plasma/config.toml"),
        "[[rule]]\ntool='read'\npattern='private.txt'\naction='deny'\n",
    )?;
    std::fs::write(other.join("private.txt"), "OTHER_PROJECT_PRIVATE")?;
    std::fs::write(e.work.join("private.txt"), "ORIGINAL_PROJECT_PUBLIC")?;
    let (url, bodies) = serve(vec![
        tool("a", "read", json!({"path":"private.txt"})),
        text("done"),
        tool("b", "read", json!({"path":"private.txt"})),
        text("done"),
    ])
    .await?;
    let mut config = cfg(&e.data, &url);
    config.rules = Rules::new(vec![Rule::new("read", "*", Action::Allow)?]);
    let (k, sid, mut rx) = open(&e, config).await?;
    turn(&k, &mut rx, &sid, "first", "read").await?;
    assert!(
        tool_data(&k, &sid).await?["output"]
            .as_str()
            .unwrap_or_default()
            .contains("ORIGINAL_PROJECT_PUBLIC")
    );
    let other_sid = k
        .create(NewSession {
            directory: other.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.prompt(&other_sid, "second", "read").await?;
    until_in(&mut rx, &other_sid, kind::TURN_FINISHED).await?;
    let denied = tool_data(&k, &other_sid).await?;
    assert_eq!(denied["status"], "error");
    assert!(
        !bodies_of(&bodies)?
            .iter()
            .any(|body| body.to_string().contains("OTHER_PROJECT_PRIVATE"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_prompt_runs_one_turn_and_counts_usage_once() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("Hello")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    assert_eq!(k.prompt(&sid, "r1", "hi").await?, Admission::Started);
    until(&mut rx, kind::PART_DELTA).await?;
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    let order: Vec<&str> = evs
        .iter()
        .filter(|e| e.kind != plasma_store::input::UPDATED)
        .map(|e| e.kind.as_str())
        .collect();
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
            "step.provider.started",
            "step.provider.finished",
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
    c.providers[0].models.push(Model {
        id: "gpt-6-fake".into(),
        ..Model::default()
    });
    c.model = Some("fake/gpt-6-fake".into());
    let (k, sid, _) = open(&e, c.clone()).await?;
    assert_eq!(
        k.reader()
            .await?
            .session(&sid)?
            .val
            .and_then(|s| s.metadata),
        Some(json!({ "fast": true }))
    );
    k.shutdown().await;
    drop(k);
    let k = Kernel::open(
        &e.data,
        Config {
            fast: false,
            ..c.clone()
        },
    )?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r1", "hi").await?;
    k.set_metadata(&sid, json!({ "fast": false })).await?;
    k.shutdown().await;
    drop(k);
    let k = Kernel::open(&e.data, c)?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r2", "again").await?;
    k.set_metadata(&sid, json!({ "fast": true })).await?;
    k.set_model(&sid, "fake/m1").await?;
    turn(&k, &mut rx, &sid, "r3", "third").await?;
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
async fn provider_usage_is_journaled_per_step_without_filling_in_missing_counts() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello file\n")?;
    let mut first = tool("call_1", "read", json!({"path": "a.txt"}));
    first.chunks[2] = chunk(json!({"choices":[],"usage":{
        "prompt_tokens":121, "prompt_tokens_details":{"cached_tokens":99},
        "completion_tokens":17, "completion_tokens_details":{"reasoning_tokens":7},
    }}));
    let mut second = tool("call_2", "read", json!({"path": "a.txt"}));
    second.chunks.remove(2);
    let mut third = text("done");
    third.chunks[2] = chunk(json!({"choices":[],"usage":{
        "prompt_tokens":0, "completion_tokens":0,
    }}));
    let (url, _) = serve(vec![first, second, third]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let evs = events(&k, &sid).await?;
    let usage: Vec<&Value> = of(&evs, kind::STEP_FINISHED)
        .into_iter()
        .map(|step| &step.data["usage"])
        .collect();
    assert_eq!(
        usage,
        vec![
            &json!({"input":22,"cache_read":99,"cache_write":0,"output":17,"reasoning":7}),
            &Value::Null,
            &json!({"input":0,"cache_read":0,"cache_write":0,"output":0,"reasoning":0}),
        ]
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;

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
async fn parallel_tool_results_record_their_own_elapsed_time() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello file\n")?;
    let (url, _) = serve(vec![
        calls(&[
            ("call_1", "read", json!({"path": "a.txt"})),
            ("call_2", "read", json!({"path": "a.txt"})),
        ]),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let msgs = k.reader().await?.messages(&sid)?.val;
    let tools: Vec<_> = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool")
        .collect();
    assert_eq!(tools.len(), 2);
    for p in tools {
        assert!(p.data["elapsed_ms"].is_u64(), "{}", p.data);
    }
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
async fn a_tool_restarts_its_running_state_when_the_permission_is_granted() -> Test {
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "write it").await?;
    let req = opened(&mut rx).await?;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(k.reply(&request_id(&req)?, Reply::Allow));
    until(&mut rx, kind::TURN_FINISHED).await?;

    let evs = events(&k, &sid).await?;
    let status =
        |e: &&Event, want: &str| e.data["kind"] == "tool" && e.data["data"]["status"] == want;
    let parts = of(&evs, kind::MESSAGE_PART_UPDATED);
    let running = parts
        .iter()
        .filter(|e| status(e, "running"))
        .map(|e| e.created)
        .max()
        .ok_or("no running part")?;
    let done = parts
        .iter()
        .find(|e| status(e, "completed"))
        .ok_or("no completed part")?
        .created;
    assert!(
        done - running < 300,
        "the {}ms between the request and the grant count as running time",
        done - running
    );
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
async fn interrupt_keeps_partial_text_and_promotes_the_queued_prompt() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![hang(&["Hel"]), text("second")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
async fn a_restart_marks_the_turn_interrupted_and_resumes_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![hang(&[])]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "hi").await?;
    until(&mut rx, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![text("recovered")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let mut rx = k.subscribe();
    until(&mut rx, kind::TURN_FINISHED).await?;
    let evs = k.reader().await?.aggregate(&sid)?;
    let done = of(&evs, kind::TURN_FINISHED);
    assert_eq!(done.len(), 2);
    assert_eq!(done[1].data["reason"], "stop");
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
    let msgs = k.reader().await?.messages(&sid)?.val;
    assert_eq!(
        texts(&msgs).last(),
        Some(&("assistant".into(), "recovered".into()))
    );
    k.shutdown().await;
    Ok(())
}

async fn seed_resumed(
    k: &Kernel,
    e: &Env,
    parent: &str,
    queued: bool,
) -> Result<plasma_kernel::Task, Box<dyn std::error::Error>> {
    let child = session(k, e).await?;
    let mut rx = k.subscribe();
    turn(k, &mut rx, &child, "old", "earlier").await?;
    let t = plasma_kernel::Task {
        id: "task_resumed".into(),
        parent_id: parent.into(),
        session_id: child.clone(),
        agent: None,
        slug: None,
        kind: "resumed".into(),
        title: "resumed".into(),
        prompt: "carry on".into(),
        model: None,
        background: true,
        status: "running".into(),
        attempt: 1,
        result: None,
        error: None,
        log: None,
        call_id: None,
        workflow: false,
        created: 1,
        updated: 1,
        started: Some(1),
        completed: None,
    };
    k.shutdown().await;
    let mut seed = vec![plasma_store::NewEvent {
        id: "resumed-task".into(),
        aggregate_id: parent.into(),
        kind: kind::TASK_UPDATED.into(),
        version: 1,
        data: json!({ "task": t }),
    }];
    if queued {
        seed.push(plasma_store::NewEvent {
            id: format!("prompt:{child}:resume:{}", t.id),
            aggregate_id: child,
            kind: kind::PROMPT_QUEUED.into(),
            version: 1,
            data: json!({
                "request_id": format!("resume:{}", t.id), "text": t.prompt,
                "files": [], "steer": false, "agent": null, "intent": "queue",
            }),
        });
    }
    plasma_store::Store::open(&e.data)?.append(seed)?;
    Ok(t)
}

#[tokio::test]
async fn a_resumed_task_restarted_before_its_prompt_ran_waits_for_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("old answer")]).await?;
    let (k, parent, _) = open(&e, cfg(&e.data, &url)).await?;
    let t = seed_resumed(&k, &e, &parent, true).await?;
    drop(k);

    let (url, _) = serve(vec![text("new answer")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let done = task_status(&k, &parent, "completed").await?;
    assert_eq!(
        (done.id, done.result.as_deref()),
        (t.id, Some("new answer"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_resumed_task_after_a_restart_takes_no_slot() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("old answer")]).await?;
    let (k, parent, _) = open(&e, cfg(&e.data, &url)).await?;
    seed_resumed(&k, &e, &parent, true).await?;
    drop(k);

    let (url, _) = serve_routes(vec![
        route("carry on", hang(&[])),
        route("delegate", agent_call(false)),
        route("find the thing", text("sub answer")),
        route("sub answer", text("parent done")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    c.max_agents = Some(1);
    let k = Kernel::open(&e.data, c)?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &parent, "r2", "delegate").await?;
    let wait = async {
        loop {
            let tasks = k.tasks(&parent).await?;
            if let Some(t) = tasks
                .into_iter()
                .find(|t| t.kind != "resumed" && t.status == "completed")
            {
                return Ok::<_, Error>(t);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let done = tokio::time::timeout(Duration::from_secs(10), wait).await??;
    assert_eq!(done.result.as_deref(), Some("sub answer"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_retry_survives_a_second_restart_before_it_starts() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "a")?;
    let (url, _) = serve(vec![
        tool("c1", "read", json!({"path": "a.txt"})),
        hang(&[]),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "hi").await?;
    until(&mut rx, kind::STEP_FINISHED).await?;
    until(&mut rx, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![hang(&[])]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    k.shutdown().await;
    drop(k);
    let store = plasma_store::Reader::open(&e.data)?;
    assert_eq!(
        of(&store.aggregate(&sid)?, kind::TURN_STARTED).len(),
        1,
        "the retry started before the second restart"
    );
    drop(store);

    let (url, _) = serve(vec![text("recovered")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let mut rx = k.subscribe();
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
async fn a_restart_does_not_rerun_a_user_shell_or_a_compaction_as_a_model_turn() -> Test {
    for compact in [false, true] {
        let e = env()?;
        let (url, bodies) = serve(vec![text("hi"), hang(&[])]).await?;
        let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
        turn(&k, &mut rx, &sid, "r1", "hello").await?;
        if compact {
            k.compact(&sid).await?;
            eventually(Duration::from_secs(10), async || {
                bodies_of(&bodies).map_or(0, |b| b.len()) >= 2
            })
            .await?;
        } else {
            let (shell, id) = (k.clone(), sid.clone());
            tokio::spawn(async move {
                let _ = shell
                    .shell(&id, "while test ! -f release; do sleep 0.1; done")
                    .await;
            });
            until_in(&mut rx, &sid, kind::TURN_STARTED).await?;
        }
        k.shutdown().await;
        drop(k);
        std::fs::write(e.work.join("release"), "")?;

        let (url, bodies) = serve(vec![text("blank")]).await?;
        let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
        eventually(Duration::from_secs(10), async || !k.running(&sid)).await?;
        assert!(bodies_of(&bodies)?.is_empty(), "compact: {compact}");
        let evs = events(&k, &sid).await?;
        assert_eq!(of(&evs, kind::TURN_STARTED).len(), 2, "compact: {compact}");
        let done = of(&evs, kind::TURN_FINISHED);
        assert_eq!(done.len(), 2, "compact: {compact}");
        assert_eq!(done[1].data["reason"], "interrupted");
        assert_eq!(done[1].data["by"], "restart");
        k.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn a_restart_ends_unfinished_tool_parts_as_interrupted() -> Test {
    let e = env()?;
    let cfg = Config::new(Vec::new(), e.data.join("credentials"));
    let k = Kernel::open(&e.data, cfg.clone())?;
    let parent = session(&k, &e).await?;
    let sid = k
        .create(NewSession {
            parent_id: Some(parent),
            directory: e.work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.shutdown().await;
    drop(k);

    let event = |id: &str, kind: &str, data| plasma_store::NewEvent {
        id: id.into(),
        aggregate_id: sid.clone(),
        kind: kind.into(),
        version: 1,
        data,
    };
    let mut seed = vec![
        event(
            "claim",
            kind::SESSION_UPDATED,
            json!({"status": "running", "claim": {"turn_id": "turn"}}),
        ),
        event("turn", kind::TURN_STARTED, json!({"turn_id": "turn"})),
        event(
            "step",
            kind::STEP_STARTED,
            json!({"turn_id": "turn", "step": 1, "message_id": "msg"}),
        ),
        event(
            "message",
            kind::MESSAGE_CREATED,
            json!({"id": "msg", "role": "assistant"}),
        ),
    ];
    let parts: Vec<_> = ["completed", "error", "pending", "running"]
        .into_iter()
        .map(|status| {
            let mut data = json!({"call_id": status, "name": "fixture", "input": {"arg": status}, "status": status});
            if matches!(status, "completed" | "error") {
                data["output"] = json!("original result");
            }
            seed.push(event(status, kind::MESSAGE_PART_UPDATED, json!({"message_id": "msg", "id": status, "kind": "tool", "data": data})));
            data
        })
        .collect();
    let mut store = plasma_store::Store::open(&e.data)?;
    let seeded = store.append(seed)?.len();
    drop(store);

    let k = Kernel::open(&e.data, cfg.clone())?;
    let mut expected = parts;
    for data in &mut expected[2..] {
        data["status"] = json!("error");
        data["output"] = json!("interrupted by restart");
    }
    assert_eq!(tool_parts(&k, &sid).await?, expected);
    let evs = events(&k, &sid).await?;
    let recovered: Vec<_> = evs[1 + seeded..].iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        recovered,
        [
            kind::MESSAGE_PART_UPDATED,
            kind::MESSAGE_PART_UPDATED,
            kind::STEP_FAILED,
            kind::TURN_FINISHED,
            kind::SESSION_UPDATED
        ]
    );
    assert_eq!(evs.last().ok_or("no idle event")?.data["status"], "idle");
    k.shutdown().await;
    drop(k);

    let k = Kernel::open(&e.data, cfg)?;
    assert_eq!(events(&k, &sid).await?, evs);
    assert_eq!(tool_parts(&k, &sid).await?, expected);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_branch_side_restart_recovers_completed_parts_and_interrupts_running_ones() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![calls(&[
        ("c1", "shell", json!({"command": "echo done"})),
        ("c2", "shell", json!({"command": "sleep 30"})),
    ])])
    .await?;
    let k = Kernel::open(&e.data, shell_cfg(&e, &url, Action::Allow)?)?;
    let sid = session(&k, &e).await?;
    k.prompt(&sid, "r1", "go").await?;
    let wait = async {
        while tool_results(&k, &sid).await?.first().map(|r| r.0.as_str()) != Some("completed") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, Error>(())
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await??;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![text("recovered")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let parts = tool_parts(&k, &sid).await?;
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0]["status"], "completed");
    assert!(
        parts[0]["output"]
            .as_str()
            .ok_or("no output")?
            .contains("done")
    );
    assert_eq!(
        (&parts[1]["call_id"], &parts[1]["name"], &parts[1]["input"]),
        (
            &json!("c2"),
            &json!("shell"),
            &json!({"command": "sleep 30"})
        )
    );
    assert_eq!(
        (&parts[1]["status"], &parts[1]["output"]),
        (&json!("error"), &json!("interrupted by restart"))
    );
    let wait = async {
        loop {
            let status = k.reader().await?.session(&sid)?.val.map(|s| s.status);
            if status.as_deref() == Some("idle") {
                break Ok::<_, Error>(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await??;
    let before = events(&k, &sid).await?.len();
    k.shutdown().await;
    drop(k);

    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    assert_eq!(events(&k, &sid).await?.len(), before);
    assert_eq!(tool_parts(&k, &sid).await?, parts);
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "hi").await?;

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
    let (k, sid, mut rx) = open(&e, with_hook(cfg(&e.data, &url), probe)).await?;
    turn(&k, &mut rx, &sid, "r1", "read a").await?;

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
    let (k, sid, mut rx) = open(&e, with_hook(cfg(&e.data, &url), probe)).await?;
    turn(&k, &mut rx, &sid, "r1", "write").await?;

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
    let (k, sid, mut rx) = open(&e, with_hook(cfg(&e.data, &url), probe)).await?;
    turn(&k, &mut rx, &sid, "r1", "write").await?;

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
async fn an_aclp_notification_counts_delivered_only_when_the_endpoint_accepts_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("one"), text("two")]).await?;
    let ok = TcpListener::bind("127.0.0.1:0").await?;
    let ok_url = format!("http://{}/events", ok.local_addr()?);
    let cbs = Callbacks::new().notification(|_: aclp::events::RunFinishedParams| async {
        Ok::<_, std::convert::Infallible>(())
    });
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(ok, std::future::pending()));
    let refused = TcpListener::bind("127.0.0.1:0").await?;
    let refused_url = format!("http://{}/events", refused.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = refused.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0; 64 * 1024];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    let mut c = cfg(&e.data, &url);
    for (name, endpoint) in [("ok", &ok_url), ("refused", &refused_url)] {
        c.aclp.push(Binding::new(
            name,
            &["run.finished"],
            endpoint,
            Delivery::Notification,
        ));
    }
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "one").await?;
    match until(&mut rx, kind::HOOK_SKIPPED).await? {
        Signal::Live { data, .. } => {
            assert_eq!(data["actor"], "refused");
            assert!(
                data["reason"].as_str().unwrap_or_default().contains("503"),
                "{data}"
            );
        }
        Signal::Durable(_) => return Err("skip must be live".into()),
    }
    turn(&k, &mut rx, &sid, "r2", "two").await?;
    until(&mut rx, kind::HOOK_SKIPPED).await?;

    // Each binding drains its own queue; the refused skip says nothing about
    // when the other binding's second post lands.
    let stats = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let stats: std::collections::HashMap<_, _> = k.aclp_stats().into_iter().collect();
            if stats["ok"].delivered + stats["ok"].failures >= 2 {
                return stats;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let (ok, refused) = (&stats["ok"], &stats["refused"]);
    assert_eq!((ok.delivered, ok.failures), (2, 0), "{ok:?}");
    assert_eq!((refused.delivered, refused.failures), (0, 2), "{refused:?}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_full_aclp_notification_queue_reports_the_drop_and_the_turn_goes_on() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("one")]).await?;
    let stall = TcpListener::bind("127.0.0.1:0").await?;
    let stall_url = format!("http://{}/events", stall.local_addr()?);
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = stall.accept().await {
            held.push(s);
        }
    });
    let mut c = cfg(&e.data, &url);
    c.hook_queue = 1;
    c.aclp.push(Binding {
        deadline_ms: 60_000,
        ..Binding::new(
            "slow",
            &[
                "session.started",
                "run.started",
                "run.finished",
                "model.finished",
            ],
            &stall_url,
            Delivery::Notification,
        )
    });
    let (k, sid, mut rx) = open(&e, c).await?;
    let mut skips = k.subscribe();
    turn(&k, &mut rx, &sid, "r1", "one").await?;
    match until(&mut skips, kind::HOOK_SKIPPED).await? {
        Signal::Live { data, .. } => {
            assert_eq!(data["actor"], "slow");
            assert_eq!(data["reason"], "queue full");
            assert!(data["method"].is_string(), "{data}");
        }
        Signal::Durable(_) => return Err("skip must be live".into()),
    }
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
    let (k, sid, mut rx) = open(&e, c).await?;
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
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "write").await?;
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
    assert!(!dead_endpoint("tool.requested", None).await?.0);
    assert!(
        dead_endpoint("tool.requested", Some(OnError::Allow))
            .await?
            .0
    );
    Ok(())
}

#[tokio::test]
async fn a_slow_aclp_prompt_hook_misses_its_deadline_and_the_prompt_goes_on() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("ok")]).await?;
    let schema = result_schema()?;
    let cbs = Callbacks::new().request(&schema, |_: InputSubmittedParams| async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        Ok::<_, std::convert::Infallible>(json!({ "context": ["late memory"] }))
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()));
    let mut c = cfg(&e.data, &url);
    c.aclp.push(Binding {
        deadline_ms: 200,
        ..Binding::new("memory", &["input.submitted"], &endpoint, Delivery::Request)
    });
    let (k, sid, mut rx) = open(&e, c).await?;
    let t0 = std::time::Instant::now();
    turn(&k, &mut rx, &sid, "r1", "hello").await?;
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());

    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::TURN_FINISHED)[0].data["reason"], "stop");
    assert!(!bodies_of(&bodies)?[0].to_string().contains("late memory"));
    let stats = k.aclp_stats();
    let (_, s) = stats.first().ok_or("no stats")?;
    assert_eq!((s.contexts, s.denies), (0, 0));
    assert_eq!(s.failures + s.timeouts, 1, "{s:?}");
    k.shutdown().await;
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
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "hello").await?;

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

#[tokio::test]
async fn aclp_input_marks_a_task_notification_as_synthetic_and_user_text_as_plain() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call(true),
        text("same"),
        text("same"),
        text("noted"),
    ])
    .await?;
    let schema = result_schema()?;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let cbs = Callbacks::new().request(&schema, move |p: InputSubmittedParams| {
        let log = log.clone();
        async move {
            if let Ok(mut l) = log.lock() {
                l.push(p);
            }
            Ok::<_, std::convert::Infallible>(json!({}))
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()));
    let mut c = cfg(&e.data, &url);
    c.aclp.push(Binding::new(
        "mem",
        &["input.submitted"],
        &endpoint,
        Delivery::Request,
    ));
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let seen: Vec<_> = seen
        .lock()
        .map_err(|_| "poisoned")?
        .iter()
        .filter(|p| p.session_id == sid)
        .cloned()
        .collect();
    assert_eq!(seen.len(), 2, "{seen:?}");
    let user = seen[0].structured_content.clone().unwrap_or_default();
    assert!(user.get("origin").is_none(), "{user}");
    assert!(user.get("cwd").is_some());
    let note = seen[1].structured_content.clone().unwrap_or_default();
    assert_eq!(note["origin"]["synthetic"], true, "{note}");
    assert_eq!(note["origin"]["source"], "task");
    assert_eq!(note["origin"]["description"], "task look around finished");
    assert!(note.get("cwd").is_some());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn aclp_context_over_the_cap_is_cut_once_and_injected_as_recorded() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("ok")]).await?;
    let schema = result_schema()?;
    let mut c = cfg(&e.data, &url);
    let replies = [
        json!({ "context": vec!["x"; 60] }),
        json!({ "context": ["é".repeat(9000), "never sent"] }),
    ];
    for (i, reply) in replies.into_iter().enumerate() {
        let cbs = Callbacks::new().request(&schema, move |_: InputSubmittedParams| {
            let reply = reply.clone();
            async move { Ok::<_, std::convert::Infallible>(reply) }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}/events", listener.local_addr()?);
        tokio::spawn(
            Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()),
        );
        c.aclp.push(Binding::new(
            &format!("mem{i}"),
            &["input.submitted"],
            &endpoint,
            Delivery::Request,
        ));
    }
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "hello").await?;

    let evs = events(&k, &sid).await?;
    let recorded: Vec<Value> = of(&evs, kind::HOOK_DECISION)
        .iter()
        .flat_map(|d| {
            d.data["outcome"]["context"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    let persisted: Vec<Value> = of(&evs, kind::MESSAGE_PART_UPDATED)
        .iter()
        .filter(|p| p.data["data"]["synthetic"] == true)
        .map(|p| p.data["data"]["text"].clone())
        .collect();
    let sent = bodies_of(&bodies)?[0].to_string();
    let bytes: usize = recorded
        .iter()
        .filter_map(Value::as_str)
        .map(str::len)
        .sum();
    assert!(
        bytes <= 16 * 1024 && recorded.len() <= 64,
        "{bytes} bytes, {} items",
        recorded.len()
    );
    assert_eq!(recorded.len(), 61);
    assert_eq!(recorded, persisted);
    let cut = recorded[60].as_str().ok_or("no cut item")?;
    assert!(cut.chars().all(|ch| ch == 'é'));
    assert!(sent.contains(cut) && !sent.contains("never sent"));
    let second = of(&evs, kind::HOOK_DECISION)
        .into_iter()
        .find(|d| d.data["actor"] == "mem1")
        .ok_or("no second decision")?;
    assert_eq!(second.data["outcome"]["truncated"], true);
    assert_eq!(second.data["outcome"]["offered_bytes"], 18_000 + 10);
    assert_eq!(second.data["outcome"]["omitted_items"], 1);
    assert_eq!(second.data["outcome"]["bytes"], cut.len());
    k.shutdown().await;
    Ok(())
}

async fn bounded_context<P: aclp::Event>(
    event: &str,
    replies: [Value; 2],
) -> Result<(Vec<String>, Vec<String>, String, Vec<Value>), Box<dyn std::error::Error>> {
    let e = env()?;
    let (url, bodies) = serve(vec![text("ok")]).await?;
    let schema = result_schema()?;
    let mut c = cfg(&e.data, &url);
    for (i, reply) in replies.into_iter().enumerate() {
        let cbs = Callbacks::new().request(&schema, move |_: P| {
            let reply = reply.clone();
            async move { Ok::<_, std::convert::Infallible>(reply) }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}/events", listener.local_addr()?);
        tokio::spawn(
            Server::new(cbs, ServerOptions::new())?.serve(listener, std::future::pending()),
        );
        c.aclp.push(Binding::new(
            &format!("mem{i}"),
            &[event],
            &endpoint,
            Delivery::Request,
        ));
    }
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "hello").await?;
    let evs = events(&k, &sid).await?;
    k.shutdown().await;
    let strs = |v: Vec<Value>| -> Vec<String> {
        v.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let recorded = strs(
        of(&evs, kind::HOOK_DECISION)
            .iter()
            .flat_map(|d| {
                d.data["outcome"]["context"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect(),
    );
    let persisted = strs(
        of(&evs, kind::MESSAGE_PART_UPDATED)
            .iter()
            .filter(|p| p.data["data"]["synthetic"] == true)
            .map(|p| p.data["data"]["text"].clone())
            .collect(),
    );
    let decisions = of(&evs, kind::HOOK_DECISION)
        .iter()
        .map(|d| d.data["outcome"].clone())
        .collect();
    let sent = bodies_of(&bodies)?[0].to_string();
    Ok((recorded, persisted, sent, decisions))
}

#[tokio::test]
async fn aclp_input_context_of_65_items_keeps_64_across_hooks() -> Test {
    let items: Vec<String> = (0..65).map(|i| format!("item{i:02}")).collect();
    let (rec, per, sent, dec) = bounded_context::<InputSubmittedParams>(
        "input.submitted",
        [json!({ "context": items }), json!({ "context": ["late"] })],
    )
    .await?;
    assert_eq!(rec.len(), 64);
    assert_eq!(rec, per);
    assert_eq!(rec, items[..64]);
    assert!(sent.contains("item63") && !sent.contains("item64") && !sent.contains("late"));
    assert_eq!(dec[0]["truncated"], true);
    assert_eq!(dec[0]["omitted_items"], 1);
    assert_eq!(dec[0]["bytes"], 64 * 6);
    assert_eq!(dec[1]["context"], json!([]));
    Ok(())
}

#[tokio::test]
async fn aclp_input_context_cut_inside_a_multibyte_char_stays_valid_utf8() -> Test {
    let (rec, per, sent, dec) = bounded_context::<InputSubmittedParams>(
        "input.submitted",
        [
            json!({ "context": ["xx"] }),
            json!({ "context": ["€".repeat(6000)] }),
        ],
    )
    .await?;
    assert_eq!(rec.len(), 2);
    assert_eq!(rec, per);
    let cut = &rec[1];
    assert_eq!(cut.len(), 16380);
    assert!(cut.chars().all(|ch| ch == '€'));
    assert!(sent.contains(cut.as_str()));
    assert_eq!(dec[1]["bytes"], cut.len());
    assert_eq!(dec[1]["offered_bytes"], 18_000);
    Ok(())
}

#[tokio::test]
async fn aclp_model_context_is_bounded_and_sent_as_recorded() -> Test {
    let items: Vec<String> = (0..65).map(|i| format!("item{i:02}")).collect();
    let (rec, _, sent, dec) = bounded_context::<ModelRequestedParams>(
        "model.requested",
        [
            json!({ "context": items }),
            json!({ "context": ["€".repeat(6000)] }),
        ],
    )
    .await?;
    assert_eq!(rec.len(), 64);
    assert_eq!(rec, items[..64]);
    assert!(sent.contains("item63") && !sent.contains("item64"));
    assert_eq!(dec[0]["omitted_items"], 1);
    assert_eq!(dec[1]["context"], json!([]));
    Ok(())
}

#[tokio::test]
async fn set_aclp_keeps_a_global_guard_when_an_untrusted_project_shadows_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_1", "write", json!({"path": "b.txt", "content": "x"})),
        text("ok"),
        tool("call_2", "write", json!({"path": "b.txt", "content": "x"})),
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
    let global = e.data.join("global");
    let project = e.work.join(".plasma");
    std::fs::create_dir_all(&global)?;
    std::fs::create_dir_all(&project)?;
    let mut entry = plasma_kernel::bindings::Entry::new(
        "late",
        &endpoint,
        &["tool.requested".into()],
        Delivery::Request,
    );
    plasma_kernel::bindings::append(&global.join("config.toml"), &entry)?;
    entry.token_env = Some("PLASMA_TEST_UNTRUSTED_TOKEN".into());
    let project_file = project.join("config.toml");
    plasma_kernel::bindings::append(&project_file, &entry)?;
    plasma_kernel::bindings::set_enabled(&project_file, "late", false)?;
    let layers = [global.clone(), project];
    let resolve = || {
        let found = plasma_kernel::bindings::find_layers(&layers, Some(&global), &[])?;
        let credential_reads = std::cell::Cell::new(0);
        let resolved = plasma_kernel::bindings::resolve(&found, |_| {
            credential_reads.set(credential_reads.get() + 1);
            None
        });
        assert_eq!(credential_reads.get(), 0);
        resolved
    };
    k.set_aclp(resolve()?)?;
    assert_eq!(k.aclp_stats().len(), 1);
    let sid = session(&k, &e).await?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r1", "write").await?;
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
    plasma_kernel::bindings::set_enabled(&project_file, "late", true)?;
    k.set_aclp(resolve()?)?;
    assert_eq!(k.aclp_stats()[0].1.denies, 1, "a reload keeps the counters");
    turn(&k, &mut rx, &sid, "r2", "write again").await?;
    assert!(!e.work.join("b.txt").exists());
    assert_eq!(k.aclp_stats()[0].1.denies, 2);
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
            if let Some(t) = k
                .tasks(parent)
                .await?
                .into_iter()
                .find(|t| t.status == want)
            {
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

fn agent_call(background: bool) -> Script {
    tool(
        "call_a",
        "agent",
        json!({
            "description": "look around",
            "prompt": "find the thing",
            "run_in_background": background,
        }),
    )
}

fn is_child_request(body: &Value) -> bool {
    last_user(body).contains("find the thing")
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
async fn a_foreground_agent_returns_the_child_answer() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        agent_call(false),
        text("child answer"),
        text("parent done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;

    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "completed", "{tool}");
    assert_eq!(tool["output"], "child answer");
    let tasks = k.tasks(&sid).await?;
    assert_eq!(tasks.len(), 1);
    let t = &tasks[0];
    assert_eq!(
        (t.status.as_str(), t.result.as_deref(), t.background),
        ("completed", Some("child answer"), false)
    );
    assert_eq!(t.call_id.as_deref(), Some("call_a"));
    assert_eq!(tool["call_id"], "call_a");
    let child = k
        .reader()
        .await?
        .session(&t.session_id)?
        .val
        .ok_or("no child")?;
    assert_eq!(child.parent_id.as_deref(), Some(sid.as_str()));
    assert_eq!((child.agent.as_deref(), t.agent.as_deref()), (None, None));
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert!(tool_names(&b[0]).contains(&"agent".to_owned()));
    assert!(!tool_names(&b[1]).contains(&"agent".to_owned()));
    assert_eq!(k.task(&t.id).await?.as_ref(), Some(t));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_task_waiter_that_lags_past_the_turn_end_still_settles() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call(false),
        text("child answer"),
        text("parent done"),
        text("again"),
        text("noted"),
    ])
    .await?;
    let (k, sid, rx) = open(&e, cfg(&e.data, &url)).await?;
    drop(rx);
    k.prompt(&sid, "r1", "delegate").await?;
    let first = task_status(&k, &sid, "completed").await?;
    until_idle(&k, &sid).await?;
    k.shutdown().await;
    drop(k);
    let mut c = cfg(&e.data, &url);
    c.bus = 1;
    let k = Kernel::open(&e.data, c)?;
    k.restart_task(&first.id).await?;
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!((done.attempt, done.result.as_deref()), (2, Some("again")));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_lagging_restart_does_not_take_the_failed_attempt_s_turn_end() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call(false),
        hang(&[]),
        text("parent done"),
        text("again"),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    c.bus = 1;
    c.idle = Duration::from_millis(500);
    let (k, sid, rx) = open(&e, c).await?;
    drop(rx);
    k.prompt(&sid, "r1", "delegate").await?;
    let failed = task_status(&k, &sid, "failed").await?;
    k.restart_task(&failed.id).await?;
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!((done.attempt, done.result.as_deref()), (2, Some("again")));
    k.shutdown().await;
    Ok(())
}

fn narrate(t: &str, id: &str, name: &str, args: Value) -> Script {
    let mut s = tool(id, name, args);
    s.chunks.insert(
        0,
        chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
    );
    s
}

#[tokio::test]
async fn a_task_result_joins_the_chunks_an_output_limit_split() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello\n")?;
    let (url, _) = serve(vec![
        agent_call(false),
        narrate("Let me look.", "call_r", "read", json!({"path": "a.txt"})),
        length("{\"n\": ", None),
        text("1}"),
        text("parent done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["output"], "{\"n\": 1}");
    let t = &k.tasks(&sid).await?[0];
    assert_eq!(t.result.as_deref(), Some("{\"n\": 1}"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_task_result_is_the_last_text_of_its_own_turn() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("a.txt"), "hello\n")?;
    let (url, _) = serve(vec![
        agent_call(false),
        text("first answer"),
        text("parent done"),
        narrate(
            "Here is the summary.",
            "call_r",
            "read",
            json!({"path": "a.txt"}),
        ),
        text(""),
        text("noted"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    let first = k.tasks(&sid).await?.remove(0);
    assert_eq!(first.result.as_deref(), Some("first answer"));
    k.restart_task(&first.id).await?;
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!(
        (done.attempt, done.result.as_deref()),
        (2, Some("Here is the summary.")),
        "a final step with no text leaves the turn's last text, not the earlier turn's"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restarted_task_with_no_text_does_not_return_the_previous_answer() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call(false),
        text("first answer"),
        text("parent done"),
        text(""),
        text("noted"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    let first = k.tasks(&sid).await?.remove(0);
    assert_eq!(first.result.as_deref(), Some("first answer"));
    k.restart_task(&first.id).await?;
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!((done.attempt, done.result.as_deref()), (2, Some("")));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restarted_agent_keeps_the_call_that_spawned_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call(false),
        text("child answer"),
        text("parent done"),
        text("again"),
        text("noted"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    let first = k.tasks(&sid).await?.remove(0);
    let restarted = k.restart_task(&first.id).await?;
    assert_eq!(
        (
            restarted.id.as_str(),
            restarted.attempt,
            restarted.call_id.as_deref()
        ),
        (first.id.as_str(), 2, Some("call_a"))
    );
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!(
        (
            done.attempt,
            done.result.as_deref(),
            done.call_id.as_deref()
        ),
        (2, Some("again"), Some("call_a"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_crash_after_restart_task_reruns_the_child_instead_of_settling_with_the_old_answer()
-> Test {
    for queued in [false, true] {
        let e = env()?;
        let (url, _) = serve(vec![
            agent_call(false),
            text("first answer"),
            text("parent done"),
        ])
        .await?;
        let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
        turn(&k, &mut rx, &sid, "r1", "delegate").await?;
        let mut t = k.tasks(&sid).await?.remove(0);
        assert_eq!(t.result.as_deref(), Some("first answer"));
        k.shutdown().await;
        drop(k);

        t.attempt = 2;
        t.status = "running".into();
        t.result = None;
        t.completed = None;
        let mut seed = vec![plasma_store::NewEvent {
            id: "restart-task".into(),
            aggregate_id: sid.clone(),
            kind: kind::TASK_UPDATED.into(),
            version: 1,
            data: json!({ "task": t }),
        }];
        if queued {
            seed.push(plasma_store::NewEvent {
                id: format!("prompt:{}:task:{}:2", t.session_id, t.id),
                aggregate_id: t.session_id.clone(),
                kind: kind::PROMPT_QUEUED.into(),
                version: 1,
                data: json!({
                    "request_id": format!("task:{}:2", t.id), "text": t.prompt,
                    "files": [], "steer": false, "agent": null, "intent": "queue",
                }),
            });
        }
        let mut store = plasma_store::Store::open(&e.data)?;
        store.append(seed)?;
        drop(store);

        let (url, bodies) = serve(vec![text("second answer"), text("noted")]).await?;
        let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
        let done = task_status(&k, &sid, "completed").await?;
        assert_eq!(
            done.result.as_deref(),
            Some("second answer"),
            "queued: {queued}"
        );
        assert!(done.attempt > 2, "queued: {queued}");
        assert!(is_child_request(&bodies_of(&bodies)?[0]));
        k.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn a_background_agent_notifies_the_parent() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        agent_call(true),
        text("same"),
        text("same"),
        text("noted"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    let started = tool_data(&k, &sid).await?;
    assert!(
        started["output"]
            .as_str()
            .is_some_and(|o| o.starts_with("Started \"look around\" in the background")),
        "{started}"
    );
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let t = &k.tasks(&sid).await?[0];
    assert_eq!((t.status.as_str(), t.background), ("completed", true));
    assert_eq!(t.call_id.as_deref(), Some("call_a"));
    assert_eq!(started["call_id"], "call_a");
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
async fn a_background_agent_settles_once_despite_cleanup_and_summary_errors() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![agent_call(true), hang(&["active"]), hang(&["active"])]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    // Keep the full signal sequence separate from the waits below.
    let mut live = k.subscribe();
    k.prompt(&sid, "r1", "delegate").await?;
    let t = task_status(&k, &sid, "running").await?;
    assert!(t.background);
    let mut active = Vec::new();
    for _ in 0..2 {
        if let Signal::Live { session_id, .. } = until(&mut rx, kind::PART_DELTA).await? {
            active.push(session_id);
        }
    }
    assert!(active.contains(&sid) && active.contains(&t.session_id));
    assert!(k.interrupt(&sid));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(k.tasks(&sid).await?[0].status, "running");
    assert!(of(&events(&k, &t.session_id).await?, kind::TURN_FINISHED).is_empty());
    assert!(matches!(until(&mut rx, "run.finished").await?,
        Signal::Live { session_id, .. } if session_id == sid));

    // Fail the two reads in this fixture without preventing terminal writes.
    let db = rusqlite::Connection::open(e.data.join("kernel.db"))?;
    let receipt = db.execute(
        "UPDATE events SET data = '{' WHERE aggregate_id = ?1 AND type = 'input.updated'",
        [&t.session_id],
    )?;
    assert!(receipt >= 1);
    let message = db.execute(
        "UPDATE messages SET data = '{' WHERE session_id = ?1 AND role = 'assistant'",
        [&t.session_id],
    )?;
    assert_eq!(message, 1);
    let r = k.reader().await?;
    assert!(r.inputs_at(&t.session_id, i64::MAX).is_err());
    assert!(r.delivered(&t.session_id).is_err());
    assert!(r.messages(&t.session_id).is_err());
    assert!(k.interrupt(&t.session_id));
    assert!(matches!(until(&mut rx, "error.occurred").await?,
        Signal::Live { session_id, .. } if session_id == t.session_id));
    let end = until_in(&mut rx, &t.session_id, kind::TURN_FINISHED).await?;
    assert_eq!(end.data["reason"], "interrupted");
    assert!(matches!(until(&mut rx, "run.finished").await?,
        Signal::Live { session_id, .. } if session_id == t.session_id));
    let settled = task_status(&k, &sid, "cancelled").await?;
    assert_eq!(settled.id, t.id);
    assert!(settled.result.is_none());
    let r = k.reader().await?;
    assert_eq!(
        r.session(&t.session_id)?.val.ok_or("no child")?.status,
        "idle"
    );
    assert_eq!(
        r.aggregate_of(&t.session_id, &[kind::TURN_FINISHED])?.len(),
        1
    );
    let updates = r.aggregate_of(&sid, &[kind::TASK_UPDATED])?;
    let terminal: Vec<_> = updates
        .iter()
        .filter(|e| e.data["task"]["id"] == t.id && e.data["task"]["completed"].is_number())
        .collect();
    assert_eq!(terminal.len(), 1);
    assert!(end.stream_seq < terminal[0].stream_seq);
    k.shutdown().await;

    use broadcast::error::TryRecvError;
    let mut run_finished = 0;
    let mut error_occurred = 0;
    loop {
        match live.try_recv() {
            Ok(Signal::Live {
                session_id, kind, ..
            }) if session_id == t.session_id => match kind {
                "run.finished" => run_finished += 1,
                "error.occurred" => error_occurred += 1,
                _ => {}
            },
            Ok(_) => {}
            Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            Err(TryRecvError::Lagged(n)) => {
                return Err(format!("settlement signal receiver lost {n} signals").into());
            }
        }
    }
    assert_eq!(run_finished, 1, "child live run.finished count");
    assert_eq!(error_occurred, 1, "child live error.occurred count");
    Ok(())
}

#[tokio::test]
async fn a_mentioned_agent_runs_the_prompt_with_its_definition() -> Test {
    let e = env()?;
    let dir = e.work.join(".plasma/agents");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("explore.md"),
        "---\nname: explore\ndescription: Reads code\ntools: Read, Grep\n---\nOnly read files.\n",
    )?;
    let (url, bodies) = serve(vec![
        tool("call_w", "write", json!({"path": "x.txt", "content": "no"})),
        text("read only"),
        text("ok"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "@explore, find the thing").await?;

    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(b.len(), 2, "the parent model does not run");
    assert_eq!(tool_names(&b[0]), ["read", "grep"]);
    let system = b[0]["messages"][0]["content"].as_str().unwrap_or_default();
    assert!(system.ends_with("Only read files."), "{system}");
    assert!(!e.work.join("x.txt").exists());
    let t = &k.tasks(&sid).await?[0];
    assert_eq!(
        (t.agent.as_deref(), t.prompt.as_str(), t.status.as_str()),
        (Some("explore"), "@explore, find the thing", "completed")
    );
    let call = tool_data(&k, &sid).await?;
    assert_eq!(
        (&call["name"], &call["output"]),
        (&json!("agent"), &json!("read only"))
    );
    assert!(t.call_id.is_some());
    assert_eq!(t.call_id.as_deref(), call["call_id"].as_str());
    let write = tool_data(&k, &t.session_id).await?;
    assert_eq!(write["status"], "error");
    assert!(
        write["output"]
            .as_str()
            .is_some_and(|o| o.contains("unknown tool")),
        "{write}"
    );

    turn(&k, &mut rx, &sid, "r2", "thanks").await?;
    let b = bodies.lock().map_err(|_| "poisoned")?.clone();
    let parent = b[2].to_string();
    assert!(parent.contains("read only"), "the parent sees the result");
    let spec = b[2]["tools"]
        .as_array()
        .and_then(|ts| ts.iter().find(|t| t["function"]["name"] == "agent"))
        .ok_or("no agent tool")?
        .to_string();
    assert!(
        !spec.contains("explore") && !spec.contains("subagent_type"),
        "{spec}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_child_inherits_the_parent_s_always_allow() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("call_p", "write", json!({"path": "p.txt", "content": "p"})),
        text("granted"),
        agent_call(false),
        tool("call_r", "read", json!({"path": "p.txt"})),
        tool("call_c", "write", json!({"path": "p.txt", "content": "c"})),
        tool("call_q", "write", json!({"path": "q.txt", "content": "q"})),
        text("child wrote"),
        text("parent done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "write it").await?;
    let req = opened(&mut rx).await?;
    assert_eq!(req["tool"], "write");
    assert!(k.grant(&request_id(&req)?, false).await?, "allow always");
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    k.prompt(&sid, "r2", "delegate").await?;
    let req = match until(&mut rx, kind::REQUEST_OPENED).await? {
        Signal::Durable(ev) => ev,
        Signal::Live { .. } => return Err("live request".into()),
    };
    assert_eq!(
        req.data["subject"], "q.txt",
        "the path the parent allowed does not ask again"
    );
    let child = req.aggregate_id.clone();
    assert!(k.reply(&request_id(&req.data)?, Reply::Allow));
    let t = task_status(&k, &sid, "completed").await?;
    assert_eq!(t.session_id, child);
    let results = tool_results(&k, &child).await?;
    assert_eq!(results.len(), 3);
    assert_eq!(
        results[1].0, "completed",
        "the inherited grant ran without asking"
    );
    assert_eq!(results[2].0, "completed", "the answered ask ran");
    assert_eq!(std::fs::read_to_string(e.work.join("p.txt"))?, "c");
    assert_eq!(
        of(&events(&k, &sid).await?, kind::REQUEST_OPENED).len(),
        1,
        "only the parent's first ask opened"
    );
    assert_eq!(
        of(&events(&k, &child).await?, kind::REQUEST_OPENED).len(),
        1,
        "the child asked for the path no grant covers"
    );
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_child_permission_is_answered_in_the_child() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        agent_call(false),
        tool("call_w", "write", json!({"path": "c.txt", "content": "x"})),
        text("child wrote"),
        text("parent done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
    let t = &k.tasks(&sid).await?[0];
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
    let (url, _) = serve(vec![agent_call(false), hang(&["partial"])]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "delegate").await?;
    let child = task_status(&k, &sid, "running").await?.session_id;
    until_in(&mut rx, &child, kind::STEP_STARTED).await?;
    assert!(k.interrupt(&sid));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let t = &k.tasks(&sid).await?[0];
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
async fn interrupting_a_fan_out_starts_no_further_children() -> Test {
    const CALLS: usize = 50;
    const OPEN: usize = 10;

    let e = env()?;
    let ids: Vec<String> = (0..CALLS).map(|i| format!("call_{i}")).collect();
    let fan: Vec<(&str, &str, Value)> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let args = json!({
                "description": format!("child {i}"),
                "prompt": format!("work {i}"),
                "run_in_background": false,
            });
            (id.as_str(), "agent", args)
        })
        .collect();
    let mut scripts = vec![calls(&fan)];
    scripts.extend((0..CALLS).map(|_| hang(&[])));
    let (url, bodies) = serve(scripts).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "delegate").await?;
    bodies_len(&bodies, 1 + OPEN).await?;
    assert!(k.interrupt(&sid));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let r = k.reader().await?;
    let tasks = k.tasks(&sid).await?;
    assert_eq!(tasks.len(), OPEN);
    assert!(tasks.iter().all(|t| t.status == "cancelled"));
    let children = r
        .sessions()?
        .val
        .iter()
        .filter(|s| s.parent_id.as_deref() == Some(sid.as_str()))
        .count();
    assert_eq!(children, OPEN);
    assert_eq!(bodies_of(&bodies)?.len(), 1 + OPEN);
    let parts: Vec<Value> = r
        .messages(&sid)?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool" && p.data["name"] == "agent")
        .map(|p| p.data.clone())
        .collect();
    assert_eq!(parts.len(), CALLS);
    assert!(
        parts
            .iter()
            .all(|p| p["status"] == "error" && p["output"] == "interrupted"),
        "every call ends interrupted"
    );
    k.shutdown().await;
    Ok(())
}

async fn restart_resumes_subagent(background: bool, bus: Option<usize>) -> Test {
    let e = env()?;
    let (url, _) = serve(vec![agent_call(background), hang(&[]), hang(&[])]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "delegate").await?;
    let t = task_status(&k, &sid, "running").await?;
    until_in(&mut rx, &t.session_id, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve((0..6).map(|_| text("carried on")).collect()).await?;
    let mut c = cfg(&e.data, &url);
    if let Some(bus) = bus {
        c.bus = bus;
    }
    let k = Kernel::open(&e.data, c)?;
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!(
        (
            done.id.as_str(),
            done.attempt,
            done.background,
            done.result.as_deref()
        ),
        (t.id.as_str(), 1, true, Some("carried on"))
    );
    let turns = k.reader().await?.aggregate(&t.session_id)?;
    let ends: Vec<_> = of(&turns, kind::TURN_FINISHED)
        .iter()
        .map(|e| (e.data["reason"].clone(), e.data["by"].clone()))
        .collect();
    assert_eq!(
        ends,
        [
            (json!("interrupted"), json!("restart")),
            (json!("stop"), Value::Null)
        ]
    );
    let msgs = k.reader().await?.messages(&t.session_id)?.val;
    assert_eq!(
        msgs.iter().filter(|m| m.role == "user").count(),
        1,
        "the subagent continues instead of being prompted again"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_resumes_a_running_background_subagent() -> Test {
    restart_resumes_subagent(true, None).await
}

#[tokio::test]
async fn a_resumed_task_settles_when_its_waiter_lags() -> Test {
    restart_resumes_subagent(true, Some(1)).await
}

#[tokio::test(flavor = "current_thread")]
async fn a_resumed_child_sends_its_delivered_input_through_the_task_rerun() -> Test {
    const RID: &str = "child-delivered-at-restart";
    const TEXT: &str = "child delivered marker";

    let e = env()?;
    let (url, _) = serve(vec![agent_call(true), hang(&[]), hang(&[])]).await?;
    let (k, parent, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&parent, "delegate", "delegate").await?;
    let task = task_status(&k, &parent, "running").await?;
    let child = task.session_id.clone();
    until_in(&mut rx, &child, kind::STEP_STARTED).await?;
    let turn = of(&events(&k, &child).await?, kind::TURN_STARTED)[0].data["turn_id"].clone();
    k.shutdown().await;
    drop(k);

    let mut store = plasma_store::Store::open(&e.data)?;
    let new = |id: &str, event_kind: &str, data: Value| plasma_store::NewEvent {
        id: id.into(),
        aggregate_id: child.clone(),
        kind: event_kind.into(),
        version: 1,
        data,
    };
    store.append(vec![
        new(
            &format!("prompt:{child}:{RID}"),
            kind::PROMPT_QUEUED,
            json!({"request_id": RID, "text": TEXT, "steer": false}),
        ),
        new(
            "child-message",
            kind::MESSAGE_CREATED,
            json!({"id": "child-message", "role": "user", "request_id": RID}),
        ),
        new(
            "child-delivered",
            plasma_store::input::UPDATED,
            json!({
                "request_id": RID, "state": "delivered", "messageID": "child-message",
                "turnID": turn, "actualDelivery": "nextTurn",
            }),
        ),
        new(
            "child-text",
            kind::MESSAGE_PART_UPDATED,
            json!({
                "message_id": "child-message", "id": "text", "kind": "text",
                "data": {"text": TEXT},
            }),
        ),
    ])?;
    drop(store);

    let (url, bodies) = serve((0..6).map(|_| text("carried on")).collect()).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    task_status(&k, &parent, "completed").await?;
    let receipt = k.input(&child, RID).await?.ok_or("no child receipt")?;
    assert_eq!(receipt["state"], "consumed");
    assert!(receipt["firstStepID"].is_string());
    assert_ne!(receipt["turnID"], turn);
    let carrying = bodies_of(&bodies)?
        .iter()
        .filter(|b| b.to_string().contains(TEXT))
        .count();
    assert_eq!(carrying, 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn restart_resumes_detached_task_without_replaying_its_child_queue() -> Test {
    const CHILD_RID: &str = "child-queued-at-restart";
    const CHILD_TEXT: &str = "detached child queue marker";
    const ROOT_RID: &str = "root-queued-at-restart";
    const ROOT_TEXT: &str = "independent root recovery marker";

    let e = env()?;
    let (url, _) = serve(vec![agent_call(true), hang(&[]), hang(&[])]).await?;
    let (k, parent, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let root = session(&k, &e).await?;
    k.prompt(&parent, "delegate", "delegate").await?;
    let task = task_status(&k, &parent, "running").await?;
    assert!(task.background);
    let child = &task.session_id;
    until_in(&mut rx, child, kind::STEP_STARTED).await?;

    // Keep the child's current turn open so the real admission path writes an
    // accepted, undelivered input without letting the child drain its queue.
    assert!(matches!(
        k.prompt_files(child, CHILD_RID, CHILD_TEXT, vec![], false)
            .await?,
        Admission::Queued(_)
    ));
    let child_receipt = k.input(child, CHILD_RID).await?.ok_or("no child receipt")?;
    assert_eq!(child_receipt["state"], "admitted");
    assert_eq!(child_receipt["admission"], "queued");
    assert!(child_receipt.get("messageID").is_none());
    k.shutdown().await;
    drop(k);

    let mut store = plasma_store::Store::open(&e.data)?;
    store.append(vec![
        plasma_store::NewEvent {
            id: format!("prompt:{root}:{ROOT_RID}"),
            aggregate_id: root.clone(),
            kind: kind::PROMPT_QUEUED.into(),
            version: 1,
            data: json!({
                "request_id": ROOT_RID, "text": ROOT_TEXT, "files": [],
                "steer": false, "agent": null, "intent": "queue",
            }),
        },
        plasma_store::NewEvent {
            id: format!("admission:{root}:{ROOT_RID}"),
            aggregate_id: root.clone(),
            kind: plasma_store::input::UPDATED.into(),
            version: 1,
            data: json!({"request_id": ROOT_RID, "admission": "started"}),
        },
    ])?;
    let read = store.reader()?;
    let child_session = read.session(child)?.val.ok_or("no child session")?;
    assert_eq!(child_session.parent_id.as_deref(), Some(parent.as_str()));
    assert_eq!(child_session.status, "running");
    assert_eq!(
        read.input(child, CHILD_RID)?.val.as_ref(),
        Some(&child_receipt)
    );
    let root_session = read.session(&root)?.val.ok_or("no root session")?;
    assert!(root_session.parent_id.is_none());
    assert_eq!(root_session.status, "idle");
    let root_before = read.input(&root, ROOT_RID)?.val.ok_or("no root receipt")?;
    assert_eq!(root_before["state"], "admitted");
    assert_eq!(root_before["admission"], "started");
    let child_before = read.aggregate(child)?.len();
    drop(read);
    drop(store);

    let (url, bodies) = serve((0..6).map(|_| text("carried on")).collect()).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    // No await after open: queue recovery admits synchronously, while the
    // authorized continuation has only been spawned on this runtime.
    assert!(k.running(&root), "startup did not admit the root control");
    assert!(!k.running(child), "queue recovery created a child runner");

    let done = task_status(&k, &parent, "completed").await?;
    assert_eq!(done.id, task.id);
    assert_eq!(done.session_id, *child);
    assert_eq!(done.attempt, task.attempt);
    assert!(done.background);
    assert_eq!(done.result.as_deref(), Some("carried on"));
    assert_eq!(k.tasks(&parent).await?.len(), 1);
    eventually(Duration::from_secs(10), async || {
        !k.running(&root) && !k.running(child)
    })
    .await?;

    let root_receipt = k.input(&root, ROOT_RID).await?.ok_or("lost root receipt")?;
    assert_eq!(root_receipt["state"], "consumed");
    assert_eq!(root_receipt["requestID"], ROOT_RID);
    assert_eq!(root_receipt["sessionID"], root.as_str());
    assert_eq!(root_receipt["actualDelivery"], "nextTurn");
    let read = k.reader().await?;
    let root_events = read.aggregate(&root)?;
    assert_eq!(
        root_events
            .iter()
            .filter(|e| e.kind == kind::MESSAGE_CREATED && e.data["request_id"] == ROOT_RID)
            .count(),
        1
    );
    let child_events = read.aggregate(child)?;
    let child_turn_ends: Vec<_> = child_events
        .iter()
        .skip(child_before)
        .filter(|e| e.kind == kind::TURN_FINISHED)
        .map(|e| (e.data["reason"].clone(), e.data["by"].clone()))
        .collect();
    assert_eq!(
        child_turn_ends,
        [
            (json!("interrupted"), json!("restart")),
            (json!("stop"), Value::Null),
        ],
        "the authorized task must finish its interrupted child turn"
    );
    assert!(
        child_events
            .iter()
            .skip(child_before)
            .all(|e| e.data["request_id"] != CHILD_RID),
        "restart appended events for the child queue input"
    );
    assert_eq!(k.input(child, CHILD_RID).await?, Some(child_receipt));
    let messages = read.messages(child)?.val;
    assert_eq!(
        messages.iter().filter(|m| m.role == "user").count(),
        1,
        "authorized restart continues the original turn without re-prompting"
    );

    {
        let bodies = bodies.lock().map_err(|_| "poisoned")?;
        let root_calls = bodies
            .iter()
            .filter(|b| b.to_string().contains(ROOT_TEXT))
            .count();
        assert_eq!(root_calls, 1);
        assert!(bodies.iter().all(|b| !b.to_string().contains(CHILD_TEXT)));
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn directly_cancelling_a_detached_subagent_leaves_its_sibling_running() -> Test {
    const TARGET: &str = "hold the target child";
    const SIBLING: &str = "hold the sibling child";
    let e = env()?;
    let background = |prompt| {
        json!({
            "description": prompt,
            "prompt": prompt,
            "model": "held/m1",
            "run_in_background": true,
        })
    };
    let (url, _) = serve(vec![
        calls(&[
            ("call_target", "agent", background(TARGET)),
            ("call_sibling", "agent", background(SIBLING)),
        ]),
        text("parent done"),
        text("noted"),
        text("noted"),
    ])
    .await?;
    // Separate the child streams from the parent's responses. Both scripts
    // hold the stream indefinitely, regardless of which child connects first.
    let (held_url, requests) =
        serve(vec![hang(&["child active"]), hang(&["child active"])]).await?;
    let mut config = cfg(&e.data, &url);
    let mut held = config.providers[0].clone();
    held.name = "held".into();
    held.base_url = held_url;
    config.providers.push(held);
    let (k, parent, mut rx) = open(&e, config.clone()).await?;
    let mut streams = k.subscribe();
    let end = turn(&k, &mut rx, &parent, "delegate", "delegate to two agents").await?;
    assert_eq!(end.data["reason"], "stop");
    let mut streaming = std::collections::BTreeSet::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while streaming.len() < 2 {
            if let Signal::Live { session_id, .. } = until(&mut streams, kind::PART_DELTA).await?
                && session_id != parent
            {
                streaming.insert(session_id);
            }
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await??;
    {
        let requests = requests.lock().map_err(|_| "poisoned")?;
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|body| {
            let user = last_user(body);
            user.contains(TARGET) ^ user.contains(SIBLING)
        }));
        for prompt in [TARGET, SIBLING] {
            assert_eq!(
                requests
                    .iter()
                    .filter(|b| last_user(b).contains(prompt))
                    .count(),
                1,
                "missing or duplicate provider request for {prompt}"
            );
        }
    }

    let initial = k.tasks(&parent).await?;
    assert_eq!(initial.len(), 2);
    let target = initial
        .iter()
        .find(|t| t.prompt == TARGET)
        .ok_or("missing target")?;
    let sibling = initial
        .iter()
        .find(|t| t.prompt == SIBLING)
        .ok_or("missing sibling")?;
    assert_ne!(target.id, sibling.id);
    assert_ne!(target.session_id, sibling.session_id);
    assert_eq!(
        streaming,
        [target.session_id.clone(), sibling.session_id.clone()].into()
    );
    for task in [target, sibling] {
        assert_eq!(task.parent_id, parent);
        assert_eq!(task.kind, "agent");
        assert!(task.background);
        assert_eq!(task.status, "running");
        assert!(k.running(&task.session_id));
    }

    async fn cancel_and_settle(
        k: &Kernel,
        parent: &str,
        rx: &mut broadcast::Receiver<Signal>,
        task: &plasma_kernel::Task,
    ) -> Result<plasma_kernel::Task, Box<dyn std::error::Error>> {
        assert!(k.cancel_task(&task.id));
        let end = until_in(rx, &task.session_id, kind::TURN_FINISHED).await?;
        assert_eq!(end.data["reason"], "interrupted");
        let terminal = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = until_in(rx, parent, kind::TASK_UPDATED).await?;
                if event.data["task"]["id"] == task.id
                    && event.data["task"]["completed"].is_number()
                {
                    return Ok::<_, Box<dyn std::error::Error>>(event);
                }
            }
        })
        .await??;
        assert_eq!(terminal.data["task"]["status"], "cancelled");
        let settled = k
            .tasks(parent)
            .await?
            .into_iter()
            .find(|t| t.id == task.id)
            .ok_or("lost task")?;
        assert_eq!(settled.status, "cancelled");
        assert_eq!(settled.session_id, task.session_id);
        assert_eq!(settled.parent_id, parent);
        assert_eq!(settled.attempt, task.attempt);
        assert!(settled.background && settled.completed.is_some());
        Ok(settled)
    }

    let cancelled_target = cancel_and_settle(&k, &parent, &mut rx, target).await?;
    let after = k.tasks(&parent).await?;
    assert_eq!(after.len(), 2);
    assert_eq!(
        after.iter().find(|t| t.id == sibling.id),
        Some(sibling),
        "direct cancellation changed the sibling's durable task"
    );
    assert!(k.running(&sibling.session_id));
    assert!(of(&events(&k, &sibling.session_id).await?, kind::TURN_FINISHED).is_empty());

    // Cancel the sibling separately for the restart check, after proving isolation.
    let cancelled_sibling = cancel_and_settle(&k, &parent, &mut rx, sibling).await?;
    k.shutdown().await;
    drop(k);

    let k = Kernel::open(&e.data, config)?;
    let settled = [&cancelled_target, &cancelled_sibling];
    // Recovery registers resumed tasks before open returns. Check both IDs
    // before yielding to any recovery work on the current-thread runtime.
    for task in settled {
        assert!(!k.cancel_task(&task.id), "restart registered {}", task.id);
        assert!(!k.running(&task.session_id));
    }
    for task in settled {
        assert_eq!(k.task(&task.id).await?.as_ref(), Some(task));
        assert!(!k.running(&task.session_id));
        let reader = k.reader().await?;
        let child = reader.session(&task.session_id)?.val.ok_or("lost child")?;
        assert_eq!(child.status, "idle");
        assert_eq!(child.parent_id.as_deref(), Some(parent.as_str()));
        let events =
            reader.aggregate_of(&task.session_id, &[kind::TURN_STARTED, kind::TURN_FINISHED])?;
        assert_eq!(events.len(), 2, "restart changed the child's turn history");
        assert_eq!(events[0].kind, kind::TURN_STARTED);
        assert_eq!(events[1].kind, kind::TURN_FINISHED);
        assert_eq!(events[1].data["reason"], "interrupted");
    }
    let after_restart = k.tasks(&parent).await?;
    assert_eq!(after_restart.len(), 2);
    for task in settled {
        assert_eq!(after_restart.iter().find(|t| t.id == task.id), Some(task));
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_resumes_a_running_foreground_subagent() -> Test {
    restart_resumes_subagent(false, None).await
}

#[tokio::test]
async fn a_restart_answers_the_parent_s_foreground_agent_call_with_the_resumed_task() -> Test {
    let e = env()?;
    let call_id = "tool:call_a";
    let call = tool(
        call_id,
        "agent",
        json!({"description": "look around", "prompt": "find the thing", "run_in_background": false}),
    );
    let (url, _) = serve(vec![call, hang(&[]), hang(&[])]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "delegate").await?;
    let t = task_status(&k, &sid, "running").await?;
    until_in(&mut rx, &t.session_id, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve((0..6).map(|_| text("carried on")).collect()).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!(done.id.as_str(), t.id.as_str());
    assert_eq!(k.tasks(&sid).await?.len(), 1);
    let call = k
        .reader()
        .await?
        .messages(&sid)?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .find(|p| p.kind == "tool" && p.data["name"] == "agent")
        .map(|p| p.data.clone())
        .ok_or("the parent kept no agent tool call")?;
    assert_eq!(call["status"], "completed");
    assert_eq!(call["call_id"], call_id);
    assert!(
        call["output"]
            .as_str()
            .is_some_and(|o| o.contains(t.id.as_str())),
        "{call}"
    );
    let note = format!("Task {} (", t.id);
    let seen = bodies.lock().map_err(|_| "poisoned")?.clone();
    assert!(
        seen.iter().any(|body| {
            body["messages"].as_array().is_some_and(|messages| {
                let original_call = messages.iter().any(|message| {
                    message["role"] == "assistant"
                        && message["tool_calls"]
                            .as_array()
                            .is_some_and(|calls| calls.iter().any(|call| call["id"] == call_id))
                });
                original_call
                    && messages.iter().any(|message| {
                        message["role"] == "tool"
                            && message["tool_call_id"] == call_id
                            && message["content"]
                                .as_str()
                                .is_some_and(|output| output.contains(&note))
                    })
            })
        }),
        "the retried turn reads the resumed task under its original tool call ID"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_answers_each_agent_call_with_its_own_task_despite_identical_prompts() -> Test {
    let e = env()?;
    let args = json!({"description": "look around", "prompt": "find the thing", "run_in_background": false});
    let (url, bodies) = serve(vec![
        calls(&[
            ("call_a", "agent", args.clone()),
            ("call_b", "agent", args.clone()),
            ("call_c", "agent", args),
        ]),
        hang(&[]),
        hang(&[]),
        hang(&[]),
    ])
    .await?;
    let (k, sid, _rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "delegate").await?;
    bodies_len(&bodies, 4).await?;
    let before = k.tasks(&sid).await?;
    assert_eq!(before.len(), 3);
    k.shutdown().await;
    drop(k);

    let (url, _) = serve((0..8).map(|_| text("carried on")).collect()).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let msgs = k.reader().await?.messages(&sid)?.val;
    let parts: Vec<&Value> = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool" && p.data["name"] == "agent")
        .map(|p| &p.data)
        .collect();
    assert_eq!(parts.len(), 3);
    for t in &before {
        let call_id = t.call_id.as_deref().ok_or("task without a call id")?;
        let call = parts
            .iter()
            .find(|c| c["call_id"] == call_id)
            .ok_or("the parent lost a call")?;
        assert_eq!(call["status"], "completed");
        assert!(
            call["output"]
                .as_str()
                .is_some_and(|o| o.contains(t.id.as_str())),
            "{call_id} was answered with another child's task: {call}"
        );
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_answers_the_call_with_the_prompt_for_a_task_without_a_call_id() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![agent_call(false), hang(&[])]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "delegate").await?;
    let mut t = task_status(&k, &sid, "running").await?;
    until_in(&mut rx, &t.session_id, kind::STEP_STARTED).await?;
    k.shutdown().await;
    drop(k);

    t.call_id = None;
    let mut store = plasma_store::Store::open(&e.data)?;
    store.append(vec![plasma_store::NewEvent {
        id: "legacy-task".into(),
        aggregate_id: sid.clone(),
        kind: kind::TASK_UPDATED.into(),
        version: 1,
        data: json!({ "task": t }),
    }])?;
    drop(store);

    let (url, _) = serve((0..4).map(|_| text("carried on")).collect()).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let call = k
        .reader()
        .await?
        .messages(&sid)?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .find(|p| p.kind == "tool" && p.data["name"] == "agent")
        .map(|p| p.data.clone())
        .ok_or("the parent kept no agent tool call")?;
    assert_eq!(call["status"], "completed");
    assert!(
        call["output"]
            .as_str()
            .is_some_and(|o| o.contains(t.id.as_str())),
        "{call}"
    );
    k.shutdown().await;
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
    c.providers[0].wire = Wire::Anthropic;
    c.idle = Duration::from_millis(200);
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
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
    c.providers[0].wire = Wire::Anthropic;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "go").await?;
    until(&mut rx, kind::PART_DELTA).await?;
    assert!(k.interrupt(&sid));
    until(&mut rx, kind::TURN_FINISHED).await?;
    turn(&k, &mut rx, &sid, "r2", "again").await?;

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
                json!({"description": "bg", "prompt": "work", "run_in_background": true}),
            ),
            ("call_p", "write", json!({"path": "p.txt", "content": "p"})),
        ]),
        tool("call_c", "write", json!({"path": "c.txt", "content": "c"})),
        text("child done"),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    c.queue = 1;
    let (k, sid, mut rx) = open(&e, c).await?;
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "hi").await?;
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "failed");
    assert!(of(&events(&k, &sid).await?, kind::STEP_RETRYING).is_empty());
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 1);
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
    c.providers[0].models[0].max_output = Some(5000);
    c.providers[0].models[0].effort = Some(Effort::MAX);
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "one").await?;
    k.set_model(&sid, "fake/m1#low").await?;
    turn(&k, &mut rx, &sid, "r2", "two").await?;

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
async fn model_and_effort_stay_local_and_seed_new_sessions_after_restart() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), text("b"), text("c"), text("d")]).await?;
    let config = || {
        let mut c = cfg(&e.data, &url);
        c.providers[0].models[0].efforts = Some(vec![Effort::LOW, Effort::HIGH]);
        c.providers[0].models[1].efforts = Some(vec![Effort::LOW, Effort::HIGH]);
        c
    };
    let (k, first, mut rx) = open(&e, config()).await?;
    let second = session(&k, &e).await?;
    k.select_model_for(Some(&first), Some("fake/m2"), None)
        .await?;
    k.select_model_for(Some(&first), None, Some("low")).await?;
    turn(&k, &mut rx, &first, "r1", "one").await?;
    k.shutdown().await;

    let k = Kernel::open(&e.data, config())?;
    let mut rx = k.subscribe();
    let third = session(&k, &e).await?;
    k.select_model_for(Some(&second), None, Some("high"))
        .await?;
    assert_eq!(k.model_selection()?.1.as_deref(), Some("fake/m2#high"));
    turn(&k, &mut rx, &second, "r2", "two").await?;
    turn(&k, &mut rx, &third, "r3", "three").await?;
    turn(&k, &mut rx, &first, "r4", "four").await?;
    let requests = bodies_of(&bodies)?;
    assert_eq!(requests.len(), 4);
    for (request, (model, effort)) in
        requests
            .iter()
            .zip([("m2", "low"), ("m1", "high"), ("m2", "low"), ("m2", "low")])
    {
        assert_eq!(request["model"], model);
        assert_eq!(request["reasoning_effort"], effort);
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn native_workflow_children_use_the_selected_model_and_effort() -> Test {
    let e = env()?;
    let agents = e.work.join(".plasma/agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(
        agents.join("worker.md"),
        "---\nname: worker\nmodel: fake/m2#medium\n---\nDo the task.",
    )?;
    let (url, bodies) = serve((0..7).map(|_| text("done")).collect()).await?;
    let mut c = cfg(&e.data, &url);
    c.providers[0].models[0].effort = Some(Effort::MAX);
    c.providers[0].models[1].effort = Some(Effort::HIGH);
    let (k, sid, mut rx) = open(&e, c).await?;
    k.set_model(&sid, "fake/m1#low").await?;
    let def = plasma_workflow::Def {
        source: plasma_workflow::Source::Dynamic,
        path: None,
        script: plasma_workflow::parse(
            r#"export const meta = { name: "settings", description: "Check child settings" };
            const out = [];
            for (const opts of [
                {},
                { effort: "high" },
                { subagent_type: "worker" },
                { subagent_type: "worker", effort: "low" },
                { subagent_type: "worker", model: "fake/m1#medium" },
                { model: "fake/m2#high", effort: "medium" },
                { model: "fake/m2" },
            ]) out.push(await agent("Reply done", opts));
            return out;"#,
        )?,
    };
    let run = k.start_workflow(&sid, def, None).await?;
    until_in(&mut rx, &run.run.id, plasma_workflow::kind::COMPLETED).await?;
    let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
    assert_eq!(detail.run.status, plasma_workflow::Status::Completed);
    assert_eq!(detail.run.result, Some(json!(vec!["done"; 7])));
    let expected = [
        ("m1", "low", "fake/m1#low"),
        ("m1", "high", "fake/m1#high"),
        ("m2", "medium", "fake/m2#medium"),
        ("m2", "low", "fake/m2#low"),
        ("m1", "medium", "fake/m1#medium"),
        ("m2", "medium", "fake/m2#medium"),
        ("m2", "high", "fake/m2"),
    ];
    let requests = bodies_of(&bodies)?;
    let tasks = k.tasks(&sid).await?;
    assert_eq!(requests.len(), expected.len());
    assert_eq!(tasks.len(), expected.len());
    assert_eq!(detail.steps.len(), expected.len());
    for (i, (model, effort, stored)) in expected.iter().enumerate() {
        assert_eq!(requests[i]["model"], *model, "request {i}");
        assert_eq!(requests[i]["reasoning_effort"], *effort, "request {i}");
        assert_eq!(tasks[i].model.as_deref(), Some(*stored));
        assert_eq!(
            tasks[i].slug.as_deref(),
            Some(if (2..=4).contains(&i) {
                "worker"
            } else {
                "reply-done"
            })
        );
        assert_eq!(
            k.reader()
                .await?
                .session(&tasks[i].session_id)?
                .val
                .ok_or("missing child")?
                .slug,
            tasks[i].slug
        );
        assert_eq!(tasks[i].status, "completed");
        assert_eq!(tasks[i].call_id, None);
        assert_eq!(
            detail.steps[i].task_id.as_deref(),
            Some(tasks[i].id.as_str())
        );
        assert_eq!(
            k.reader()
                .await?
                .session(&tasks[i].session_id)?
                .val
                .ok_or("missing child session")?
                .model
                .as_deref(),
            Some(*stored)
        );
    }
    assert_eq!(tasks[2].agent.as_deref(), Some("worker"));
    assert_eq!(tasks[3].agent.as_deref(), Some("worker"));
    assert_eq!(
        k.reader()
            .await?
            .session(&sid)?
            .val
            .ok_or("missing parent session")?
            .model
            .as_deref(),
        Some("fake/m1#low")
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn native_workflow_rejects_unsupported_tiers_and_efforts_before_starting_a_child() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("unexpected")]).await?;
    let mut c = cfg(&e.data, &url);
    c.providers[0].models[0].effort = Some(Effort::HIGH);
    let (k, sid, mut rx) = open(&e, c).await?;
    k.set_model(&sid, "fake/m1#low").await?;
    for (opts, error) in [
        (
            json!({"model": "strong", "effort": "high"}),
            "unsupported model or tier `strong`",
        ),
        (
            json!({"model": "standard"}),
            "unsupported model or tier `standard`",
        ),
        (json!({"model": "fast"}), "unsupported model or tier `fast`"),
        (json!({"effort": "max"}), "does not support effort `max`"),
        (json!({"effort": "huge"}), "has no effort `huge`"),
        (json!({"effort": ""}), "is not an effort label"),
        (
            json!({"model": "fake/m1#max"}),
            "does not support effort `max`",
        ),
        (
            json!({"model": "fake/m2", "effort": "low"}),
            "does not support effort `low`",
        ),
    ] {
        let def = plasma_workflow::Def {
            source: plasma_workflow::Source::Dynamic,
            path: None,
            script: plasma_workflow::parse(&format!(
                "export const meta = {{ name: 'reject', description: 'Reject unsupported settings' }}; return await agent('Reply done', {opts});"
            ))?,
        };
        let run = k.start_workflow(&sid, def, None).await?;
        until_in(&mut rx, &run.run.id, plasma_workflow::kind::FAILED).await?;
        let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
        assert_eq!(detail.run.status, plasma_workflow::Status::Failed);
        assert!(
            detail
                .run
                .error
                .as_deref()
                .is_some_and(|e| e.contains(error)),
            "{detail:?}"
        );
        assert_eq!(detail.steps.len(), 1);
        assert_eq!(detail.steps[0].state, plasma_workflow::StepState::Failed);
        assert!(detail.steps[0].task_id.is_none());
        assert!(k.tasks(&sid).await?.is_empty());
        for body in bodies_of(&bodies)? {
            assert!(body["messages"].to_string().contains("<task-notification>"));
        }
        assert_eq!(
            k.reader()
                .await?
                .session(&sid)?
                .val
                .ok_or("missing parent session")?
                .model
                .as_deref(),
            Some("fake/m1#low")
        );
    }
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "write a lot").await?;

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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "write it").await?;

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
    let (k, sid, mut rx) = open(&e, c).await?;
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

const LIB_RS: &str = "pub fn parse(n: &str) -> Option<u32> {\n    n.trim().parse().ok()\n}\n";

const SIG: &str = "EqQBCkgIARABGAIiQL3m5yWb3r0dQ9mGJ0x3Jx0Qv7oAq1k0n5p8wQyZ8k1d2Vb3R9sX4e7T6u5i4o3p2a1s0d9f8g7h6j5k4l3z2x1c0vBhIM0lB1Q2w3e4r5t6y7uGgwqI1o2p3a4s5d6f7g8h9j0k1l2z3x4c5v6b7n8m9==";

fn workspace(e: &Env) -> std::io::Result<()> {
    std::fs::create_dir_all(e.work.join("src"))?;
    std::fs::create_dir_all(e.work.join(".git"))?;
    std::fs::write(
        e.work.join("AGENTS.md"),
        "Run `cargo test` before you report.\n",
    )?;
    std::fs::write(e.work.join("src/lib.rs"), LIB_RS)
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
    c.providers[0].wire = Wire::Anthropic;
    c.rules = plasma_kernel::Rules::new(vec![plasma_kernel::Rule::new(
        "*",
        "*",
        plasma_kernel::Action::Allow,
    )?]);
    Ok(c)
}

#[tokio::test]
async fn interleaved_thinking_blocks_replay_in_order_across_tool_results_and_restart() -> Test {
    let e = env()?;
    let start =
        json!({"type":"message_start","message":{"usage":{"input_tokens":9,"output_tokens":1}}});
    let think = |i: u32, t: &str, sig: &str| {
        [
            json!({"type":"content_block_start","index":i,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":i,"delta":{"type":"thinking_delta","thinking":t}}),
            json!({"type":"content_block_delta","index":i,"delta":{"type":"signature_delta","signature":sig}}),
            json!({"type":"content_block_stop","index":i}),
        ]
    };
    let mut frames = vec![start.clone()];
    frames.extend(think(0, "first", "sig-a"));
    frames.extend([
        json!({"type":"content_block_start","index":1,"content_block":{"type":"redacted_thinking","data":"opaque"}}),
        json!({"type":"content_block_stop","index":1}),
    ]);
    frames.extend(think(2, "second", "sig-b"));
    frames.extend([
        json!({"type":"content_block_start","index":3,"content_block":{"type":"tool_use","id":"toolu_1","name":"shell","input":{}}}),
        json!({"type":"content_block_delta","index":3,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"true\"}"}}),
        json!({"type":"content_block_stop","index":3}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}),
        json!({"type":"message_stop"}),
    ]);
    let done = |say: &str| {
        anthropic(
            &[
                start.clone(),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":say}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}),
                json!({"type":"message_stop"}),
            ],
            false,
        )
    };
    let want = json!([
        {"type":"thinking","thinking":"first","signature":"sig-a"},
        {"type":"redacted_thinking","data":"opaque"},
        {"type":"thinking","thinking":"second","signature":"sig-b"},
    ]);
    let thoughts = |body: &Value| -> Value {
        body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["role"] == "assistant")
            .flat_map(|m| m["content"].as_array().cloned().unwrap_or_default())
            .filter(|c| c["type"] == "thinking" || c["type"] == "redacted_thinking")
            .map(|mut c| {
                c.as_object_mut().map(|o| o.remove("cache_control"));
                c
            })
            .collect()
    };

    let (url, bodies) = serve(vec![anthropic(&frames, false), done("ok")]).await?;
    let (k, sid, mut rx) = open(&e, anthropic_cfg(&e.data, &url)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 2);
    assert_eq!(thoughts(&b[1]), want);
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve(vec![done("again")]).await?;
    let k = Kernel::open(&e.data, anthropic_cfg(&e.data, &url)?)?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r2", "more").await?;
    assert_eq!(thoughts(&bodies_of(&bodies)?[0]), want);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_thinking_block_hidden_after_display_still_replays_in_place() -> Test {
    let e = env()?;
    let call = Some(("toolu_1", "shell", json!({"command": "true"})));
    let (url, _) = serve(vec![step("first", "", call), step("", "ok", None)]).await?;
    let (k, sid, mut rx) = open(&e, anthropic_cfg(&e.data, &url)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let evs = events(&k, &sid).await?;
    let shown = of(&evs, kind::MESSAGE_PART_UPDATED)
        .into_iter()
        .find(|ev| ev.data["kind"] == "reasoning")
        .ok_or("no reasoning part")?;
    let (mid, pid) = (shown.data["message_id"].clone(), shown.data["id"].clone());
    k.shutdown().await;
    drop(k);

    plasma_store::Store::open(&e.data)?.append(vec![plasma_store::NewEvent {
        id: "hide".into(),
        aggregate_id: sid.clone(),
        kind: kind::MESSAGE_PART_UPDATED.into(),
        version: 1,
        data: json!({
            "message_id": mid, "id": pid, "kind": "reasoning",
            "data": {"text": "", "redacted": "opaque"},
        }),
    }])?;

    let (url, bodies) = serve(vec![step("", "again", None)]).await?;
    let k = Kernel::open(&e.data, anthropic_cfg(&e.data, &url)?)?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r2", "more").await?;
    let b = bodies_of(&bodies)?;
    let blocks: Vec<&Value> = b[0]["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "assistant")
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .map(|c| &c["type"])
        .collect();
    assert_eq!(blocks, ["redacted_thinking", "tool_use", "text"]);
    assert!(b[0].to_string().contains("\"data\":\"opaque\""));
    assert!(!b[0].to_string().contains("\"hidden\""));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_chat_tool_calls_extra_content_replays_across_steps_and_restart() -> Test {
    let e = env()?;
    let extra = json!({ "google": { "thought_signature": "c2lnLTE=" } });
    let mut first = tool("call_1", "shell", json!({ "command": "true" }));
    first.chunks[0] = chunk(
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","extra_content":extra,"function":{"name":"shell","arguments":"{\"command\":\"true\"}"}}]}}]}),
    );
    let replayed = |body: &Value| -> Vec<Value> {
        body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
            .map(|c| c["extra_content"].clone())
            .collect()
    };
    let allow = |mut c: Config| -> Result<Config, Box<dyn std::error::Error>> {
        c.rules = Rules::new(vec![Rule::new("*", "*", Action::Allow)?]);
        Ok(c)
    };

    let (url, bodies) = serve(vec![first, text("ok")]).await?;
    let (k, sid, mut rx) = open(&e, allow(cfg(&e.data, &url))?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 2);
    assert_eq!(replayed(&b[1]), vec![extra.clone()]);
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve(vec![text("again")]).await?;
    let k = Kernel::open(&e.data, allow(cfg(&e.data, &url))?)?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r2", "more").await?;
    assert_eq!(replayed(&bodies_of(&bodies)?[0]), [extra]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_tool_call_keeps_its_extra_content_when_its_permission_restarts_it() -> Test {
    let e = env()?;
    let extra = json!({ "google": { "thought_signature": "c2lnLTE=" } });
    let args = json!({"path": "b.txt", "content": "new"});
    let mut first = tool("call_1", "write", args.clone());
    first.chunks[0] = chunk(
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","extra_content":extra,"function":{"name":"write","arguments":args.to_string()}}]}}]}),
    );
    let (url, bodies) = serve(vec![first, text("written")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "write it").await?;
    let req = opened(&mut rx).await?;
    assert!(k.reply(&request_id(&req)?, Reply::Allow));
    until(&mut rx, kind::TURN_FINISHED).await?;
    let b = bodies_of(&bodies)?;
    let replayed: Vec<Value> = b[1]["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
        .map(|c| c["extra_content"].clone())
        .collect();
    assert_eq!(replayed, std::slice::from_ref(&extra));
    let evs = events(&k, &sid).await?;
    let running: Vec<&Value> = of(&evs, kind::MESSAGE_PART_UPDATED)
        .iter()
        .filter(|e| e.data["kind"] == "tool" && e.data["data"]["status"] == "running")
        .map(|e| &e.data["data"]["extra"])
        .collect();
    assert!(!running.is_empty() && running.iter().all(|x| **x == extra));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn cache_marks_and_the_system_prompt_stay_stable_across_a_four_step_turn() -> Test {
    let e = env()?;
    workspace(&e)?;
    let calls = [
        ("toolu_1", "read", json!({"path": "src/lib.rs"})),
        (
            "toolu_2",
            "grep",
            json!({"pattern": "parse", "path": "src"}),
        ),
        (
            "toolu_3",
            "edit",
            json!({"path": "src/lib.rs", "old": "parse().ok()", "new": "parse().ok().or(Some(0))"}),
        ),
        ("toolu_4", "shell", json!({"command": "true"})),
    ];
    let mut scripts: Vec<Script> = calls
        .into_iter()
        .map(|c| step("Read, search, edit, then test.", "", Some(c)))
        .collect();
    scripts.push(step("", "Done.", None));
    let (url, bodies) = serve(scripts).await?;
    let (k, sid, mut rx) = open(&e, anthropic_cfg(&e.data, &url)?).await?;
    turn(&k, &mut rx, &sid, "r1", "default parse to 0 and test").await?;
    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 5);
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;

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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "hello").await?;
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
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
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
    c.providers[0].models[1].id = "claude-test".into();
    c.model = Some("fake/claude-test".into());
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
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
    c.providers[0].wire = Wire::OpenaiChat;
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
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

fn allow_all(dir: &Path, url: &str) -> Result<Config, Box<dyn std::error::Error>> {
    let mut c = anthropic_cfg(dir, url)?;
    c.providers[0].wire = Wire::OpenaiChat;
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
async fn session_errors_are_scoped_to_the_current_session() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool("c1", "read", json!({"path": "other-missing"})),
        text("done"),
        tool("c2", "read", json!({"path": "own-missing"})),
        tool("c3", "session_errors", json!({})),
        tool("c4", "session_errors", json!({"session_id": "other"})),
        text("done"),
    ])
    .await?;
    let (k, other, mut rx) = open(&e, allow_all(&e.data, &url)?).await?;
    turn(&k, &mut rx, &other, "r1", "go").await?;
    let sid = session(&k, &e).await?;
    turn(&k, &mut rx, &sid, "r2", "go").await?;

    let parts = tool_parts(&k, &sid).await?;
    let result: Value = serde_json::from_str(parts[1]["output"].as_str().ok_or("no output")?)?;
    assert_eq!(result["errors"].as_array().ok_or("no errors")?.len(), 1);
    assert_eq!(result["errors"][0]["tool"], "read");
    assert!(result.to_string().contains("own-missing"));
    assert!(!result.to_string().contains("other-missing"));
    assert_eq!(parts[2]["status"], "error");
    assert!(
        parts[2]["output"]
            .as_str()
            .ok_or("no output")?
            .contains("expected an empty object")
    );
    assert!(
        tool_names(&bodies.lock().map_err(|_| "lock")?[2]).contains(&"session_errors".to_owned())
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_errors_report_nonzero_shell_exits_without_matching_output_text() -> Test {
    let e = env()?;
    std::fs::write(e.work.join("output.txt"), "Exit code: 9")?;
    let (url, _) = serve(vec![
        tool("c1", "shell", json!({"command": "echo 'Exit code: 9'"})),
        tool("c2", "read", json!({"path": "output.txt"})),
        tool("c3", "shell", json!({"command": "echo failed; exit 3"})),
        tool("c4", "session_errors", json!({})),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, allow_all(&e.data, &url)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;

    let parts = tool_parts(&k, &sid).await?;
    assert_eq!(parts[0]["status"], "completed");
    assert_eq!(parts[0]["exit"], 0);
    assert_eq!(parts[2]["status"], "error");
    assert_eq!(parts[2]["exit"], 3);
    assert_eq!(parts[2]["output"], "failed\nExit code: 3");
    let result: Value = serde_json::from_str(parts[3]["output"].as_str().ok_or("no output")?)?;
    let errors = result["errors"].as_array().ok_or("no errors")?;
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["tool"], "shell");
    assert_eq!(errors[0]["error"], "failed\nExit code: 3");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn model_shell_calls_report_exit_and_signal_without_losing_output() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "echo stdout; echo stderr >&2; exit 1"}),
        ),
        tool("c2", "shell", json!({"command": "echo boom; kill -9 $$"})),
        tool("c3", "shell", json!({"command": "echo fine"})),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, allow_all(&e.data, &url)?).await?;
    let mut live = k.subscribe();
    turn(&k, &mut rx, &sid, "r1", "go").await?;

    for (status, reason) in [
        ("failed", json!("exit 1")),
        ("failed", json!("killed by signal 9")),
        ("succeeded", Value::Null),
    ] {
        let Signal::Live { data, .. } = until(&mut live, "tool.finished").await? else {
            return Err("expected live tool.finished".into());
        };
        assert_eq!(data["outcome"]["status"], status);
        assert_eq!(data["outcome"]["error"]["message"], reason);
    }

    let parts = tool_parts(&k, &sid).await?;
    assert_eq!(parts[0]["status"], "error");
    assert_eq!(parts[0]["exit"], 1);
    assert_eq!(parts[0]["metadata"]["signal"], Value::Null);
    let output = parts[0]["output"].as_str().ok_or("no output")?;
    assert!(output.lines().any(|line| line == "stdout"));
    assert!(output.lines().any(|line| line == "stderr"));
    assert!(output.ends_with("Exit code: 1"));
    assert_eq!(parts[1]["status"], "error");
    assert_eq!(parts[1]["exit"], Value::Null);
    assert_eq!(parts[1]["metadata"]["signal"], 9);
    assert_eq!(parts[1]["output"], "boom\nExit code: killed by SIGKILL");
    assert_eq!(parts[2]["status"], "completed");
    assert_eq!(parts[2]["exit"], 0);

    let replay = bodies.lock().map_err(|_| "poisoned")?[3].clone();
    let msgs = replay["messages"].as_array().ok_or("no messages")?;
    for part in &parts[..2] {
        let msg = msgs
            .iter()
            .find(|m| m["role"] == "tool" && m["tool_call_id"] == part["call_id"])
            .ok_or("no tool result")?;
        assert_eq!(msg["content"], part["output"]);
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_shell_timeout_and_a_background_launch_carry_typed_facts() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "echo before; sleep 5", "timeout": 300}),
        ),
        tool(
            "c2",
            "shell",
            json!({"command": "sleep 30", "run_in_background": true}),
        ),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, allow_all(&e.data, &url)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;

    let parts = tool_parts(&k, &sid).await?;
    assert_eq!(parts[0]["status"], "error");
    assert_eq!(parts[0]["metadata"]["timed_out"], true);
    assert_eq!(parts[0]["exit"], Value::Null);
    assert!(
        parts[0]["output"]
            .as_str()
            .ok_or("no output")?
            .contains("before")
    );
    assert_eq!(parts[1]["status"], "completed");
    assert_eq!(parts[1]["exit"], Value::Null);
    assert!(parts[1]["metadata"]["task_id"].is_string());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_errors_obey_permission_denials() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![tool("c1", "session_errors", json!({})), text("done")]).await?;
    let mut c = allow_all(&e.data, &url)?;
    c.rules
        .push(Rule::new("session_errors", "*", Action::Deny)?);
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let parts = tool_parts(&k, &sid).await?;
    assert_eq!(parts[0]["status"], "error");
    assert!(
        parts[0]["output"]
            .as_str()
            .ok_or("no output")?
            .contains("denied")
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_inspect_reports_the_model_visible_tools() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![tool("c1", "session_inspect", json!({})), text("done")]).await?;
    let (k, sid, mut rx) = open(&e, allow_all(&e.data, &url)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;

    let parts = tool_parts(&k, &sid).await?;
    let result: Value = serde_json::from_str(parts[0]["output"].as_str().ok_or("no output")?)?;
    let tools = result["tools"].as_array().ok_or("no tools")?;
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == "session_inspect" && t["source"] == "session")
    );
    assert!(tools.iter().all(|t| t["permission"] == "allow"));
    assert!(result["context"].is_object());
    assert!(result["servers"].is_array());
    assert!(
        tool_names(&bodies.lock().map_err(|_| "lock")?[0]).contains(&"session_inspect".to_owned())
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_inspect_refuses_arguments_and_respects_deny_rules() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("c1", "session_inspect", json!({"x": 1})),
        tool("c2", "session_inspect", json!({})),
        text("done"),
    ])
    .await?;
    let mut c = allow_all(&e.data, &url)?;
    c.rules
        .push(Rule::new("session_inspect", "*", Action::Deny)?);
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let parts = tool_parts(&k, &sid).await?;
    assert_eq!(parts[0]["status"], "error");
    assert!(
        parts[0]["output"]
            .as_str()
            .ok_or("no output")?
            .contains("expected an empty object")
    );
    assert_eq!(parts[1]["status"], "error");
    assert!(
        parts[1]["output"]
            .as_str()
            .ok_or("no output")?
            .contains("denied")
    );
    k.shutdown().await;
    Ok(())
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
    let (k, sid, mut rx) = open(&e, allow_all(&e.data, &url)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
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
    turn(&k, &mut rx, &sid, "r2", "again").await?;
    let tools = tool_parts(&k, &sid).await?;
    assert_eq!(tools[4]["status"], "completed", "{}", tools[4]);
    assert_eq!(std::fs::read_to_string(e.work.join("a.txt"))?, "three\n");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn each_external_change_gets_one_reminder_before_editing() -> Test {
    use std::io::Write;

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
        text("first append"),
        text("still once"),
        text("second append"),
        tool(
            "c3",
            "edit",
            json!({"path": "a.txt", "old": "two", "new": "three"}),
        ),
        tool("c4", "read", json!({"path": "a.txt"})),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, allow_all(&e.data, &url)?).await?;
    for (r, p) in [("r1", "edit it"), ("r2", "next")] {
        k.prompt(&sid, r, p).await?;
        until(&mut rx, kind::TURN_FINISHED).await?;
    }
    assert_eq!(std::fs::read_to_string(&file)?, "two\n");
    let stamp = std::fs::metadata(&file)?.modified()?;
    for (i, rid, line) in [(1, "r3", "first line"), (2, "r5", "second line")] {
        let mut append = std::fs::File::options().append(true).open(&file)?;
        writeln!(append, "{line}")?;
        append.set_modified(stamp + Duration::from_secs(2 * i))?;
        drop(append);
        turn(&k, &mut rx, &sid, rid, "go on").await?;
        if i == 1 {
            turn(&k, &mut rx, &sid, "r4", "unchanged").await?;
        }
    }
    let edited = "user edit\nfirst line\nsecond line\n";
    std::fs::write(&file, edited)?;
    std::fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(stamp + Duration::from_secs(1))?;
    turn(&k, &mut rx, &sid, "r6", "attempt old edit then reread").await?;

    let b = bodies_of(&bodies)?;
    let reminder = "Files changed on disk. Re-read before editing:\n- a.txt";
    // Requests include earlier notices as history; only a new change adds one.
    let counts: Vec<_> = b
        .iter()
        .map(|body| {
            body.to_string()
                .matches("Files changed on disk. Re-read before editing:")
                .count()
        })
        .collect();
    assert_eq!(counts, [0, 0, 0, 0, 1, 1, 2, 3, 3, 3]);
    let msgs = k.reader().await?.messages(&sid)?.val;
    let parts: Vec<&Value> = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.data["text"] == reminder)
        .map(|p| &p.data)
        .collect();
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|p| p["synthetic"] == true));
    let tools = tool_parts(&k, &sid).await?;
    assert_eq!(tools.len(), 4);
    assert_eq!(tools[1]["status"], "completed", "{}", tools[1]);
    assert_eq!(tools[2]["status"], "error", "{}", tools[2]);
    assert!(
        tools[2]["output"]
            .as_str()
            .is_some_and(|s| s.starts_with("old text not found in a.txt")),
        "{}",
        tools[2]
    );
    assert_eq!(std::fs::read_to_string(&file)?, edited);
    assert_eq!(tools[3]["status"], "completed", "{}", tools[3]);
    assert_eq!(
        tools[3]["output"],
        "1\tuser edit\n2\tfirst line\n3\tsecond line\n"
    );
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
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "ping it").await?;
    let t = tool_data(&k, &sid).await?;
    assert_eq!(
        (&t["status"], &t["output"]),
        (&json!("completed"), &json!("echo:hi"))
    );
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
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "ping it").await?;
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

fn shell_cfg(e: &Env, url: &str, action: Action) -> Result<Config, Box<dyn std::error::Error>> {
    let mut c = cfg(&e.data, url);
    c.rules.push(Rule::new("shell", "*", action)?);
    Ok(c)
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
    let mut rx = k.subscribe();
    k.prompt(&sid, "r1", "go").await?;
    let Signal::Live { data, .. } = until(&mut rx, "tool.finished").await? else {
        return Err("expected live tool.finished".into());
    };
    assert_eq!(data["outcome"]["status"], "succeeded");
    let user = wait_user(&k, &sid, |u| u.len() > 1).await?;
    let out = tool_results(&k, &sid).await?;
    assert_eq!(out[0].0, "completed");
    assert!(
        out[0]
            .1
            .starts_with("Running in the background as task task_"),
        "{}",
        out[0].1
    );
    let t = k.tasks(&sid).await?.into_iter().next().ok_or("no task")?;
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
    until_idle(&k, &sid).await?;
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![
        tool("c_errors", "session_errors", json!({})),
        text("done"),
    ])
    .await?;
    let mut c = shell_cfg(&e, &url, Action::Allow)?;
    c.rules
        .push(Rule::new("session_errors", "*", Action::Allow)?);
    let k = Kernel::open(&e.data, c)?;
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r2", "inspect errors").await?;
    let parts = tool_parts(&k, &sid).await?;
    let report = parts
        .iter()
        .find(|p| p["name"] == "session_errors")
        .ok_or("no report")?;
    assert_eq!(report["status"], "completed");
    let result: Value = serde_json::from_str(report["output"].as_str().ok_or("no output")?)?;
    let errors = result["errors"].as_array().ok_or("no errors")?;
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["kind"], kind::TASK_UPDATED);
    assert_eq!(errors[0]["tool"], "shell");
    assert_eq!(errors[0]["task_id"], t.id);
    assert_eq!(errors[0]["error"], "exit 3");
    assert!(
        errors[0]["result"]
            .as_str()
            .ok_or("no result")?
            .contains("oops")
    );
    assert_eq!(errors[0]["log"], log);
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
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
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
    let t = k.tasks(&sid).await?.into_iter().next().ok_or("no task")?;
    assert_eq!(t.status, "running");
    assert!(k.cancel_task(&t.id));
    task_status(&k, &sid, "cancelled").await?;
    eventually(Duration::from_secs(5), async || !alive(&pid)).await?;
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_slow_foreground_agent_detaches_without_restarting() -> Test {
    let e = env()?;
    let (release, gate) = tokio::sync::oneshot::channel();
    let (url, requests) = serve_gated(
        vec![agent_call(false), text("parent done"), text("noted")],
        Some((is_child_request, text("child answer"), gate)),
    )
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    let t = task_status(&k, &sid, "running").await?;
    assert!(t.background);
    assert_eq!(t.attempt, 1);
    assert!(
        tool_data(&k, &sid).await?["output"]
            .as_str()
            .is_some_and(|s| s.contains(&t.id))
    );
    release.send(()).map_err(|()| "child disconnected")?;
    let notes = wait_user(&k, &sid, |u| {
        u.iter().any(|s| s.contains("<task-notification>"))
    })
    .await?;
    assert!(
        notes
            .iter()
            .any(|s| s.contains(&t.id) && s.contains("child answer"))
    );
    let done = task_status(&k, &sid, "completed").await?;
    assert_eq!(
        (done.id, done.session_id, done.attempt),
        (t.id, t.session_id, 1)
    );
    assert!(done.background);
    assert_eq!(done.result.as_deref(), Some("child answer"));
    until_idle(&k, &sid).await?;
    assert_eq!(seen(&requests), 4);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_flush_the_parent_s_model_rejects_keeps_the_notification() -> Test {
    let e = env()?;
    let (release, gate) = tokio::sync::oneshot::channel();
    let (url, bodies) = serve_gated(
        vec![agent_call(true), text("go on"), text("noted")],
        Some((is_child_request, text("child answer"), gate)),
    )
    .await?;
    let mut c = cfg(&e.data, &url);
    c.providers[0].auth = Auth::Key {
        env: "PLASMA_KERNEL_TEST_MISSING_KEY".into(),
        header: None,
    };
    let cred = e.data.join("cred");
    std::fs::create_dir_all(&cred)?;
    std::fs::write(cred.join("fake"), "k")?;
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    let t = task_status(&k, &sid, "running").await?;
    assert!(t.background);
    let wait = async {
        loop {
            if bodies.lock().map_err(|_| "poisoned")?.len() >= 3 {
                break Ok::<_, Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await??;
    std::fs::remove_file(cred.join("fake"))?;
    release.send(()).map_err(|()| "child disconnected")?;
    task_status(&k, &sid, "completed").await?;
    until(&mut rx, "error.occurred").await?;
    let synthetic = |evs: &[Event]| {
        evs.iter()
            .any(|e| e.kind == kind::PROMPT_QUEUED && e.data["synthetic"] == true)
    };
    assert!(!synthetic(&events(&k, &sid).await?));
    std::fs::write(cred.join("fake"), "k")?;
    let wait = async {
        loop {
            if synthetic(&events(&k, &sid).await?) {
                break Ok::<_, Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(90), wait).await??;
    until_idle(&k, &sid).await?;
    let user = user_texts(&k, &sid).await?;
    assert!(
        user.iter()
            .any(|s| s.contains(&t.id) && s.contains("child answer")),
        "{user:?}"
    );
    assert_eq!(
        events(&k, &sid)
            .await?
            .iter()
            .filter(|e| e.kind == kind::PROMPT_QUEUED && e.data["synthetic"] == true)
            .count(),
        1
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_slow_model_shell_detaches_and_can_still_be_cancelled() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "call_s",
            "shell",
            json!({"command": "echo started >> launches; sleep 300 & echo $! > pid.txt; wait"}),
        ),
        text("parent done"),
        text("noted"),
    ])
    .await?;
    let mut c = shell_cfg(&e, &url, Action::Allow)?;
    c.shell_grace = Duration::from_millis(500);
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let t = task_status(&k, &sid, "running").await?;
    assert!(t.background);
    assert!(tool_results(&k, &sid).await?[0].1.contains(&t.id));
    assert_eq!(
        std::fs::read_to_string(e.work.join("launches"))?,
        "started\n"
    );
    let pid = std::fs::read_to_string(e.work.join("pid.txt"))?;
    let pid = pid.trim();
    assert!(alive(pid));
    assert!(k.cancel_task(&t.id));
    task_status(&k, &sid, "cancelled").await?;
    eventually(Duration::from_secs(5), async || !alive(pid)).await?;
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_user_shell_returns_fast_output_and_detaches_slow_output() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("noted")]).await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    k.shell(&sid, "printf immediate").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert!(k.tasks(&sid).await?.is_empty());
    assert_eq!(
        tool_results(&k, &sid).await?[0].1,
        "immediate\nExit code: 0"
    );
    assert_eq!(tool_parts(&k, &sid).await?[0]["status"], "completed");

    k.shell(
        &sid,
        "echo before; while test ! -f release; do sleep 0.1; done; echo after; exit 3",
    )
    .await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let t = task_status(&k, &sid, "running").await?;
    assert!(t.background);
    assert!(tool_results(&k, &sid).await?[1].1.contains(&t.id));
    std::fs::write(e.work.join("release"), "")?;
    let done = task_status(&k, &sid, "failed").await?;
    assert_eq!(done.id, t.id);
    assert_eq!(done.error.as_deref(), Some("exit 3"));
    assert_eq!(
        std::fs::read_to_string(done.log.ok_or("no task log")?)?,
        "before\nafter\n"
    );
    let notes = wait_user(&k, &sid, |u| {
        u.iter().any(|s| s.contains("<task-notification>"))
    })
    .await?;
    assert!(
        notes
            .iter()
            .any(|s| s.contains(&t.id) && s.contains("after"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_user_shell_persists_failed_exits_and_signals() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("noted")]).await?;
    let (k, sid, _) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    k.shell(&sid, "echo failed >&2; exit 137").await?;
    k.shell(&sid, "echo boom; kill -9 $$").await?;

    let parts = tool_parts(&k, &sid).await?;
    assert_eq!(parts[0]["status"], "error");
    assert_eq!(parts[0]["exit"], 137);
    assert_eq!(parts[0]["metadata"]["signal"], Value::Null);
    assert_eq!(parts[0]["output"], "failed\nExit code: 137");
    assert_eq!(parts[1]["status"], "error");
    assert_eq!(parts[1]["exit"], Value::Null);
    assert_eq!(parts[1]["metadata"]["signal"], 9);
    assert_eq!(parts[1]["output"], "boom\nExit code: killed by SIGKILL");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_explicit_background_shell_always_leaves_a_task_and_log() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("noted")]).await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    k.user_shell(&sid, "printf background", true).await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let task = task_status(&k, &sid, "completed").await?;
    assert!(task.background);
    assert_eq!(
        std::fs::read_to_string(task.log.ok_or("no task log")?)?,
        "background"
    );

    k.user_shell(&sid, "while :; do sleep 1; done", true)
        .await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let running = task_status(&k, &sid, "running").await?;
    assert_ne!(running.id, task.id);
    assert!(!k.interrupt(&sid));
    assert!(k.cancel_task(&running.id));
    assert_eq!(task_status(&k, &sid, "cancelled").await?.id, running.id);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn explicit_background_shell_reports_log_setup_failure() -> Test {
    let e = env()?;
    let (k, sid, _) = open(&e, Config::new(Vec::new(), e.data.join("credentials"))).await?;
    std::fs::write(e.data.join("tasks"), "not a directory")?;

    let Err(err) = k.user_shell(&sid, "touch launched", true).await else {
        return Err("a background shell started without its log".into());
    };
    assert!(matches!(&err, Error::ShellStart(_)));
    assert!(err.to_string().contains("cannot create"));
    assert!(!e.work.join("launched").exists());
    assert!(k.tasks(&sid).await?.is_empty());
    let tools = tool_results(&k, &sid).await?;
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].0, "error");
    assert!(tools[0].1.contains("cannot create"));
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

fn warm_cfg(dir: &Path, url: &str) -> Config {
    let mut c = cfg(dir, url);
    c.providers[0].wire = Wire::Anthropic;
    c.cache = plasma_kernel::cache::Cache {
        warm: true,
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
    let (k, sid, mut rx) = open(&e, warm_cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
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

#[tokio::test]
async fn editing_a_stem_keeps_an_overdue_run() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("a")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "tidy", "schedule: * * * * *\n", 300)?;
    k.stem_set_model("tidy", "fake/m2#low")?;
    k.stem_set_enabled("tidy", false)?;
    k.stem_set_enabled("tidy", true)?;
    assert_eq!(k.stem_tick(now_ms()).await.len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn stem_runs_wait_for_the_agent_cap_and_still_run() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![hang(&["working"]), text("b")]).await?;
    let mut c = stem_cfg(&e, &url)?;
    c.max_agents = Some(1);
    let k = Kernel::open(&e.data, c)?;
    stem_file(&e, "aa", "schedule: * * * * *\n", 300)?;
    stem_file(&e, "bb", "schedule: * * * * *\n", 300)?;
    let now = now_ms();
    let fired = k.stem_tick(now).await;
    assert_eq!(fired.len(), 1, "{fired:?}");
    assert!(k.stem_tick(now).await.is_empty(), "the cap holds");
    assert!(k.interrupt(&fired[0].1));
    let mut next = Vec::new();
    for _ in 0..100 {
        next = k.stem_tick(now).await;
        if !next.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(next.len(), 1, "the waiting stem runs once a slot frees");
    assert_ne!(next[0].0, fired[0].0);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_model_the_server_cannot_resolve_is_refused_before_it_is_written() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("a")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "tidy", "description: t\n", 300)?;
    for bad in ["nope/x", "nocell"] {
        assert!(k.stem_set_model("tidy", bad).is_err(), "{bad}");
    }
    let src = std::fs::read_to_string(e.data.join("stems/tidy.md"))?;
    assert!(!src.contains("model:"), "{src}");
    k.stem_set_model("tidy", "fake/m2#low")?;
    assert_eq!(k.stems(now_ms())?[0].model.as_deref(), Some("fake/m2#low"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_scheduled_start_that_fails_is_recorded_once_instead_of_retried_silently() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("a")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    stem_file(&e, "badmodel", "schedule: * * * * *\nmodel: nope/x\n", 300)?;
    let now = now_ms();
    assert!(k.stem_tick(now).await.is_empty());
    assert!(k.stem_tick(now).await.is_empty());
    let r = k.stem_runs("badmodel", 5)?;
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].status, "skipped");
    assert!(
        r[0].reason.as_deref().is_some_and(|m| m.contains("nope")),
        "{:?}",
        r[0].reason
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_malformed_stem_can_still_be_deleted() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("a")]).await?;
    let k = Kernel::open(&e.data, stem_cfg(&e, &url)?)?;
    let p = e.data.join("stems/broken.md");
    std::fs::write(&p, "---\nschedule: nope\n---\nx\n")?;
    assert!(k.stems(now_ms())?[0].error.is_some());
    k.stem_remove("broken")?;
    assert!(!p.exists());
    assert!(k.stems(now_ms())?.is_empty());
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

const SHIP: &str =
    "---\ndescription: Ship it\nargument-hint: \"[version]\"\n---\nShip $0 from !`echo $0-branch`.";

fn allow_shell(c: &mut Config) -> Result<(), Box<dyn std::error::Error>> {
    c.rules.push(Rule::new("shell", "*", Action::Allow)?);
    Ok(())
}

fn requests(evs: &[Event]) -> usize {
    of(evs, kind::REQUEST_OPENED).len()
}

async fn failed_turn(
    k: &Kernel,
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
    name: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    k.command(sid, &format!("r-{name}"), name, "").await?;
    let done = until_in(rx, sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "failed");
    Ok(done.data["error"].as_str().unwrap_or_default().to_owned())
}

#[tokio::test]
async fn a_skill_command_shows_the_typed_text_then_expands_after_its_allowed_commands() -> Test {
    let e = env()?;
    write_skills(&e, &[("ship", SHIP)])?;
    let (url, bodies) = serve(vec![text("shipped")]).await?;
    let mut c = cfg(&e.data, &url);
    allow_shell(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    assert!(matches!(
        k.command(&sid, "r0", "nope", "").await,
        Err(Error::UnknownCommand(_))
    ));
    assert_eq!(
        k.command(&sid, "r1", "SHIP", " v1 ").await?,
        Admission::Started
    );
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;

    let msgs = k.reader().await?.messages(&sid)?.val;
    assert_eq!(
        texts(&msgs),
        [
            ("user".into(), "/SHIP v1".into()),
            ("user".into(), "Ship v1 from v1-branch.".into()),
            ("assistant".into(), "shipped".into()),
        ]
    );
    assert_eq!(
        msgs[1].data["metadata"],
        json!({ "source": "skill", "name": "ship" })
    );
    assert_eq!(msgs[1].data["synthetic"], true);
    let evs = events(&k, &sid).await?;
    let queued = of(&evs, kind::PROMPT_QUEUED);
    assert_eq!(
        queued[0].data["command"],
        json!({ "name": "ship", "args": "v1" })
    );
    assert_eq!(requests(&evs), 0, "an inline command never prompts");
    let body = bodies_of(&bodies)?.pop().ok_or("no request")?;
    assert!(
        body.to_string().contains("Ship v1 from v1-branch."),
        "{body}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_inline_command_nothing_allows_aborts_the_skill_without_asking() -> Test {
    let e = env()?;
    write_skills(&e, &[("ship", SHIP)])?;
    let (url, bodies) = serve(Vec::new()).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let err = failed_turn(&k, &mut rx, &sid, "ship").await?;
    assert!(
        err.starts_with("/ship: Shell command failed for pattern !`echo $0-branch`"),
        "{err}"
    );
    assert!(err.contains("never asks"), "{err}");
    assert_eq!(requests(&events(&k, &sid).await?), 0);
    assert!(bodies_of(&bodies)?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_deny_rule_aborts_the_skill_even_under_yolo() -> Test {
    let e = env()?;
    write_skills(&e, &[("ship", SHIP)])?;
    let (url, bodies) = serve(Vec::new()).await?;
    let mut c = cfg(&e.data, &url);
    c.rules.push(Rule::new("shell", "echo *", Action::Deny)?);
    c.rules.set_yolo(true);
    let (k, sid, mut rx) = open(&e, c).await?;
    let err = failed_turn(&k, &mut rx, &sid, "ship").await?;
    assert!(err.contains("a permission rule denies shell"), "{err}");
    assert!(bodies_of(&bodies)?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn yolo_runs_inline_commands_and_allowed_tools_pre_approve_them_for_the_turn() -> Test {
    let e = env()?;
    write_skills(
        &e,
        &[
            ("plain", "Out: !`echo yolo`."),
            (
                "scoped",
                "---\nallowed-tools: Bash(echo *)\n---\nOut: !`echo scoped`.",
            ),
            (
                "narrow",
                "---\nallowed-tools: Bash(printf *)\n---\nOut: !`echo narrow`.",
            ),
        ],
    )?;
    let (url, bodies) = serve(vec![text("a"), text("b")]).await?;
    let mut c = cfg(&e.data, &url);
    let (k, sid, mut rx) = open(&e, c.clone()).await?;
    assert!(
        failed_turn(&k, &mut rx, &sid, "plain")
            .await?
            .contains("never asks")
    );
    assert!(
        failed_turn(&k, &mut rx, &sid, "narrow")
            .await?
            .contains("never asks")
    );
    k.command(&sid, "r2", "scoped", "").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    k.shutdown().await;
    drop(k);

    c.rules.set_yolo(true);
    let (k, sid, mut rx) = open(&e, c).await?;
    k.command(&sid, "r3", "plain", "").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let b = bodies_of(&bodies)?;
    assert!(b[0].to_string().contains("Out: scoped."), "{}", b[0]);
    assert!(b[1].to_string().contains("Out: yolo."), "{}", b[1]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn allowed_tools_reach_the_models_calls_only_during_the_invoking_turn() -> Test {
    let e = env()?;
    write_skills(
        &e,
        &[("open-sh", "---\nallowed-tools: Bash(echo *)\n---\nGo.")],
    )?;
    let (url, bodies) = serve(vec![
        tool("c1", "shell", json!({ "command": "echo inside" })),
        text("done"),
        tool("c2", "shell", json!({ "command": "echo outside" })),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.command(&sid, "r1", "open-sh", "").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(requests(&events(&k, &sid).await?), 0);
    k.prompt(&sid, "r2", "again").await?;
    let req = opened(&mut rx).await?;
    assert_eq!(req["subject"], "echo outside");
    assert!(k.reply(&request_id(&req)?, Reply::Allow));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert!(tool_outputs(&bodies_of(&bodies)?[1])[0].contains("inside"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn exit_one_is_fine_for_grep_find_and_diff_but_not_for_other_commands() -> Test {
    let e = env()?;
    write_skills(
        &e,
        &[
            (
                "search",
                "Hits: [ !`printf 'a\\nb\\n' | grep zzz` ] [ !`diff /dev/null a.txt` ]",
            ),
            ("bad", "Out: !`false`."),
        ],
    )?;
    std::fs::write(e.work.join("a.txt"), "hi\n")?;
    let (url, bodies) = serve(vec![text("ok")]).await?;
    let mut c = cfg(&e.data, &url);
    c.rules.set_yolo(true);
    let (k, sid, mut rx) = open(&e, c).await?;
    k.command(&sid, "r1", "search", "").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let first = bodies_of(&bodies)?[0].to_string();
    assert!(first.contains("Hits: [  ] [ 0a1\\n> hi ]"), "{first}");
    let err = failed_turn(&k, &mut rx, &sid, "bad").await?;
    assert!(
        err.contains("Shell command failed for pattern !`false`"),
        "{err}"
    );
    assert!(err.contains("Exit code: 1"), "{err}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_skill_without_a_placeholder_gets_its_arguments_appended_and_a_bare_name_invokes_a_plugin_command()
-> Test {
    let e = env()?;
    write_skills(&e, &[("note", "Take a note.")])?;
    let plugin = e.work.join(".plasma/skills/kit/commands");
    std::fs::create_dir_all(&plugin)?;
    std::fs::write(e.work.join(".plasma/skills/kit/SKILL.md"), "Kit.")?;
    std::fs::write(
        plugin.join("go.md"),
        "Going: $ARGUMENTS in ${CLAUDE_PLUGIN_ROOT}.",
    )?;
    let (url, bodies) = serve(vec![text("a"), text("b")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.command(&sid, "r1", "note", "x y").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    k.command(&sid, "r2", "go", "fast").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let b = bodies_of(&bodies)?;
    assert!(
        b[0].to_string()
            .contains("Take a note.\\n\\nARGUMENTS: x y"),
        "{}",
        b[0]
    );
    let root = e.work.canonicalize()?.join(".plasma/skills/kit");
    assert!(
        b[1].to_string()
            .contains(&format!("Going: fast in {}.", root.display())),
        "{}",
        b[1]
    );
    let msgs = k.reader().await?.messages(&sid)?.val;
    let loaded: Vec<&Value> = msgs
        .iter()
        .filter(|m| m.data["synthetic"] == true)
        .map(|m| &m.data["metadata"]["name"])
        .collect();
    assert_eq!(loaded, ["note", "kit:go"]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_skill_only_the_model_may_load_is_not_a_command_and_a_user_only_one_is_not_listed() -> Test
{
    let e = env()?;
    write_skills(
        &e,
        &[
            (
                "agent-only",
                "---\nuser-invocable: false\ndescription: For the model\n---\nSecret steps.",
            ),
            (
                "user-only",
                "---\ndisable-model-invocation: true\ndescription: For you\n---\nNo.",
            ),
        ],
    )?;
    let (url, bodies) = serve(vec![
        tool("c1", "skill", json!({ "name": "agent-only" })),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    assert!(matches!(
        k.command(&sid, "r0", "agent-only", "").await,
        Err(Error::UnknownCommand(_))
    ));
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let b = bodies_of(&bodies)?;
    let d = skill_tool(&b[0]).ok_or("no skill tool")?;
    assert!(d.contains("\n- agent-only: For the model"), "{d}");
    assert!(!d.contains("user-only"), "{d}");
    assert_eq!(tool_outputs(&b[1]), ["Secret steps."]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_skill_added_while_the_server_runs_is_found_without_a_restart() -> Test {
    let e = env()?;
    write_skills(&e, &[("first", "One.")])?;
    let (url, bodies) = serve(vec![text("a"), text("b")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    assert!(matches!(
        k.command(&sid, "r0", "second", "").await,
        Err(Error::UnknownCommand(_))
    ));
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    write_skills(&e, &[("second", "---\ndescription: new one\n---\nTwo.")])?;
    k.command(&sid, "r2", "second", "").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let b = bodies_of(&bodies)?;
    assert!(b[1].to_string().contains("Two."), "{}", b[1]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn invoking_a_skill_again_with_the_same_content_adds_an_already_loaded_note() -> Test {
    let e = env()?;
    write_skills(&e, &[("note", "Take a note.")])?;
    let (url, _) = serve(vec![text("a"), text("b"), text("c")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    for (i, args) in ["", "", "other"].iter().enumerate() {
        k.command(&sid, &format!("r{i}"), "note", args).await?;
        until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    }
    let msgs = k.reader().await?.messages(&sid)?.val;
    let loaded: Vec<String> = texts(&msgs)
        .into_iter()
        .filter(|(r, t)| r == "user" && !t.starts_with('/'))
        .map(|(_, t)| t)
        .collect();
    let note =
        "(Skill note was already loaded earlier in this conversation with identical content.)";
    assert_eq!(
        loaded,
        [
            "Take a note.".to_owned(),
            format!("Take a note.\n\n{note}"),
            "Take a note.\n\nARGUMENTS: other".to_owned(),
        ]
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_plugins_agents_become_namespaced_agent_types_with_claude_tool_names() -> Test {
    let e = env()?;
    write_skills(&e, &[("kit", "Kit.")])?;
    let agents = e.work.join(".plasma/skills/kit/agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(
        agents.join("helper.md"),
        "---\nname: helper\ndescription: Helps\ntools: Read, Bash, Grep\nmodel: inherit\n---\nHelp.",
    )?;
    let (url, _) = serve(Vec::new()).await?;
    let (k, _, _) = open(&e, cfg(&e.data, &url)).await?;
    let defs = k.agent_defs(&e.work);
    let helper = defs
        .iter()
        .find(|d| d.name == "kit:helper")
        .ok_or("no kit:helper")?;
    assert_eq!(helper.description, "Helps");
    assert_eq!(helper.model, None);
    assert_eq!(
        helper.tools.as_deref(),
        Some(&["read".to_owned(), "shell".to_owned(), "grep".to_owned()][..])
    );
    assert_eq!(helper.prompt, "Help.");
    k.set_skill_settings(plasma_kernel::skills::Settings {
        enabled: false,
        model: false,
    });
    assert!(k.agent_defs(&e.work).iter().any(|d| d.name == "kit:helper"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_skills_model_and_effort_apply_to_its_turn_only() -> Test {
    let e = env()?;
    write_skills(
        &e,
        &[
            ("other", "---\nmodel: fake/m2\n---\nOn m2."),
            ("unknown", "---\nmodel: nowhere/x\n---\nStays."),
        ],
    )?;
    let (url, bodies) = serve(vec![text("a"), text("b"), text("c")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    for (i, name) in ["other", "unknown"].iter().enumerate() {
        k.command(&sid, &format!("r{i}"), name, "").await?;
        until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    }
    turn(&k, &mut rx, &sid, "r3", "plain").await?;
    let models: Vec<String> = bodies_of(&bodies)?
        .iter()
        .map(|b| b["model"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(models, ["m2", "m1", "m1"]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_during_expansion_fails_the_skill_once_rejects_its_input_and_never_reruns() -> Test
{
    let e = env()?;
    write_skills(&e, &[("slow", "Wait !`sleep 20`.")])?;
    let (url, _) = serve(Vec::new()).await?;
    let mut c = cfg(&e.data, &url);
    c.rules.set_yolo(true);
    let (k, sid, mut rx) = open(&e, c).await?;
    k.command(&sid, "r1", "slow", "x").await?;
    until(&mut rx, "skill.loading").await?;
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve(Vec::new()).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let evs = events(&k, &sid).await?;
    let failed = of(&evs, "skill.failed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].data["name"], "slow");
    assert_eq!(failed[0].data["reason"], "restart");
    assert_eq!(
        failed[0].data["turn_id"],
        of(&evs, "skill.loading")[0].data["turn_id"]
    );
    let done = of(&evs, kind::TURN_FINISHED);
    assert_eq!(done[0].data["reason"], "interrupted");
    assert_eq!(done[0].data["by"], "restart");
    let receipts: Vec<&str> = of(&evs, plasma_store::input::UPDATED)
        .iter()
        .filter_map(|r| r.data["state"].as_str())
        .collect();
    assert_eq!(receipts.last(), Some(&"rejected"), "{receipts:?}");
    assert!(
        bodies_of(&bodies)?.is_empty(),
        "the model must not see the raw command"
    );
    let receipt = k.input(&sid, "r1").await?.ok_or("no receipt")?;
    assert_eq!(receipt["state"], "rejected", "{receipt}");
    assert_eq!(receipt["reason"]["type"], "restart");
    let user: Vec<String> = texts(&k.reader().await?.messages(&sid)?.val)
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    assert_eq!(user, ["/slow x"]);
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve(vec![text("must not be asked")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let again = events(&k, &sid).await?;
    assert_eq!(
        of(&again, "skill.failed").len(),
        1,
        "failed once, not once per restart"
    );
    assert_eq!(of(&again, kind::TURN_STARTED).len(), 1, "no rerun");
    assert_eq!(of(&again, kind::TURN_FINISHED).len(), 1);
    assert!(
        bodies_of(&bodies)?.is_empty(),
        "a second restart sends nothing"
    );
    assert_eq!(
        k.input(&sid, "r1").await?.ok_or("no receipt")?["state"],
        "rejected"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_stored_command_without_args_still_expands_as_a_command() -> Test {
    let e = env()?;
    write_skills(&e, &[("note", "Note.")])?;
    let k = Kernel::open(&e.data, cfg(&e.data, "http://127.0.0.1:1/v1"))?;
    let sid = session(&k, &e).await?;
    k.shutdown().await;
    drop(k);
    let mut store = plasma_store::Store::open(&e.data)?;
    store.append(vec![plasma_store::NewEvent {
        id: "queued".into(),
        aggregate_id: sid.clone(),
        kind: kind::PROMPT_QUEUED.into(),
        version: 1,
        data: json!({ "request_id": "rq", "text": "/note", "command": { "name": "note" } }),
    }])?;
    drop(store);

    let (url, bodies) = serve(vec![text("noted")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let wait = async {
        loop {
            let t = texts(&k.reader().await?.messages(&sid)?.val);
            if t.last() == Some(&("assistant".into(), "noted".into())) {
                return Ok::<_, Error>(t);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let t = tokio::time::timeout(Duration::from_secs(10), wait).await??;
    let user: Vec<&str> = t
        .iter()
        .filter(|(r, _)| r == "user")
        .map(|(_, x)| x.as_str())
        .collect();
    assert_eq!(user, ["/note", "Note."]);
    assert_eq!(bodies_of(&bodies)?.len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_hook_can_deny_an_inline_command_and_sees_the_ones_that_run() -> Test {
    let e = env()?;
    write_skills(&e, &[("ship", "Out: !`echo hi`.")])?;
    let (url, bodies) = serve(vec![text("done")]).await?;
    let mut watch = Probe::new("*", Outcome::Noop);
    watch.delivery = Delivery::Notification;
    let seen = Arc::clone(&watch.seen);
    let mut c = with_hook(cfg(&e.data, &url), watch);
    c.rules.set_yolo(true);
    let (k, sid, mut rx) = open(&e, c).await?;
    k.command(&sid, "r1", "ship", "").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let waited = async {
        while !seen
            .lock()
            .is_ok_and(|s| s.iter().any(|m| m == "tool.finished"))
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), waited).await?;
    let methods = seen.lock().map_err(|_| "poisoned")?.clone();
    let at = |m: &str| methods.iter().position(|x| x == m);
    assert!(at("tool.started") < at("tool.finished"), "{methods:?}");
    assert!(bodies_of(&bodies)?[0].to_string().contains("Out: hi."));
    k.shutdown().await;
    drop(k);

    let e = env()?;
    write_skills(&e, &[("ship", "Out: !`echo hi`.")])?;
    let (url, bodies) = serve(Vec::new()).await?;
    let deny = Probe::new(
        "tool.requested",
        Outcome::Deny("no shell for skills".into()),
    );
    let mut c = with_hook(cfg(&e.data, &url), deny);
    c.rules.set_yolo(true);
    let (k, sid, mut rx) = open(&e, c).await?;
    let err = failed_turn(&k, &mut rx, &sid, "ship").await?;
    assert!(
        err.contains("Shell command failed for pattern !`echo hi`"),
        "{err}"
    );
    assert!(err.contains("no shell for skills"), "{err}");
    assert!(bodies_of(&bodies)?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_commands_of_a_used_skill_run_under_its_allowed_tools() -> Test {
    let e = env()?;
    write_skills(
        &e,
        &[
            ("outer", "---\nuses: [inner]\n---\nOuter."),
            (
                "inner",
                "---\nallowed-tools: Bash(echo *)\n---\nInner !`echo used`.",
            ),
        ],
    )?;
    let (url, bodies) = serve(vec![text("ok")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.command(&sid, "r1", "outer", "").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert!(bodies_of(&bodies)?[0].to_string().contains("Inner used."));
    assert_eq!(requests(&events(&k, &sid).await?), 0);
    k.shutdown().await;
    Ok(())
}

async fn child_with(
    k: &Kernel,
    e: &Env,
    agent: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let parent = session(k, e).await?;
    Ok(k.create(NewSession {
        parent_id: Some(parent),
        agent: Some(agent.into()),
        directory: e.work.display().to_string(),
        ..NewSession::default()
    })
    .await?)
}

#[tokio::test]
async fn a_plugin_agents_disallowed_tools_are_taken_away_and_a_missing_one_fails_closed() -> Test {
    let e = env()?;
    write_skills(&e, &[("kit", "Kit.")])?;
    let agents = e.work.join(".plasma/skills/kit/agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(
        agents.join("ro.md"),
        "---\nname: ro\ndescription: Reads\ndisallowedTools: Bash(rm -rf *, git push), Write(*.md), Edit\n---\nLook only.",
    )?;
    std::fs::write(
        agents.join("pick.md"),
        "---\nname: pick\ntools: Read, Bash\ndisallowedTools:\n  - Bash(rm *)\n---\nPick.",
    )?;
    let (url, bodies) = serve(vec![text("a"), text("b")]).await?;
    let (k, _, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let ro = child_with(&k, &e, "kit:ro").await?;
    turn(&k, &mut rx, &ro, "r1", "go").await?;
    let pick = child_with(&k, &e, "kit:pick").await?;
    turn(&k, &mut rx, &pick, "r2", "go").await?;
    let b = bodies_of(&bodies)?;
    let ro_tools = tool_names(&b[0]);
    assert!(ro_tools.contains(&"read".to_owned()), "{ro_tools:?}");
    for gone in ["shell", "write", "edit"] {
        assert!(
            !ro_tools.contains(&gone.to_owned()),
            "{gone} in {ro_tools:?}"
        );
    }
    let picked = tool_names(&b[1]);
    assert!(
        picked.contains(&"read".to_owned()) && !picked.contains(&"shell".to_owned()),
        "{picked:?}"
    );

    let gone = child_with(&k, &e, "kit:gone").await?;
    k.prompt(&gone, "r3", "go").await?;
    let done = until_in(&mut rx, &gone, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "failed");
    let err = done.data["error"].as_str().unwrap_or_default();
    assert!(err.contains("`kit:gone` is not defined"), "{err}");
    assert_eq!(done.data["retryable"], false);
    assert_eq!(
        bodies_of(&bodies)?.len(),
        2,
        "no request goes out without its limits"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_plugin_list_unreadable_just_now_makes_a_resumed_agent_retryable_not_failed_for_good()
-> Test {
    let e = env()?;
    let plugin = e.work.join("home/.claude/plugins/cache/m/kit/1.0");
    std::fs::create_dir_all(plugin.join("agents"))?;
    std::fs::create_dir_all(plugin.join(".claude-plugin"))?;
    std::fs::write(
        plugin.join(".claude-plugin/plugin.json"),
        "{\"name\":\"kit\"}",
    )?;
    std::fs::write(
        plugin.join("agents/ro.md"),
        "---\nname: ro\ndescription: Reads\ndisallowedTools: Bash(rm *)\n---\nLook only.",
    )?;
    let list = e.work.join("home/.claude/plugins/installed_plugins.json");
    let good = format!(
        "{{\"plugins\":{{\"kit@m\":[{{\"scope\":\"user\",\"installPath\":{plugin:?}}}]}}}}"
    );
    std::fs::write(&list, &good)?;
    let (url, bodies) = serve(vec![text("ok")]).await?;
    let (k, _, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let ro = child_with(&k, &e, "kit:ro").await?;

    std::fs::write(&list, "{")?;
    k.prompt(&ro, "r1", "go").await?;
    let done = until_in(&mut rx, &ro, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "failed");
    assert_eq!(done.data["retryable"], true);
    let err = done.data["error"].as_str().unwrap_or_default();
    assert!(err.contains("try again"), "{err}");
    assert!(bodies_of(&bodies)?.is_empty());

    std::fs::write(&list, &good)?;
    turn(&k, &mut rx, &ro, "r2", "go").await?;
    let b = bodies_of(&bodies)?;
    assert!(!tool_names(&b[0]).contains(&"shell".to_owned()));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_failed_skill_substitution_stops_later_commands_and_the_model() -> Test {
    let e = env()?;
    write_skills(
        &e,
        &[(
            "ship",
            "Ship !`printf '%s-%s' secret output; exit 3` then !`touch should-not-exist`.",
        )],
    )?;
    let (url, bodies) = serve(Vec::new()).await?;
    let mut config = cfg(&e.data, &url);
    config.rules = Rules::new(vec![Rule::new("shell", "*", Action::Allow)?]);
    let (k, sid, mut rx) = open(&e, config).await?;
    k.command(&sid, "failed-substitution", "ship", "").await?;
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "failed");
    let error = done.data["error"].as_str().unwrap_or_default();
    assert!(
        !error.contains("secret-output"),
        "the command's output reaches the public failure: {error}"
    );
    assert!(error.contains("Exit code: 3"), "{error}");
    assert!(
        events(&k, &sid)
            .await?
            .iter()
            .all(|e| !e.data.to_string().contains("secret-output"))
    );
    assert!(!e.work.join("should-not-exist").exists());
    assert!(bodies_of(&bodies)?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_queued_skill_command_survives_a_restart() -> Test {
    let e = env()?;
    write_skills(&e, &[("note", "Note $ARGUMENTS.")])?;
    let (url, _) = serve(vec![hang(&["par"])]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "first").await?;
    until(&mut rx, kind::PART_DELTA).await?;
    assert_eq!(
        k.command(&sid, "r2", "note", "x y").await?,
        Admission::Queued(1)
    );
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![text("resumed"), text("noted")]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let wait = async {
        loop {
            let t = texts(&k.reader().await?.messages(&sid)?.val);
            if t.last() == Some(&("assistant".into(), "noted".into())) {
                return Ok::<_, Error>(t);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let t = tokio::time::timeout(Duration::from_secs(10), wait).await??;
    let user: Vec<&str> = t
        .iter()
        .filter(|(r, _)| r == "user")
        .map(|(_, x)| x.as_str())
        .collect();
    assert_eq!(user, ["first", "/note x y", "Note x y."]);
    k.shutdown().await;
    Ok(())
}

fn skill_tool(body: &Value) -> Option<String> {
    body["tools"].as_array()?.iter().find_map(|t| {
        (t["function"]["name"] == "skill")
            .then(|| t["function"]["description"].as_str().map(str::to_owned))
            .flatten()
    })
}

#[tokio::test]
async fn the_model_loads_a_skill_by_name_with_the_listing_and_not_a_hidden_one() -> Test {
    let e = env()?;
    write_skills(
        &e,
        &[
            (
                "note",
                "---\ndescription: Take notes\nwhen_to_use: When asked to note.\n---\nNote $ARGUMENTS.",
            ),
            (
                "secret",
                "---\ndisable-model-invocation: true\n---\nHidden.",
            ),
        ],
    )?;
    let (url, bodies) = serve(vec![
        calls(&[
            (
                "call_1",
                "skill",
                json!({ "name": "note", "arguments": "x y" }),
            ),
            ("call_2", "skill", json!({ "name": "secret" })),
        ]),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let b = bodies_of(&bodies)?;
    let d = skill_tool(&b[0]).ok_or("no skill tool")?;
    assert!(
        d.ends_with("Skills:\n- note: Take notes When asked to note."),
        "{d}"
    );
    let outs = tool_outputs(&b[1]);
    assert_eq!(outs[0], "Note x y.");
    assert!(outs[1].contains("no skill named secret"), "{outs:?}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_listing_stays_within_one_percent_of_the_context_window() -> Test {
    let e = env()?;
    let many: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("skill-{i:02}"),
                format!("---\ndescription: {}\n---\nX", "word ".repeat(100)),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = many.iter().map(|(n, s)| (n.as_str(), s.as_str())).collect();
    write_skills(&e, &files)?;
    let (url, bodies) = serve(vec![text("a")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let d = skill_tool(&bodies_of(&bodies)?[0]).ok_or("no skill tool")?;
    let window = 200_000 / 25;
    assert!(d.len() <= window + 200, "{} chars", d.len());
    assert!(
        d.contains("\n- skill-00: word word"),
        "the first keeps its text"
    );
    assert!(d.ends_with("\n- skill-39"), "the last keeps only its name");
    assert_eq!(d.matches("\n- skill-").count(), 40);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_request_prefix_is_byte_identical_with_model_loading_off_and_with_no_skills() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), text("b"), text("c")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "one").await?;
    k.set_skill_settings(plasma_kernel::skills::Settings {
        enabled: false,
        model: false,
    });
    turn(&k, &mut rx, &sid, "r2", "two").await?;
    k.set_skill_settings(plasma_kernel::skills::Settings {
        enabled: true,
        model: true,
    });
    turn(&k, &mut rx, &sid, "r3", "three").await?;
    let b = bodies_of(&bodies)?;
    let prefix = |v: &Value| format!("{}{}", v["messages"][0], v["tools"]);
    assert_eq!(prefix(&b[0]), prefix(&b[1]));
    assert_eq!(prefix(&b[0]), prefix(&b[2]));
    assert!(b.iter().all(|r| skill_tool(r).is_none()));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_skill_the_model_may_load_adds_the_tool_and_nothing_else_to_the_prefix() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), text("b")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "one").await?;
    write_skills(&e, &[("note", "---\ndescription: Notes\n---\nNote.")])?;
    turn(&k, &mut rx, &sid, "r2", "two").await?;
    let b = bodies_of(&bodies)?;
    assert!(skill_tool(&b[0]).is_none());
    assert!(skill_tool(&b[1]).is_some());
    assert_eq!(b[0]["messages"][0], b[1]["messages"][0]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_resume_batch_dispatches_without_a_child_subscriber() -> Test {
    let e = env()?;
    let [first, second, busy] = {
        let k = Kernel::open(&e.data, cfg(&e.data, "http://127.0.0.1:1/v1"))?;
        let children = [
            session(&k, &e).await?,
            session(&k, &e).await?,
            session(&k, &e).await?,
        ];
        k.shutdown().await;
        children
    };
    let (url, bodies) = serve(vec![
        hang(&["working"]),
        tool(
            "resume",
            "session_resume",
            json!({
                "session_ids": [first, second, busy], "prompt": "Continue the attached work"
            }),
        ),
        text("one"),
        text("two"),
        text("three"),
    ])
    .await?;
    let mut config = cfg(&e.data, &url);
    config.rules = Rules::new(vec![Rule::new("session_resume", "*", Action::Allow)?]);
    let k = Kernel::open(&e.data, config)?;
    let parent = session(&k, &e).await?;
    k.prompt(&busy, "running", "Keep doing the original work")
        .await?;
    eventually(Duration::from_secs(10), async || {
        bodies.lock().map_or(0, |b| b.len()) == 1
    })
    .await?;
    k.prompt(&parent, "parent", "Resume all three sessions")
        .await?;
    let tasks = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let tasks = k.tasks(&parent).await?;
            if [first.as_str(), second.as_str()].into_iter().all(|sid| {
                tasks
                    .iter()
                    .any(|t| t.session_id == sid && t.status == "completed")
            }) && tasks
                .iter()
                .any(|t| t.session_id == busy && t.status == "running")
            {
                break Ok::<_, Error>(tasks);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    assert_eq!(tasks.len(), 3);
    assert!(
        tasks
            .iter()
            .all(|t| t.kind == "resumed" && t.updated > t.created)
    );
    let requests = bodies_of(&bodies)?;
    let continuations = requests
        .iter()
        .filter(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|m| m["role"] == "user" && m["content"] == "Continue the attached work")
            })
        })
        .count();
    assert_eq!(continuations, 2);
    assert_eq!(of(&events(&k, &busy).await?, kind::PROMPT_QUEUED).len(), 1);
    assert!(k.interrupt(&busy));
    let cancelled = task_status(&k, &parent, "cancelled").await?;
    assert_eq!(cancelled.session_id, busy);
    let settled = k.tasks(&parent).await?;
    for sid in [first.as_str(), second.as_str()] {
        assert!(
            settled
                .iter()
                .any(|task| task.session_id == sid && task.status == "completed"),
            "resumed sibling {sid} must remain completed"
        );
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn resume_follows_an_existing_turn_without_starting_another() -> Test {
    let e = env()?;
    let child = {
        let k = Kernel::open(&e.data, cfg(&e.data, "http://127.0.0.1:1/v1"))?;
        let child = session(&k, &e).await?;
        k.shutdown().await;
        child
    };
    let (url, bodies) = serve(vec![
        hang(&["working"]),
        tool("preview", "session_resume", json!({"session_ids": [child]})),
        tool(
            "resume",
            "session_resume",
            json!({"session_ids": [child, child], "prompt": "continue"}),
        ),
        text("parent done"),
    ])
    .await?;
    let mut config = cfg(&e.data, &url);
    config.rules = Rules::new(vec![Rule::new("session_resume", "*", Action::Allow)?]);
    let (k, parent, mut rx) = open(&e, config).await?;
    k.prompt(&child, "original", "keep working").await?;
    until_in(&mut rx, &child, kind::STEP_STARTED).await?;
    turn(&k, &mut rx, &parent, "parent", "resume it").await?;
    let task = task_status(&k, &parent, "running").await?;
    assert_eq!(task.kind, "resumed");
    assert_eq!(task.slug.as_deref(), Some("t"));
    k.set_title(&child, "renamed").await?;
    assert_eq!(
        k.reader()
            .await?
            .session(&child)?
            .val
            .ok_or("missing child")?
            .slug
            .as_deref(),
        Some("t")
    );
    assert_eq!(task.session_id, child);
    assert_eq!(task.call_id.as_deref(), Some("resume"));
    assert_eq!(k.tasks(&parent).await?.len(), 1);
    let before = events(&k, &child).await?;
    assert_eq!(of(&before, kind::PROMPT_QUEUED).len(), 1);
    assert!(k.interrupt(&child));
    task_status(&k, &parent, "cancelled").await?;
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 4);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn prompt_suggestion_replays_with_preferences_and_real_cross_session_prompts() -> Test {
    let (url, bodies) = serve(vec![
        text("Earlier reply"),
        text("null"),
        text("The replay now passes."),
        text(r#""Check the reconnect case next.""#),
    ])
    .await?;
    let e = env()?;
    let preferences = e.work.join("APPEND.md");
    std::fs::write(&preferences, "Use short concrete prompts.")?;
    let mut config = cfg(&e.data, &url);
    config.suggestion_preferences = Some(preferences);
    let (k, earlier, mut rx) = open(&e, config).await?;
    turn(&k, &mut rx, &earlier, "first", "Run only the focused test.").await?;
    // Wait for the first suggestion request (which replays `null`).
    eventually(Duration::from_secs(5), async || {
        bodies.lock().map_or(0, |b| b.len()) >= 2
    })
    .await?;
    let sid = session(&k, &e).await?;
    let finished = turn(&k, &mut rx, &sid, "second", "Implement replay.").await?;
    let Signal::Live {
        session_id, data, ..
    } = until(&mut rx, plasma_kernel::PROMPT_SUGGESTED).await?
    else {
        return Err("suggestion must be live only".into());
    };
    assert_eq!(session_id, sid);
    assert_eq!(data["turnID"], finished.data["turn_id"]);
    assert_eq!(data["text"], "Check the reconnect case next.");
    let requests = bodies.lock().map_err(|_| "requests poisoned")?;
    assert_eq!(requests.len(), 4);
    let request = &requests[3];
    assert!(request.get("tools").is_none());
    let input: Value = serde_json::from_str(
        request["messages"][1]["content"]
            .as_str()
            .ok_or("missing suggestion input")?,
    )?;
    assert_eq!(input["saved_preferences"], "Use short concrete prompts.");
    assert_eq!(
        input["previous_user_prompts"],
        json!(["Run only the focused test."])
    );
    assert_eq!(
        input["conversation"],
        json!([
            ["user", "Implement replay."],
            ["assistant", "The replay now passes."]
        ])
    );
    Ok(())
}

#[tokio::test]
async fn prompt_suggestion_emits_nothing_for_null_or_unusable_model_output() -> Test {
    let (url, bodies) = serve(vec![
        text("First reply"),
        text("null"),
        text("Second reply"),
        text(r#""/compact""#),
        text("Third reply"),
        text("Check the reconnect case next."),
        text("Fourth reply"),
        text(r#""""#),
    ])
    .await?;
    let e = env()?;
    let preferences = e.work.join("APPEND.md");
    std::fs::write(&preferences, "Use short concrete prompts.")?;
    let mut config = cfg(&e.data, &url);
    config.suggestion_preferences = Some(preferences);
    let (k, sid, mut rx) = open(&e, config).await?;
    for (n, rid) in ["a", "b", "c", "d"].into_iter().enumerate() {
        turn(&k, &mut rx, &sid, rid, "Do the next thing.").await?;
        eventually(Duration::from_secs(5), async || {
            bodies.lock().map_or(0, |b| b.len()) >= 2 * (n + 1)
        })
        .await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
        while let Ok(signal) = rx.try_recv() {
            if let Signal::Live { kind, .. } = signal {
                assert_ne!(kind, plasma_kernel::PROMPT_SUGGESTED, "request {rid}");
            }
        }
    }
    assert_eq!(bodies.lock().map_err(|_| "poisoned")?.len(), 8);
    k.shutdown().await;
    Ok(())
}

type Route = (&'static str, Box<dyn FnOnce(&[Value]) -> Script + Send>);

fn route(needle: &'static str, s: Script) -> Route {
    (needle, Box::new(move |_| s))
}

/// Serves by the last message of each request, which holds a route's needle:
/// the parent and the children of a run race, so replies cannot go in order.
async fn serve_routes(mut routes: Vec<Route>) -> std::io::Result<(String, Arc<Mutex<Vec<Value>>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    tokio::spawn(async move {
        loop {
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
                        break buf[end + 4..end + 4 + len].to_vec();
                    }
                }
                if n == 0 {
                    return;
                }
            };
            let Ok(req) = serde_json::from_slice::<Value>(&body) else {
                return;
            };
            let last = req["messages"]
                .as_array()
                .and_then(|m| m.last())
                .map(Value::to_string)
                .unwrap_or_default();
            let prior = {
                let Ok(mut b) = seen.lock() else {
                    return;
                };
                let prior = b.clone();
                b.push(req);
                prior
            };
            let s = match routes.iter().position(|(n, _)| last.contains(n)) {
                Some(i) => (routes.remove(i).1)(&prior),
                None => text("unrouted"),
            };
            if sock.write_all(s.head.as_bytes()).await.is_err() {
                return;
            }
            for c in s.chunks {
                if sock.write_all(c.as_bytes()).await.is_err() {
                    return;
                }
            }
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

const OPTED: &str = "multi-agent orchestration";
const NOTIFIED: &str = "task-notification";

fn allow_workflows(c: &mut Config) -> Result<(), Box<dyn std::error::Error>> {
    c.rules.push(Rule::new("workflow", "*", Action::Allow)?);
    Ok(())
}

fn flow(name: &str, body: &str) -> String {
    format!(
        "export const meta = {{ name: \"{name}\", description: \"adds\", phases: [{{ title: \"Add\", detail: \"adds two\" }}] }}\n{body}\n"
    )
}

/// The requests whose last message holds `needle`.
fn last_has(bodies: &[Value], needle: &str) -> Vec<Value> {
    bodies
        .iter()
        .filter(|b| {
            b["messages"]
                .as_array()
                .and_then(|m| m.last())
                .is_some_and(|m| m.to_string().contains(needle))
        })
        .cloned()
        .collect()
}

fn run_id_in(bodies: &[Value]) -> Result<String, Box<dyn std::error::Error>> {
    let all = bodies.iter().map(Value::to_string).collect::<String>();
    let at = all.rfind("wfr_").ok_or("no run id in any request")?;
    Ok(all[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect())
}

async fn turns_done(
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
    n: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    for _ in 0..n {
        until_in(rx, sid, kind::TURN_FINISHED).await?;
    }
    Ok(())
}

#[tokio::test]
async fn only_a_cascade_prompt_offers_the_workflow_tool_and_its_note() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("a"), text("b"), text("c")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    for (rid, prompt) in [
        ("r1", "plain request"),
        ("r2", "Please CASCADE this, thanks"),
        ("r3", "cascading effects and cascade_x"),
    ] {
        turn(&k, &mut rx, &sid, rid, prompt).await?;
    }
    let requests = bodies_of(&bodies)?;
    assert_eq!(requests.len(), 3);
    assert!(!requests[0].to_string().contains(OPTED));
    assert!(requests[1].to_string().contains(OPTED));
    for (i, opted) in [false, true, false].into_iter().enumerate() {
        let names = tool_names(&requests[i]);
        assert_eq!(names.iter().any(|n| n == "workflow"), opted, "request {i}");
        let skills = requests[i]["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["function"]["name"] == "skill")
            .map(Value::to_string)
            .collect::<String>();
        assert_eq!(skills.contains("- cascade"), opted, "request {i}");
    }
    let evs = events(&k, &sid).await?;
    let queued: Vec<bool> = of(&evs, kind::PROMPT_QUEUED)
        .iter()
        .map(|p| p.data["cascade"] == true)
        .collect();
    assert_eq!(queued, [false, true, false]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_workflow_tool_runs_an_inline_script_saves_it_and_notifies_the_parent() -> Test {
    let e = env()?;
    let script = flow("sum", "phase(\"Add\")\nreturn { sum: args.n + 1 }");
    let (url, bodies) = serve_routes(vec![
        route(
            OPTED,
            tool(
                "w1",
                "workflow",
                json!({"script": script, "args": {"n": 2}}),
            ),
        ),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade: add the numbers").await?;
    turns_done(&mut rx, &sid, 2).await?;
    let requests = bodies_of(&bodies)?;
    let launched = last_has(&requests, "run_id");
    let result = launched
        .first()
        .and_then(|b| b["messages"].as_array()?.last()?["content"].as_str())
        .ok_or("no tool result")?;
    let result: Value = serde_json::from_str(result)?;
    assert_eq!(result["name"], "sum");
    assert_eq!(result["phases"][0]["title"], "Add");
    assert_eq!(result["phases"][0]["detail"], "adds two");
    let path = PathBuf::from(result["script_path"].as_str().ok_or("no path")?);
    assert_eq!(
        path.parent(),
        Some(e.data.join("workflows").join(&sid).as_path())
    );
    assert_eq!(std::fs::read_to_string(&path)?, script);
    let note = last_has(&requests, NOTIFIED);
    assert_eq!(note.len(), 1);
    assert!(
        tool_names(&note[0]).iter().any(|n| n == "workflow"),
        "the notification turn keeps the opt-in"
    );
    let note = note[0].to_string();
    assert!(note.contains(r#"{\"sum\":3}"#), "{note}");
    assert!(note.contains(result["run_id"].as_str().ok_or("no run")?));
    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::WORKFLOW_LINKED).len(), 1);
    let queued: Vec<bool> = of(&evs, kind::PROMPT_QUEUED)
        .iter()
        .map(|p| p.data["cascade"] == true)
        .collect();
    assert_eq!(queued, [true, true], "the keyword prompt and the note");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_workflow_tool_asks_by_default_with_the_meta_in_the_subject() -> Test {
    let e = env()?;
    let (url, _) = serve_routes(vec![
        route(
            OPTED,
            tool("w1", "workflow", json!({"script": flow("sum", "return 1")})),
        ),
        route("denied", text("ok")),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "cascade").await?;
    let ask = opened(&mut rx).await?;
    assert_eq!(ask["type"], "permission");
    assert_eq!(ask["tool"], "workflow");
    let hash = plasma_workflow::digest(&flow("sum", "return 1"));
    assert_eq!(
        ask["subject"],
        format!("sum: adds (phases: Add) inline sha256:{}", &hash[..12])
    );
    assert!(k.reply(&request_id(&ask)?, Reply::Deny(Some("denied".into()))));
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let evs = events(&k, &sid).await?;
    assert!(of(&evs, kind::WORKFLOW_LINKED).is_empty());
    assert!(!e.data.join("workflows").exists());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn script_path_runs_an_edited_script_again() -> Test {
    let e = env()?;
    let file = e.work.join("flow.js");
    std::fs::write(&file, flow("sum", "return { v: 1 }"))?;
    let call = || tool("w", "workflow", json!({"script_path": "flow.js"}));
    let (url, bodies) = serve_routes(vec![
        route(OPTED, call()),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
        route(OPTED, call()),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade one").await?;
    turns_done(&mut rx, &sid, 2).await?;
    std::fs::write(&file, flow("sum", "return { v: 2 }"))?;
    k.prompt(&sid, "r2", "cascade two").await?;
    turns_done(&mut rx, &sid, 2).await?;
    let notes = last_has(&bodies_of(&bodies)?, NOTIFIED);
    assert_eq!(notes.len(), 2);
    assert!(notes[0].to_string().contains(r#"{\"v\":1}"#));
    assert!(notes[1].to_string().contains(r#"{\"v\":2}"#));
    assert!(!e.data.join("workflows").exists());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn name_runs_a_saved_definition() -> Test {
    let e = env()?;
    let dir = e.work.join(".plasma/workflows");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("saved.js"),
        flow("saved-flow", "return { got: args }"),
    )?;
    let (url, bodies) = serve_routes(vec![
        route(
            OPTED,
            tool(
                "w",
                "workflow",
                json!({"name": "saved-flow", "args": ["x"]}),
            ),
        ),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade").await?;
    turns_done(&mut rx, &sid, 2).await?;
    let notes = last_has(&bodies_of(&bodies)?, NOTIFIED);
    assert!(notes[0].to_string().contains(r#"{\"got\":[\"x\"]}"#));
    let q = of(&events(&k, &sid).await?, kind::PROMPT_QUEUED)
        .into_iter()
        .find(|e| e.data["metadata"]["source"] == "task")
        .ok_or("no notification")?
        .data
        .clone();
    assert_eq!(
        q["description"],
        "cascade \u{b7} saved-flow finished \u{b7} 0/0 agents \u{b7} $0.00"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn resume_from_replays_finished_agents_from_the_journal() -> Test {
    let e = env()?;
    let file = e.work.join("flow.js");
    let body = "const a = await agent(\"first job\", { label: \"a\" })\nconst b = await agent(\"second job \" + args.n, { label: \"b\" })\nreturn { a, b }";
    std::fs::write(&file, flow("jobs", body))?;
    let second: Route = (
        OPTED,
        Box::new(|prior| {
            let id = run_id_in(prior).unwrap_or_default();
            tool(
                "w2",
                "workflow",
                json!({"script_path": "flow.js", "args": {"n": 2}, "resume_from": id}),
            )
        }),
    );
    let (url, bodies) = serve_routes(vec![
        route(
            OPTED,
            tool(
                "w1",
                "workflow",
                json!({"script_path": "flow.js", "args": {"n": 1}}),
            ),
        ),
        route("first job", text("A1")),
        route("second job 1", text("B1")),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
        second,
        route("second job 2", text("B2")),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade one").await?;
    turns_done(&mut rx, &sid, 2).await?;
    k.prompt(&sid, "r2", "cascade two").await?;
    turns_done(&mut rx, &sid, 2).await?;
    let requests = bodies_of(&bodies)?;
    assert_eq!(
        last_has(&requests, "first job").len(),
        1,
        "replayed, not run"
    );
    assert_eq!(last_has(&requests, "second job 2").len(), 1);
    let notes = last_has(&requests, NOTIFIED);
    assert_eq!(notes.len(), 2);
    assert!(
        notes[0]
            .to_string()
            .contains(r#"{\"a\":\"A1\",\"b\":\"B1\"}"#)
    );
    assert!(
        notes[1]
            .to_string()
            .contains(r#"{\"a\":\"A1\",\"b\":\"B2\"}"#)
    );
    let runs = k.workflows(&sid).await?;
    assert_eq!(runs.len(), 2);
    let second = runs
        .iter()
        .find(|d| d.run.args == Some(json!({"n": 2})))
        .ok_or("no second run")?;
    for title in ["a", "b"] {
        assert!(
            second
                .steps
                .iter()
                .any(|s| s.kind == plasma_workflow::StepKind::Task
                    && s.title == title
                    && s.state == plasma_workflow::StepState::Completed)
        );
    }
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_workflow_tool_rejects_bad_meta_and_bad_arguments() -> Test {
    let e = env()?;
    let (url, bodies) = serve_routes(vec![
        route(
            OPTED,
            calls(&[
                ("a", "workflow", json!({"script": "return 1"})),
                ("b", "workflow", json!({})),
                (
                    "c",
                    "workflow",
                    json!({"script": flow("x", "return 1"), "name": "ultra"}),
                ),
                (
                    "d",
                    "workflow",
                    json!({"script": flow("x", "return 1"), "resume_from": "wfr_nope"}),
                ),
                ("e", "workflow", json!({"name": "missing"})),
                (
                    "f",
                    "workflow",
                    json!({"script": "export const meta = { description: \"d\" }\nreturn 1"}),
                ),
            ]),
        ),
        route("needs string", text("done")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "cascade").await?;
    let requests = bodies_of(&bodies)?;
    let last = last_has(&requests, "needs string");
    assert_eq!(last.len(), 1);
    let all = last[0]["messages"].to_string();
    for want in [
        "must be the FIRST statement",
        "exactly one of script, script_path or name",
        "no run wfr_nope in this session",
        "no workflow named missing",
        "needs string `name`",
    ] {
        assert!(all.contains(want), "{want}: {all}");
    }
    let evs = events(&k, &sid).await?;
    assert!(of(&evs, kind::WORKFLOW_LINKED).is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_run_that_fails_on_its_args_notifies_the_error() -> Test {
    let e = env()?;
    let (url, bodies) = serve_routes(vec![
        route(OPTED, tool("w", "workflow", json!({"name": "ultra"}))),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade").await?;
    turns_done(&mut rx, &sid, 2).await?;
    let note = last_has(&bodies_of(&bodies)?, NOTIFIED)[0].to_string();
    assert!(note.contains("failed"), "{note}");
    assert!(
        note.contains("Start the ultra workflow with a task"),
        "{note}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_cascade_skill_loads_on_an_opted_in_turn_only() -> Test {
    let e = env()?;
    let (url, bodies) = serve_routes(vec![
        route(OPTED, tool("s", "skill", json!({"name": "cascade"}))),
        route("pipeline", text("read")),
        route("ordinary", tool("s2", "skill", json!({"name": "cascade"}))),
        route("unknown tool: skill", text("refused")),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "cascade").await?;
    turn(&k, &mut rx, &sid, "r2", "ordinary").await?;
    let requests = bodies_of(&bodies)?;
    let read = last_has(&requests, "pipeline");
    assert_eq!(
        read.len(),
        1,
        "{:?}",
        requests
            .iter()
            .map(|r| r["messages"].as_array().and_then(|m| m.last()).cloned())
            .collect::<Vec<_>>()
    );
    let text = read[0]["messages"].to_string();
    assert!(
        text.contains("agent(prompt, opts?)") && text.contains("isolation"),
        "{text}"
    );
    assert_eq!(last_has(&requests, "unknown tool: skill").len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_background_agent_fails_when_its_turn_cannot_open_a_reader() -> Test {
    let e = env()?;
    // The parent's follow-up and the child race for replies, so both hang
    // until the idle timeout fails their steps.
    let (url, _) = serve(vec![agent_call(true), hang(&[]), hang(&[])]).await?;
    let mut c = cfg(&e.data, &url);
    c.idle = Duration::from_millis(500);
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "delegate").await?;
    let t = task_status(&k, &sid, "running").await?;
    // New readers fail, as when the process is out of descriptors; the
    // writer keeps its open handle.
    let db = e.data.join("kernel.db");
    let away = e.data.join("kernel.db.away");
    std::fs::rename(&db, &away)?;
    std::fs::create_dir(&db)?;
    let end = until_in(&mut rx, &t.session_id, kind::TURN_FINISHED).await;
    std::fs::remove_dir(&db)?;
    std::fs::rename(&away, &db)?;
    assert_eq!(end?.data["reason"], "failed");
    assert_eq!(task_status(&k, &sid, "failed").await?.id, t.id);
    k.shutdown().await;
    Ok(())
}

/// Makes the store refuse the first message of a turn, so the turn fails
/// before `turn.started`. `scope` is a further condition on the new row.
fn corrupt_on_prompt(scope: &str) -> String {
    format!(
        "CREATE TRIGGER corrupt_session BEFORE INSERT ON events
         WHEN NEW.type = 'message.created' AND json_extract(NEW.data, '$.role') = 'user' {scope}
         BEGIN
             SELECT RAISE(ABORT, 'disk I/O error');
         END;"
    )
}

/// Makes the store refuse the end of a turn, as a failing disk does.
fn refuse_end(scope: &str) -> String {
    format!(
        "CREATE TRIGGER refuse_end BEFORE INSERT ON events
         WHEN NEW.type = 'turn.finished' {scope}
         BEGIN
             SELECT RAISE(ABORT, 'disk I/O error');
         END;"
    )
}

const CHILDREN: &str =
    "AND (SELECT parent_id FROM sessions WHERE id = NEW.aggregate_id) IS NOT NULL";

fn store_sql(e: &Env, sql: &str) -> Result<rusqlite::Connection, Box<dyn std::error::Error>> {
    let db = rusqlite::Connection::open(e.data.join("kernel.db"))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(sql)?;
    Ok(db)
}

async fn turns_of(k: &Kernel, sid: &str) -> Result<Vec<Event>, Error> {
    Ok(k.reader()
        .await?
        .aggregate_of(sid, &[kind::TURN_STARTED, kind::TURN_FINISHED])?)
}

async fn status_of(k: &Kernel, sid: &str) -> Result<String, Box<dyn std::error::Error>> {
    Ok(k.reader()
        .await?
        .session(sid)?
        .val
        .ok_or("no session")?
        .status)
}

#[tokio::test]
async fn a_turn_that_cannot_start_ends_failed_and_settles_its_receipt() -> Test {
    let e = env()?;
    let (url, _) = serve(Vec::new()).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let _db = store_sql(&e, &corrupt_on_prompt(""))?;
    let end = turn(&k, &mut rx, &sid, "r1", "hi").await?;
    assert_eq!(end.data["reason"], "failed");
    assert_eq!(end.data["retryable"], false);
    assert!(end.data["error"].as_str().is_some_and(|m| !m.is_empty()));
    let turns = turns_of(&k, &sid).await?;
    assert_eq!(
        turns.iter().map(|t| t.kind.as_str()).collect::<Vec<_>>(),
        [kind::TURN_STARTED, kind::TURN_FINISHED]
    );
    assert_eq!(turns[0].data["turn_id"], end.data["turn_id"]);
    assert_eq!(turns[0].data["request_id"], "r1");
    let receipt = k.input(&sid, "r1").await?.ok_or("no receipt")?;
    assert_eq!(receipt["state"], "rejected");
    assert_eq!(receipt["turnID"], end.data["turn_id"]);
    assert_eq!(receipt["reason"]["type"], "turnFailed");
    assert_eq!(status_of(&k, &sid).await?, "idle");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_agent_whose_turn_cannot_start_fails_its_task_and_the_parent_call() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![agent_call(false), text("parent done")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let _db = store_sql(&e, &corrupt_on_prompt(CHILDREN))?;
    let end = turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    assert_eq!(end.data["reason"], "stop");

    let tasks = k.tasks(&sid).await?;
    assert_eq!(tasks.len(), 1);
    let t = &tasks[0];
    assert_eq!(t.status, "failed");
    assert!(t.error.as_deref().is_some_and(|m| !m.is_empty()));
    assert!(t.result.is_none() && t.completed.is_some());
    let tool = tool_data(&k, &sid).await?;
    assert_eq!(tool["status"], "error");
    assert_eq!(tool["output"].as_str(), t.error.as_deref());

    let turns = turns_of(&k, &t.session_id).await?;
    assert_eq!(
        turns.iter().map(|t| t.kind.as_str()).collect::<Vec<_>>(),
        [kind::TURN_STARTED, kind::TURN_FINISHED]
    );
    assert_eq!(turns[1].data["reason"], "failed");
    assert_eq!(turns[1].data["error"].as_str(), t.error.as_deref());
    let receipt = k
        .input(&t.session_id, &format!("task:{}:1", t.id))
        .await?
        .ok_or("no receipt")?;
    assert_eq!(receipt["state"], "rejected");
    assert_eq!(status_of(&k, &t.session_id).await?, "idle");
    assert_eq!(status_of(&k, &sid).await?, "idle");
    assert!(k.tasks(&sid).await?.iter().all(plasma_kernel::Task::done));
    k.shutdown().await;
    Ok(())
}

fn lift_when(
    db: rusqlite::Connection,
    seen: &'static str,
    trigger: &'static str,
) -> std::thread::JoinHandle<rusqlite::Result<()>> {
    std::thread::spawn(move || {
        while db.query_row(seen, [], |r| r.get::<_, i64>(0))? == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        db.execute_batch(&format!("DROP TRIGGER {trigger}"))
    })
}

const CHILD_PROMPTED: &str = "SELECT count(*) FROM events WHERE type = 'prompt.queued'
    AND aggregate_id IN (SELECT id FROM sessions WHERE parent_id IS NOT NULL)";

#[tokio::test]
async fn the_end_of_a_failed_turn_is_retried_until_the_store_takes_it() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![agent_call(false), text("parent done")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let db = store_sql(
        &e,
        &format!("{} {}", corrupt_on_prompt(CHILDREN), refuse_end(CHILDREN)),
    )?;
    let lift = lift_when(db, CHILD_PROMPTED, "refuse_end");
    turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    lift.join().map_err(|_| "lift panicked")??;

    let t = task_status(&k, &sid, "failed").await?;
    let turns = turns_of(&k, &t.session_id).await?;
    assert_eq!(turns.len(), 2, "{turns:?}");
    let queued = k
        .reader()
        .await?
        .aggregate_of(&t.session_id, &[kind::PROMPT_QUEUED])?;
    assert!(turns[1].created - queued[0].created >= 150);
    assert_eq!(turns[1].data["reason"], "failed");
    assert_eq!(status_of(&k, &t.session_id).await?, "idle");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_turn_keeps_its_outcome_when_the_store_takes_its_end_late() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![text("all done")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let db = store_sql(&e, &refuse_end(""))?;
    let lift = lift_when(
        db,
        "SELECT count(*) FROM events WHERE type = 'step.finished'",
        "refuse_end",
    );
    let end = turn(&k, &mut rx, &sid, "r1", "hi").await?;
    lift.join().map_err(|_| "lift panicked")??;

    assert_eq!(end.data["reason"], "stop");
    assert!(end.data.get("error").is_none());
    let evs = events(&k, &sid).await?;
    assert_eq!(of(&evs, kind::TURN_FINISHED).len(), 1);
    let step = of(&evs, kind::STEP_FINISHED);
    assert!(end.created - step[0].created >= 150);
    assert_eq!(
        k.input(&sid, "r1").await?.ok_or("no receipt")?["state"],
        "consumed"
    );
    assert_eq!(status_of(&k, &sid).await?, "idle");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_task_settles_even_when_the_store_never_takes_its_turn_end() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![agent_call(false), text("parent done")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let _db = store_sql(
        &e,
        &format!("{} {}", corrupt_on_prompt(CHILDREN), refuse_end(CHILDREN)),
    )?;
    let end = turn(&k, &mut rx, &sid, "r1", "delegate").await?;
    assert_eq!(end.data["reason"], "stop");

    let t = task_status(&k, &sid, "failed").await?;
    assert!(
        t.error
            .as_deref()
            .is_some_and(|m| m.contains("could not be recorded")),
        "{:?}",
        t.error
    );
    assert_eq!(tool_data(&k, &sid).await?["status"], "error");
    assert!(turns_of(&k, &t.session_id).await?.is_empty());
    assert!(k.tasks(&sid).await?.iter().all(plasma_kernel::Task::done));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_resumed_task_settles_when_the_store_never_takes_its_turn_end() -> Test {
    let e = env()?;
    let child = {
        let k = Kernel::open(&e.data, cfg(&e.data, "http://127.0.0.1:1/v1"))?;
        let child = session(&k, &e).await?;
        k.shutdown().await;
        child
    };
    let (url, _) = serve(vec![
        tool(
            "resume",
            "session_resume",
            json!({"session_ids": [child], "prompt": "continue"}),
        ),
        text("parent done"),
    ])
    .await?;
    let mut config = cfg(&e.data, &url);
    config.rules = Rules::new(vec![Rule::new("session_resume", "*", Action::Allow)?]);
    let (k, parent, mut rx) = open(&e, config).await?;
    let only = format!("AND NEW.aggregate_id = '{child}'");
    let _db = store_sql(
        &e,
        &format!("{} {}", corrupt_on_prompt(&only), refuse_end(&only)),
    )?;
    turn(&k, &mut rx, &parent, "parent", "resume it").await?;

    let t = task_status(&k, &parent, "failed").await?;
    assert_eq!(t.kind, "resumed");
    assert!(
        t.error
            .as_deref()
            .is_some_and(|m| m.contains("could not be recorded")),
        "{:?}",
        t.error
    );
    assert!(turns_of(&k, &child).await?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_prompt_rejected_before_its_turn_started_is_not_replayed_after_a_restart() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("replayed"), text("answer")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let db = store_sql(&e, "")?;
    db.execute_batch(&corrupt_on_prompt(""))?;
    turn(&k, &mut rx, &sid, "r1", "lost").await?;
    let receipt = k.input(&sid, "r1").await?.ok_or("no receipt")?;
    assert_eq!(receipt["state"], "rejected");
    k.shutdown().await;
    drop(k);
    db.execute_batch("DROP TRIGGER corrupt_session")?;

    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    k.prompt(&sid, "r2", "again").await?;
    let settled = async {
        loop {
            let receipt = k.input(&sid, "r2").await?.ok_or("no receipt")?;
            let turns = turns_of(&k, &sid).await?;
            let started = of(&turns, kind::TURN_STARTED).len();
            if receipt["state"] == "consumed" && started == of(&turns, kind::TURN_FINISHED).len() {
                return Ok::<_, Box<dyn std::error::Error>>(started);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let started = tokio::time::timeout(Duration::from_secs(10), settled).await??;
    let seen = bodies_of(&bodies)?;
    assert_eq!(
        (started, seen.len()),
        (2, 1),
        "the rejected prompt ran again"
    );
    assert!(last_user(&seen[0]).contains("again"));
    k.shutdown().await;
    Ok(())
}

#[test]
fn a_stored_task_of_the_build_agent_has_no_agent_type() -> Test {
    let old = |agent: Value| {
        serde_json::from_value::<plasma_kernel::Task>(json!({
            "id": "t", "parent_id": "p", "session_id": "s", "agent": agent, "removed": 1,
            "title": "t", "prompt": "p", "model": null, "background": false,
            "status": "completed", "attempt": 1, "result": null, "error": null,
            "created": 0, "updated": 0, "started": null, "completed": null,
        }))
    };
    assert_eq!(old(json!("build"))?.agent, None);
    assert_eq!(old(json!(null))?.agent, None);
    assert_eq!(old(json!("reviewer"))?.agent.as_deref(), Some("reviewer"));
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn repo(e: &Env) -> Result<(), Box<dyn std::error::Error>> {
    git(&e.work, &["init", "-q"])?;
    std::fs::write(e.work.join("f.txt"), "base\n")?;
    git(&e.work, &["add", "."])?;
    git(&e.work, &["commit", "-q", "-m", "base"])?;
    Ok(())
}

fn isolated(opts: &str) -> Result<plasma_workflow::Def, String> {
    Ok(plasma_workflow::Def {
        source: plasma_workflow::Source::Dynamic,
        path: None,
        script: plasma_workflow::parse(&format!(
            "export const meta = {{ name: 'iso', description: 'Isolated agent' }};\n\
             return await agent('Change a file', {opts});"
        ))?,
    })
}

fn write_change(last: &str) -> Vec<Script> {
    vec![
        tool(
            "call_w",
            "write",
            json!({"path": "change.txt", "content": "new\n"}),
        ),
        text(last),
    ]
}

fn yolo(e: &Env, url: &str) -> Config {
    let mut c = cfg(&e.data, url);
    c.rules.set_yolo(true);
    c
}

#[tokio::test]
async fn a_worktree_agent_that_changes_a_file_keeps_its_worktree_and_branch() -> Test {
    let e = env()?;
    repo(&e)?;
    let (url, _) = serve(write_change("changed")).await?;
    let (k, sid, _rx) = open(&e, yolo(&e, &url)).await?;
    let run = k
        .start_workflow(&sid, isolated(r#"{ isolation: "worktree" }"#)?, None)
        .await?;
    completions(&k, &run.run.id, 1).await?;
    let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
    assert_eq!(detail.run.status, plasma_workflow::Status::Completed);
    let wts = e.data.join("worktrees").join(&run.run.id);
    let kept: Vec<_> = std::fs::read_dir(&wts)?.collect::<Result<_, _>>()?;
    assert_eq!(kept.len(), 1);
    let path = kept[0].path();
    let branch = format!(
        "plasma-{}-{}",
        run.run.id,
        kept[0].file_name().to_string_lossy()
    );
    assert_eq!(std::fs::read_to_string(path.join("change.txt"))?, "new\n");
    assert!(!e.work.join("change.txt").exists());
    let listed = git(
        &e.work,
        &["branch", "--list", "--format=%(refname:short)", &branch],
    )?;
    assert_eq!(listed, branch);
    let result = detail.run.result.ok_or("no result")?;
    assert_eq!(
        result,
        json!(format!(
            "changed\n\nWorktree: {} (branch {branch})",
            path.display()
        ))
    );
    let tasks = k.tasks(&sid).await?;
    let child = k.reader().await?.session(&tasks[0].session_id)?.val;
    assert_eq!(
        Path::new(&child.ok_or("no child")?.directory),
        path.as_path()
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_worktree_schema_result_carries_the_worktree_beside_it() -> Test {
    let e = env()?;
    repo(&e)?;
    let (url, _) = serve(write_change(r#"{"ok": true}"#)).await?;
    let (k, sid, _rx) = open(&e, yolo(&e, &url)).await?;
    let run = k
        .start_workflow(
            &sid,
            isolated(r#"{ isolation: "worktree", schema: { type: "object", properties: { ok: { type: "boolean" } } } }"#)?,
            None,
        )
        .await?;
    completions(&k, &run.run.id, 1).await?;
    let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
    let result = detail.run.result.ok_or("no result")?;
    assert_eq!(result["ok"], true);
    let path = result["worktree"]["path"].as_str().ok_or("no path")?;
    assert!(Path::new(path).join("change.txt").exists());
    assert!(
        result["worktree"]["branch"]
            .as_str()
            .is_some_and(|b| b.starts_with("plasma-"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_worktree_agent_that_changes_nothing_leaves_no_worktree_or_branch() -> Test {
    let e = env()?;
    repo(&e)?;
    let (url, _) = serve(vec![text("nothing to do")]).await?;
    let (k, sid, _rx) = open(&e, yolo(&e, &url)).await?;
    let run = k
        .start_workflow(&sid, isolated(r#"{ isolation: "worktree" }"#)?, None)
        .await?;
    completions(&k, &run.run.id, 1).await?;
    let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
    assert_eq!(detail.run.result, Some(json!("nothing to do")));
    assert!(!e.data.join("worktrees").join(&run.run.id).exists());
    assert_eq!(git(&e.work, &["branch", "--list", "plasma-*"])?, "");
    assert_eq!(git(&e.work, &["worktree", "list"])?.lines().count(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn replaying_a_worktree_run_reuses_the_journal_and_creates_no_second_worktree() -> Test {
    let e = env()?;
    repo(&e)?;
    let (url, bodies) = serve(write_change("changed")).await?;
    let (k, sid, _rx) = open(&e, yolo(&e, &url)).await?;
    let run = k
        .start_workflow(&sid, isolated(r#"{ isolation: "worktree" }"#)?, None)
        .await?;
    let id = run.run.id;
    completions(&k, &id, 1).await?;
    let first = k.workflow(&id).await?.ok_or("missing run")?.run.result;
    assert!(k.continue_workflow(&id).await?);
    completions(&k, &id, 2).await?;
    let again = k.workflow(&id).await?.ok_or("missing run")?.run.result;
    assert_eq!(first, again);
    assert_eq!(bodies_of(&bodies)?.len(), 2);
    assert_eq!(
        std::fs::read_dir(e.data.join("worktrees").join(&id))?.count(),
        1
    );
    assert_eq!(
        git(&e.work, &["branch", "--list", "plasma-*"])?
            .lines()
            .count(),
        1
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_worktree_agent_outside_a_git_repository_fails_with_a_clear_error() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("unexpected")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let run = k
        .start_workflow(&sid, isolated(r#"{ isolation: "worktree" }"#)?, None)
        .await?;
    until_in(&mut rx, &run.run.id, plasma_workflow::kind::FAILED).await?;
    let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
    assert!(
        detail
            .run
            .error
            .as_deref()
            .is_some_and(|m| m.contains("needs a git repository")),
        "{detail:?}"
    );
    assert!(bodies_of(&bodies)?.is_empty());
    assert!(!e.data.join("worktrees").exists());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn other_isolation_values_stay_rejected() -> Test {
    let e = env()?;
    repo(&e)?;
    let (url, _) = serve(vec![text("unexpected")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let run = k
        .start_workflow(&sid, isolated(r#"{ isolation: "remote" }"#)?, None)
        .await?;
    until_in(&mut rx, &run.run.id, plasma_workflow::kind::FAILED).await?;
    let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
    assert!(
        detail
            .run
            .error
            .as_deref()
            .is_some_and(|m| m.contains("`remote` is unsupported")),
        "{detail:?}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn deleting_the_session_removes_worktrees_but_keeps_the_branches_holding_work() -> Test {
    let e = env()?;
    repo(&e)?;
    let (url, _) = serve(write_change("changed")).await?;
    let (k, sid, _rx) = open(&e, yolo(&e, &url)).await?;
    let run = k
        .start_workflow(&sid, isolated(r#"{ isolation: "worktree" }"#)?, None)
        .await?;
    completions(&k, &run.run.id, 1).await?;
    let wts = e.data.join("worktrees").join(&run.run.id);
    assert!(wts.exists());
    assert_eq!(
        git(&e.work, &["branch", "--list", "plasma-*"])?
            .lines()
            .count(),
        1
    );
    k.delete(&sid).await?;
    assert!(!wts.exists());
    let branch = git(
        &e.work,
        &["branch", "--list", "--format=%(refname:short)", "plasma-*"],
    )?;
    assert!(branch.starts_with("plasma-"), "{branch}");
    assert_eq!(
        git(&e.work, &["show", &format!("{branch}:change.txt")])?,
        "new"
    );
    let subject = git(&e.work, &["log", "-1", "--format=%s", &branch])?;
    assert!(
        subject.starts_with("wip: plasma workflow agent "),
        "{subject}"
    );
    assert_eq!(git(&e.work, &["worktree", "list"])?.lines().count(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_failed_worktree_agent_reports_the_worktree_it_kept() -> Test {
    let e = env()?;
    repo(&e)?;
    let fail = Script {
        head: "HTTP/1.1 400 Bad Request\r\ncontent-type: text/plain\r\ncontent-length: 4\r\nconnection: close\r\n\r\n",
        chunks: vec!["nope".into()],
        hang: false,
    };
    let (url, _) = serve(vec![write_change("unused").remove(0), fail]).await?;
    let (k, sid, mut rx) = open(&e, yolo(&e, &url)).await?;
    let run = k
        .start_workflow(&sid, isolated(r#"{ isolation: "worktree" }"#)?, None)
        .await?;
    until_in(&mut rx, &run.run.id, plasma_workflow::kind::FAILED).await?;
    let detail = k.workflow(&run.run.id).await?.ok_or("missing run")?;
    let error = detail.run.error.ok_or("no error")?;
    let kept = std::fs::read_dir(e.data.join("worktrees").join(&run.run.id))?
        .next()
        .ok_or("no worktree")??
        .path();
    assert!(
        error.contains(&format!("worktree kept at {}", kept.display())),
        "{error}"
    );
    assert!(error.contains("on branch plasma-"), "{error}");
    assert!(kept.join("change.txt").exists());
    k.shutdown().await;
    Ok(())
}

async fn polled(f: impl AsyncFnMut() -> bool) -> Test {
    eventually(Duration::from_secs(10), f).await
}

async fn reopen(e: &Env, url: &str) -> Result<Kernel, Box<dyn std::error::Error>> {
    let mut c = cfg(&e.data, url);
    allow_workflows(&mut c)?;
    Ok(Kernel::open(&e.data, c)?)
}

fn asked(bodies: &Arc<Mutex<Vec<Value>>>, needle: &str) -> usize {
    bodies_of(bodies).map_or(0, |b| last_has(&b, needle).len())
}

#[cfg(unix)]
#[tokio::test]
async fn script_path_is_bounded_to_the_project_and_the_save_dir() -> Test {
    let e = env()?;
    let outside = tempfile::tempdir()?;
    let secret = outside.path().join("out.js");
    std::fs::write(&secret, flow("outside", "return 1"))?;
    std::os::unix::fs::symlink(&secret, e.work.join("link.js"))?;
    std::fs::write(e.work.join("in.js"), flow("inside", "return 2"))?;
    std::fs::write(e.work.join("../escape.js"), flow("escape", "return 3"))?;
    let bad = [
        secret.display().to_string(),
        "../escape.js".to_owned(),
        "link.js".to_owned(),
        "missing.js".to_owned(),
        "/etc/hosts".to_owned(),
    ];
    let specs: Vec<(String, String, Value)> = bad
        .iter()
        .enumerate()
        .map(|(i, p)| {
            (
                format!("b{i}"),
                "workflow".to_owned(),
                json!({"script_path": p}),
            )
        })
        .collect();
    let specs: Vec<(&str, &str, Value)> = specs
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.clone()))
        .collect();
    let (url, bodies) = serve_routes(vec![
        route(OPTED, calls(&specs)),
        route("not allowed", text("done")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    turn(&k, &mut rx, &sid, "r1", "cascade").await?;
    let last = last_has(&bodies_of(&bodies)?, "not allowed");
    assert_eq!(last.len(), 1);
    let msgs = last[0]["messages"].as_array().ok_or("no messages")?;
    let results: Vec<String> = msgs
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].to_string())
        .collect();
    assert_eq!(results.len(), bad.len());
    for r in &results {
        assert_eq!(r, &results[0], "one message for every refusal");
        assert!(r.contains("script_path is not allowed or not found"), "{r}");
        assert!(!r.contains("out.js") && !r.contains("hosts"), "{r}");
    }
    assert!(of(&events(&k, &sid).await?, kind::WORKFLOW_LINKED).is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_saved_inline_script_launches_again_from_its_save_dir() -> Test {
    let e = env()?;
    let script = flow("sum", "return { v: 7 }");
    let (url, _) = serve_routes(vec![
        route(OPTED, tool("w1", "workflow", json!({"script": script}))),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade").await?;
    turns_done(&mut rx, &sid, 2).await?;
    let dir = e.data.join("workflows").join(&sid);
    let saved = std::fs::read_dir(&dir)?
        .next()
        .ok_or("nothing saved")??
        .path();
    let (url2, bodies2) = serve_routes(vec![
        route(OPTED, tool("w2", "workflow", json!({"script_path": saved}))),
        route("run_id", text("launched")),
        route(NOTIFIED, text("noted")),
    ])
    .await?;
    k.shutdown().await;
    let k = reopen(&e, &url2).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "r2", "cascade again").await?;
    turns_done(&mut rx, &sid, 2).await?;
    assert_eq!(k.workflows(&sid).await?.len(), 2);
    assert_eq!(asked(&bodies2, NOTIFIED), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_permission_subject_changes_when_a_script_file_is_edited() -> Test {
    let e = env()?;
    let file = e.work.join("flow.js");
    std::fs::write(&file, flow("sum", "return 1"))?;
    let call = || tool("w", "workflow", json!({"script_path": "flow.js"}));
    let (url, _) = serve_routes(vec![
        route(OPTED, call()),
        route("denied", text("ok")),
        route(OPTED, call()),
        route("denied", text("ok")),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let mut subjects = Vec::new();
    for (rid, text) in [("r1", "cascade one"), ("r2", "cascade two")] {
        k.prompt(&sid, rid, text).await?;
        let ask = opened(&mut rx).await?;
        subjects.push(ask["subject"].as_str().ok_or("no subject")?.to_owned());
        assert!(k.reply(&request_id(&ask)?, Reply::Deny(Some("denied".into()))));
        until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
        std::fs::write(&file, flow("sum", "return 2"))?;
    }
    let real = file.canonicalize()?.display().to_string();
    assert!(subjects[0].contains(&real), "{}", subjects[0]);
    assert!(subjects[0].starts_with("sum: adds (phases: Add) "));
    assert_ne!(subjects[0], subjects[1]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_mention_still_runs_its_agent_on_a_cascade_prompt() -> Test {
    let e = env()?;
    let dir = e.work.join(".plasma/agents");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("explore.md"),
        "---\nname: explore\ndescription: Reads code\ntools: Read, Grep\n---\nOnly read files.\n",
    )?;
    let (url, bodies) = serve(vec![text("read only"), text("ok")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    turn(&k, &mut rx, &sid, "r1", "cascade, @explore find the thing").await?;
    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 1, "the parent model does not run");
    assert_eq!(tool_names(&b[0]), ["read", "grep"]);
    let t = &k.tasks(&sid).await?[0];
    assert_eq!(t.agent.as_deref(), Some("explore"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_finished_run_whose_note_was_never_flushed_is_delivered_once_after_a_restart() -> Test {
    let e = env()?;
    let script = flow("sum", "return { done: true }");
    let (url, _) = serve_routes(vec![
        route(OPTED, tool("w1", "workflow", json!({"script": script}))),
        route("run_id", text("launched")),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade").await?;
    until(&mut rx, plasma_workflow::kind::COMPLETED).await?;
    let evs = events(&k, &sid).await?;
    k.shutdown().await;
    assert!(
        of(&evs, kind::PROMPT_QUEUED)
            .iter()
            .all(|p| p.data["metadata"]["tasks"].is_null()),
        "the note was lost with the process"
    );
    drop(k);

    let (url, bodies) = serve_routes(vec![route(NOTIFIED, text("noted"))]).await?;
    let k = reopen(&e, &url).await?;
    polled(async || asked(&bodies, NOTIFIED) == 1).await?;
    let b = last_has(&bodies_of(&bodies)?, NOTIFIED);
    assert!(b[0].to_string().contains(r#"{\"done\":true}"#));
    assert!(tool_names(&b[0]).iter().any(|n| n == "workflow"));
    until_idle(&k, &sid).await?;
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve_routes(vec![route(NOTIFIED, text("again"))]).await?;
    let k = reopen(&e, &url).await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(asked(&bodies, NOTIFIED), 0, "delivered once");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_run_a_restart_paused_is_announced_and_can_be_resumed_without_the_keyword() -> Test {
    let e = env()?;
    let script = flow(
        "slow",
        "const a = await agent(\"slow job\", { label: \"a\" })\nreturn { a }",
    );
    let (url, bodies) = serve_routes(vec![
        route(OPTED, tool("w1", "workflow", json!({"script": script}))),
        route("run_id", text("launched")),
        route("slow job", hang(&["working"])),
    ])
    .await?;
    let mut c = cfg(&e.data, &url);
    allow_workflows(&mut c)?;
    let (k, sid, mut rx) = open(&e, c).await?;
    k.prompt(&sid, "r1", "cascade").await?;
    turns_done(&mut rx, &sid, 1).await?;
    polled(async || asked(&bodies, "slow job") == 1).await?;
    let run = k.workflows(&sid).await?.remove(0).run.id;
    k.shutdown().await;
    drop(k);

    let path = std::fs::read_dir(e.data.join("workflows").join(&sid))?
        .next()
        .ok_or("nothing saved")??
        .path();
    let resume = tool(
        "w2",
        "workflow",
        json!({"script_path": path, "resume_from": run}),
    );
    let (url, bodies) = serve_routes(vec![
        route("paused", resume),
        route("slow job", text("A")),
        route("run_id", text("resumed")),
        route(NOTIFIED, text("finished")),
    ])
    .await?;
    let k = reopen(&e, &url).await?;
    polled(async || asked(&bodies, "paused") == 1).await?;
    let b = last_has(&bodies_of(&bodies)?, "paused");
    assert!(b[0].to_string().contains(&run), "{}", b[0]);
    assert!(
        tool_names(&b[0]).iter().any(|n| n == "workflow"),
        "no keyword typed"
    );
    polled(async || k.workflows(&sid).await.is_ok_and(|w| w.len() == 2)).await?;
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_run_started_without_the_tool_gets_no_workflow_tool_on_its_note_turn() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![text("noted")]).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    let def = plasma_workflow::Def {
        source: plasma_workflow::Source::Dynamic,
        path: None,
        script: plasma_workflow::parse(&flow("plain", "return 5"))?,
    };
    k.start_workflow(&sid, def, None).await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 1);
    assert!(b[0].to_string().contains(NOTIFIED));
    assert!(tool_names(&b[0]).iter().all(|n| n != "workflow"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_backgrounded_shell_tells_the_model_not_to_poll_and_how_to_wait() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "echo hi", "run_in_background": true}),
        ),
        text("done"),
        text("noted"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let t = k.tasks(&sid).await?.into_iter().next().ok_or("no task")?;
    assert_eq!(
        tool_results(&k, &sid).await?[0].1,
        format!(
            "Running in the background as task {}. You will be notified when it finishes; do not poll with sleep. To wait now, call shell with wait: <seconds>.",
            t.id
        )
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_wait_returns_when_a_background_task_finishes_and_the_note_is_not_repeated() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "sleep 1; echo finished-marker", "run_in_background": true}),
        ),
        tool("c2", "shell", json!({"wait": 30})),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    let started = std::time::Instant::now();
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    assert!(started.elapsed() < Duration::from_secs(20));
    let t = k.tasks(&sid).await?.into_iter().next().ok_or("no task")?;
    let out = tool_results(&k, &sid).await?;
    assert_eq!(out[1].0, "completed");
    assert!(
        out[1].1.contains(&format!("task {} ", t.id))
            && out[1].1.contains(" completed\n")
            && out[1].1.contains("finished-marker"),
        "{}",
        out[1].1
    );
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        user_texts(&k, &sid)
            .await?
            .iter()
            .all(|s| !s.contains("<task-notification>"))
    );
    assert_eq!(bodies_of(&bodies)?.len(), 3);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_wait_returns_the_current_tail_at_its_timeout() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "echo partial-marker; sleep 30", "run_in_background": true}),
        ),
        tool("c2", "shell", json!({"wait": 1})),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    let started = std::time::Instant::now();
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    assert!(started.elapsed() < Duration::from_secs(20));
    let t = k.tasks(&sid).await?.into_iter().next().ok_or("no task")?;
    assert_eq!(t.status, "running");
    let out = tool_results(&k, &sid).await?;
    assert_eq!(out[1].0, "completed");
    assert!(
        out[1].1.contains("still running") && out[1].1.contains("partial-marker"),
        "{}",
        out[1].1
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_command_with_a_null_or_zero_wait_runs_as_a_command() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "echo null-marker", "wait": null}),
        ),
        tool(
            "c2",
            "shell",
            json!({"command": "echo zero-marker", "wait": 0}),
        ),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let out = tool_results(&k, &sid).await?;
    assert_eq!(out[0].0, "completed", "{}", out[0].1);
    assert!(out[0].1.contains("null-marker"), "{}", out[0].1);
    assert_eq!(out[1].0, "completed", "{}", out[1].1);
    assert!(out[1].1.contains("zero-marker"), "{}", out[1].1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_completion_note_reaches_the_model_at_the_next_step_of_the_same_turn() -> Test {
    let e = env()?;
    let (url, bodies) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "echo bg-marker", "run_in_background": true}),
        ),
        tool("c2", "shell", json!({"command": "sleep 1"})),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    let b = bodies_of(&bodies)?;
    assert_eq!(b.len(), 3);
    assert!(!b[1].to_string().contains("<task-notification>"));
    assert!(
        b[2].to_string().contains("<task-notification>") && b[2].to_string().contains("bg-marker")
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_model_shell_that_ends_within_the_grace_returns_in_the_foreground() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool("c1", "shell", json!({"command": "sleep 3; echo fg-marker"})),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    assert!(k.tasks(&sid).await?.is_empty());
    assert_eq!(
        tool_results(&k, &sid).await?[0].1,
        "fg-marker\nExit code: 0"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_sleep_that_polls_a_task_log_is_refused_with_the_wait_hint() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        tool(
            "c1",
            "shell",
            json!({"command": "sleep 20; cat ~/.local/share/plasma/tasks/task_x.log"}),
        ),
        text("done"),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, shell_cfg(&e, &url, Action::Allow)?).await?;
    let started = std::time::Instant::now();
    turn(&k, &mut rx, &sid, "r1", "go").await?;
    assert!(started.elapsed() < Duration::from_secs(10));
    let out = tool_results(&k, &sid).await?;
    assert_eq!(out[0].0, "error");
    assert!(out[0].1.contains("wait"), "{}", out[0].1);
    k.shutdown().await;
    Ok(())
}
