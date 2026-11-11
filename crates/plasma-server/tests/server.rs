//! The Rust server driven through the TUI's own protocol client: every
//! response and event below is decoded by `plasma-protocol` types.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use plasma_kernel::{Config, Kernel};
use plasma_protocol::sse::{EventClient, EventSource};
use plasma_protocol::{
    Client, Endpoint, Event, MessageListQuery, ModelRef, PermissionReply, PromptFile,
    PromptRequest, SessionCreateRequest, SessionListQuery, SessionMessage, SessionUpdate,
    SyntheticRequest,
};
use plasma_provider::{Auth, Cell, Effort, Model, Reasoning, Wire};
use plasma_server::Opts;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
const WAIT: Duration = Duration::from_secs(10);

struct Script {
    chunks: Vec<String>,
    hang: bool,
}

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text(parts: &[&str]) -> Script {
    let mut chunks: Vec<String> = parts
        .iter()
        .map(|t| chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})))
        .collect();
    chunks.push(chunk(
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
    ));
    chunks.push(chunk(
        json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}}),
    ));
    chunks.push("data: [DONE]\n\n".into());
    Script {
        chunks,
        hang: false,
    }
}

fn tool(id: &str, name: &str, args: Value) -> Script {
    let args = args.to_string();
    Script {
        chunks: vec![
            chunk(
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args}}]}}]}),
            ),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn hang(t: &str) -> Script {
    Script {
        chunks: vec![chunk(
            json!({"choices":[{"index":0,"delta":{"content":t}}]}),
        )],
        hang: true,
    }
}

type Bodies = Arc<Mutex<Vec<String>>>;

/// Serves one script per request and records each request body.
async fn provider(scripts: Vec<Script>, bodies: Bodies) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    tokio::spawn(async move {
        for s in scripts {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 8192];
            loop {
                let Ok(n) = sock.read(&mut tmp).await else {
                    return;
                };
                buf.extend_from_slice(&tmp[..n]);
                let t = String::from_utf8_lossy(&buf).to_string();
                if let Some(end) = t.find("\r\n\r\n") {
                    let len = t[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if buf.len() >= end + 4 + len {
                        if let Ok(mut b) = bodies.lock() {
                            b.push(String::from_utf8_lossy(&buf[end + 4..]).into_owned());
                        }
                        break;
                    }
                }
                if n == 0 {
                    return;
                }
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
    Ok(url)
}

struct Harness {
    _tmp: tempfile::TempDir,
    bodies: Bodies,
    work: PathBuf,
    kernel: Kernel,
    client: Client,
    endpoint: Endpoint,
    url: String,
    stop: CancellationToken,
    clients: tokio::sync::watch::Receiver<usize>,
}

impl Harness {
    async fn start(scripts: Vec<Script>) -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with(scripts, |_| {}).await
    }

    async fn start_with(
        scripts: Vec<Script>,
        tune: impl FnOnce(&mut Config),
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&work)?;
        let bodies = Bodies::default();
        let cell = Cell {
            name: "fake".into(),
            wire: Wire::OpenaiChat,
            base_url: provider(scripts, Arc::clone(&bodies)).await?,
            auth: Auth::None,
            headers: Vec::new(),
            models: vec![Model {
                id: "m".into(),
                price: None,
                effort: Some(Effort::HIGH),
                ..Model::default()
            }],
            reasoning: Reasoning::default(),
        };
        let mut cfg = Config::new(vec![cell.clone()], tmp.path().join("creds"));
        cfg.model = Some("fake/m".into());
        tune(&mut cfg);
        let kernel = Kernel::open(&tmp.path().join("data"), cfg)?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/", listener.local_addr()?);
        let stop = CancellationToken::new();
        let (clients, watching) = tokio::sync::watch::channel(0);
        tokio::spawn(plasma_server::serve(
            kernel.clone(),
            listener,
            Opts {
                dir: work.to_string_lossy().into_owned(),
                password: "pw".into(),
                version: "test".into(),
                model: Some("fake/m".into()),
                config: None,
                cells: tmp.path().join("cells"),
                oauth: plasma_provider::OAuth::default(),
                clients,
            },
            stop.clone(),
        ));
        let endpoint = Endpoint::parse(&url)?.with_password("pw");
        Ok(Self {
            client: Client::new(endpoint.clone())?,
            _tmp: tmp,
            bodies,
            work,
            kernel,
            endpoint,
            url,
            stop,
            clients: watching,
        })
    }

    async fn events(&self) -> Result<EventClient, Box<dyn std::error::Error>> {
        let mut ev = EventClient::new(EventSource::Endpoint(self.endpoint.clone()))?;
        ev.subscribe().await?;
        let first = ev.next().await?;
        assert_eq!(first.event_type, "server.connected");
        Ok(ev)
    }

    async fn session(&self) -> Result<String, Box<dyn std::error::Error>> {
        Ok(self
            .client
            .create_session(&SessionCreateRequest {
                location: None,
                agent: None,
                model: None,
            })
            .await?
            .id)
    }

    async fn prompt(
        &self,
        sid: &str,
        id: &str,
        text: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.client
            .prompt(
                sid,
                &PromptRequest {
                    text: text.into(),
                    files: Vec::new(),
                    skills: Vec::new(),
                    id: Some(id.into()),
                    resume: None,
                },
            )
            .await?;
        Ok(())
    }

    fn last_body(&self) -> String {
        self.bodies
            .lock()
            .ok()
            .and_then(|b| b.last().cloned())
            .unwrap_or_default()
    }

    async fn shutdown(self) {
        self.stop.cancel();
        self.kernel.shutdown().await;
    }
}

/// Collects events until one of type `until` arrives.
async fn until(
    ev: &mut EventClient,
    until: &str,
) -> Result<Vec<Event>, Box<dyn std::error::Error>> {
    let mut seen = Vec::new();
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        let done = e.event_type == until;
        seen.push(e);
        if done {
            return Ok(seen);
        }
    }
}

fn types(evs: &[Event]) -> Vec<&str> {
    evs.iter().map(|e| e.event_type.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_streams_and_finishes_through_the_protocol_client() -> Test {
    let h = Harness::start(vec![text(&["hel", "lo"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "hi").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    let t = types(&seen);
    for want in [
        "session.inbox.enqueued",
        "session.inbox.delivered",
        "session.execution.started",
        "session.step.started",
        "session.text.started",
        "session.text.ended",
        "session.step.ended",
    ] {
        assert!(t.contains(&want), "missing {want} in {t:?}");
    }
    let streamed: String = seen
        .iter()
        .filter(|e| e.event_type == "session.text.delta")
        .filter_map(|e| e.data["delta"].as_str())
        .collect();
    assert_eq!(streamed, "hello");

    let page = h
        .client
        .messages(&sid, &MessageListQuery::default())
        .await?;
    assert_eq!(page.data.len(), 2);
    let SessionMessage::Assistant(a) = &page.data[0] else {
        return Err("newest message is not the answer".into());
    };
    assert!(
        matches!(&a.content[..], [plasma_protocol::AssistantPart::Text { text }] if text == "hello")
    );
    assert_eq!(a.tokens.as_ref().map(|t| t.output), Some(3.0));
    let SessionMessage::User(u) = &page.data[1] else {
        return Err("oldest message is not the prompt".into());
    };
    assert_eq!((u.id.as_str(), u.text.as_str()), ("p1", "hi"));

    let sessions = h.client.sessions(&SessionListQuery::default()).await?;
    assert_eq!(sessions.data.len(), 1);
    assert_eq!(sessions.data[0].tokens.output, 3.0);
    assert!(h.client.active_sessions().await?.is_empty());
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_permission_request_is_answered_over_http() -> Test {
    let h = Harness::start(vec![
        tool("call_1", "write", json!({"path": "a.txt", "content": "x"})),
        text(&["done"]),
    ])
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "write a file").await?;
    let seen = until(&mut ev, "permission.asked").await?;
    let asked = seen.last().ok_or("no event")?;
    let open = h.client.permissions(&sid).await?;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].action, "write");
    assert_eq!(Some(open[0].id.as_str()), asked.data["id"].as_str());
    h.client
        .reply_permission(&sid, &open[0].id, PermissionReply::Once, None)
        .await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    let t = types(&seen);
    assert!(t.contains(&"permission.replied"), "{t:?}");
    assert!(t.contains(&"session.tool.success"), "{t:?}");
    assert_eq!(std::fs::read_to_string(h.work.join("a.txt"))?, "x");
    assert!(h.client.permissions(&sid).await?.is_empty());
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupt_stops_a_streaming_turn() -> Test {
    let h = Harness::start(vec![hang("partial")]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "go").await?;
    until(&mut ev, "session.text.delta").await?;
    assert_eq!(h.client.active_sessions().await?, vec![sid.clone()]);
    assert!(h.client.interrupt(&sid).await?.interrupted);
    until(&mut ev, "session.execution.interrupted").await?;
    assert!(!h.client.interrupt(&sid).await?.interrupted);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_without_a_model_is_rejected_with_the_reason() -> Test {
    let h = Harness::start(Vec::new()).await?;
    let sid = h
        .client
        .create_session(&SessionCreateRequest {
            location: None,
            agent: None,
            model: Some(plasma_protocol::ModelRef {
                id: "x".into(),
                provider_id: "nowhere".into(),
                variant: None,
            }),
        })
        .await;
    let err = sid.err().ok_or("an unknown provider was accepted")?;
    assert!(
        err.message().contains("unknown provider `nowhere`"),
        "{err}"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_password_is_unauthorized() -> Test {
    let h = Harness::start(Vec::new()).await?;
    let bad = Client::new(Endpoint::parse(&h.url)?.with_password("nope"))?;
    let err = bad
        .server_info()
        .await
        .err()
        .ok_or("accepted a wrong password")?;
    assert!(
        matches!(err, plasma_protocol::Error::Unauthorized(_)),
        "{err}"
    );
    assert_eq!(h.client.server_info().await?.version, "test");
    h.shutdown().await;
    Ok(())
}

/// Raw frames from `GET /api/event?after=<cursor>`: `(id, type)` pairs until
/// a reset arrives or the stream is quiet.
async fn tail(
    h: &Harness,
    after: i64,
) -> Result<Vec<(Option<i64>, String)>, Box<dyn std::error::Error>> {
    let res = reqwest::Client::new()
        .get(format!("{}api/event?after={after}", h.url))
        .header(
            "authorization",
            plasma_protocol::basic_authorization("plasma", "pw"),
        )
        .send()
        .await?;
    let mut body = res.bytes_stream();
    let mut buf = String::new();
    let mut out = Vec::new();
    loop {
        let Ok(b) = tokio::time::timeout(Duration::from_millis(500), body.next()).await else {
            return Ok(out);
        };
        let b = b.ok_or("stream ended")??;
        buf.push_str(&String::from_utf8_lossy(&b));
        while let Some(end) = buf.find("\n\n") {
            let frame: String = buf.drain(..end + 2).collect();
            let id = frame
                .lines()
                .find_map(|l| l.strip_prefix("id: "))
                .and_then(|v| v.parse().ok());
            let Some(data) = frame.lines().find_map(|l| l.strip_prefix("data: ")) else {
                continue;
            };
            let v: Value = serde_json::from_str(data)?;
            let t = v["type"].as_str().unwrap_or("").to_owned();
            let stop = t == "stream.reset";
            out.push((id, t));
            if stop {
                return Ok(out);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cursor_resumes_without_gaps_or_duplicates_and_a_stale_one_resets() -> Test {
    let h = Harness::start(vec![text(&["one"]), text(&["two"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "a").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let mid = h.kernel.reader().await?.head()?;
    h.prompt(&sid, "p2", "b").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let r = h.kernel.reader().await?;
    let head = r.head()?;
    let finished = r
        .aggregate(&sid)?
        .iter()
        .rev()
        .find(|e| e.kind == plasma_kernel::kind::TURN_FINISHED)
        .map(|e| e.stream_seq)
        .ok_or("no finished turn")?;

    let frames = tail(&h, mid).await?;
    assert_eq!(frames[0].1, "server.connected");
    let seqs: Vec<i64> = frames.iter().filter_map(|f| f.0).collect();
    assert!(seqs.iter().all(|s| *s > mid && *s <= head), "{seqs:?}");
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "only the last frame of an event carries its cursor: {seqs:?}"
    );
    assert_eq!(
        seqs.last(),
        Some(&finished),
        "the tail must reach the last turn: {seqs:?}"
    );
    let types: Vec<&str> = frames.iter().map(|f| f.1.as_str()).collect();
    let starts = types
        .iter()
        .filter(|t| **t == "session.execution.started")
        .count();
    assert_eq!(
        starts, 1,
        "only the second turn is after the cursor: {types:?}"
    );
    assert!(types.contains(&"session.inbox.enqueued"), "{types:?}");
    assert!(
        !types.contains(&"session.text.delta"),
        "live deltas are never replayed"
    );

    let reset = tail(&h, head + 1000).await?;
    assert_eq!(reset.last().map(|f| f.1.as_str()), Some("stream.reset"));
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deferred_operations_answer_not_found() -> Test {
    let h = Harness::start(Vec::new()).await?;
    let err = h.client.skills(None).await.err().ok_or("skills answered")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    let err = h
        .client
        .tasks("ses_x")
        .await
        .err()
        .ok_or("tasks answered")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    assert_eq!(
        h.client.location(None).await?.directory,
        h.work.to_string_lossy()
    );
    assert_eq!(h.client.models(None).await?[0].provider_id, "fake");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagent_task_decodes_as_task_info_over_http_and_sse() -> Test {
    let h = Harness::start(vec![
        tool(
            "call_a",
            "agent",
            json!({"subagent_type": "general-purpose", "description": "scan", "prompt": "look"}),
        ),
        text(&["found it"]),
        text(&["done"]),
    ])
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "delegate").await?;
    let mut updates = Vec::new();
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "task.updated" {
            updates.push(serde_json::from_value::<plasma_protocol::TaskInfo>(
                e.data["task"].clone(),
            )?);
        }
        if e.event_type == "session.execution.succeeded" && e.data["sessionID"] == sid {
            break;
        }
    }
    assert_eq!(
        updates.first().map(|t| t.status),
        Some(plasma_protocol::TaskStatus::Running)
    );
    assert_eq!(
        updates.last().map(|t| t.status),
        Some(plasma_protocol::TaskStatus::Completed)
    );

    let tasks = h.client.tasks(&sid).await?;
    assert_eq!(tasks.len(), 1);
    let t = &tasks[0];
    assert_eq!(t.parent_id, sid);
    assert_eq!(t.agent.as_deref(), Some("general-purpose"));
    assert_eq!(t.title, "scan");
    assert_eq!(t.result.as_deref(), Some("found it"));
    assert_eq!(t.usage.as_ref().map(|u| u.tokens.output), Some(3.0));
    let child = t.session_id.clone().ok_or("no child session")?;
    assert_eq!(
        h.client.session(&child).await?.parent_id.as_deref(),
        Some(sid.as_str())
    );
    assert_eq!(h.client.task(&t.id).await?.id, t.id);
    assert_eq!(
        h.client.cancel_task(&t.id).await?.status,
        plasma_protocol::TaskStatus::Completed
    );
    let agents = h.client.agents(None).await?;
    assert!(
        agents
            .iter()
            .any(|a| a.name == "general-purpose" && a.mode == plasma_protocol::AgentMode::Subagent)
    );
    assert!(!agents.iter().any(|a| a.name == "explore"));
    let err = h.client.task("task_missing").await.err().ok_or("found")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workflow_runs_its_agents_as_subagents_and_streams_its_run() -> Test {
    let h = Harness::start(vec![text(&["alpha"]), text(&["{\"n\": 2}"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let defs = h.client.workflow_definitions(&sid).await?;
    assert!(
        defs.iter()
            .any(|d| d.name == "ultra" && d.phases.len() == 7)
    );
    assert_eq!(
        h.client.workflow_script(&sid, "ultra").await?.digest.len(),
        64
    );

    let script = "export const meta = { name: 'pair', description: 'two agents', phases: [{ title: 'Go' }] }\nphase('Go')\nconst a = await agent('first')\nconst b = await agent('count', { schema: { type: 'object', required: ['n'], properties: { n: { type: 'number' } } } })\nreturn { a, n: b.n }";
    let run = h
        .client
        .start_workflow(
            &sid,
            &plasma_protocol::WorkflowStartRequest {
                workflow: "pair".into(),
                input: None,
                script: Some(script.into()),
                path: None,
                digest: None,
            },
        )
        .await?;
    assert_eq!(run.source, plasma_protocol::WorkflowSource::Dynamic);
    let mut steps = 0;
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.step.updated" {
            serde_json::from_value::<plasma_protocol::WorkflowStep>(e.data["step"].clone())?;
            steps += 1;
        }
        if e.event_type == "workflow.run.updated" {
            let r: plasma_protocol::WorkflowRun = serde_json::from_value(e.data["run"].clone())?;
            if r.status == plasma_protocol::WorkflowStatus::Completed {
                assert_eq!(r.result, Some(json!({ "a": "alpha", "n": 2 })));
                break;
            }
        }
    }
    assert!(steps >= 4, "{steps}");

    let d = h.client.workflow(&run.id).await?;
    let tasks: Vec<_> = d
        .steps
        .iter()
        .filter(|s| s.kind == plasma_protocol::WorkflowStepKind::Task)
        .collect();
    assert_eq!(tasks.len(), 2);
    assert!(
        tasks
            .iter()
            .all(|s| s.task_id.is_some() && s.phase.as_deref() == Some("Go"))
    );
    assert_eq!(h.client.tasks(&sid).await?.len(), 2);
    assert_eq!(h.client.workflows(&sid).await?.len(), 1);
    assert!(h.client.pause_workflow(&run.id).await.is_err());
    assert!(h.client.retry_workflow(&run.id).await.is_err());
    let err = h
        .client
        .workflow("wfr_missing")
        .await
        .err()
        .ok_or("found")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn allow_always_keeps_the_grant_for_the_rest_of_the_session() -> Test {
    let h = Harness::start(vec![
        tool("call_1", "write", json!({"path": "a.txt", "content": "x"})),
        text(&["done"]),
        tool("call_2", "write", json!({"path": "a.txt", "content": "y"})),
        text(&["again"]),
    ])
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "write").await?;
    until(&mut ev, "permission.asked").await?;
    let open = h.client.permissions(&sid).await?;
    h.client
        .reply_permission(&sid, &open[0].id, PermissionReply::Always, None)
        .await?;
    until(&mut ev, "session.execution.succeeded").await?;
    h.prompt(&sid, "p2", "write again").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    let t = types(&seen);
    assert!(!t.contains(&"permission.asked"), "{t:?}");
    assert!(t.contains(&"session.tool.success"), "{t:?}");
    assert_eq!(std::fs::read_to_string(h.work.join("a.txt"))?, "y");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_grant_covers_new_sessions_in_the_directory() -> Test {
    let h = Harness::start(vec![
        tool("call_1", "write", json!({"path": "b.txt", "content": "x"})),
        text(&["done"]),
        tool("call_r", "read", json!({"path": "b.txt"})),
        tool("call_2", "write", json!({"path": "b.txt", "content": "z"})),
        text(&["done"]),
    ])
    .await?;
    let mut ev = h.events().await?;
    let first = h.session().await?;
    h.prompt(&first, "p1", "write").await?;
    until(&mut ev, "permission.asked").await?;
    let open = h.client.permissions(&first).await?;
    let res = reqwest::Client::new()
        .post(format!(
            "{}api/session/{first}/permission/{}/reply",
            h.url, open[0].id
        ))
        .header(
            "authorization",
            plasma_protocol::basic_authorization("plasma", "pw"),
        )
        .json(&json!({ "decision": "always", "scope": "project" }))
        .send()
        .await?;
    assert_eq!(res.status().as_u16(), 204);
    until(&mut ev, "session.execution.succeeded").await?;
    let second = h.session().await?;
    h.prompt(&second, "p2", "write").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    assert!(!types(&seen).contains(&"permission.asked"));
    assert_eq!(std::fs::read_to_string(h.work.join("b.txt"))?, "z");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compact_lists_a_summary_the_model_continues_from() -> Test {
    let h = Harness::start(vec![
        text(&["hi"]),
        text(&["Goal: greet."]),
        text(&["again"]),
    ])
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "hello").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    h.client.compact(&sid).await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    assert!(
        !types(&seen).contains(&"session.step.started"),
        "{:?}",
        types(&seen)
    );
    let page = h
        .client
        .messages(&sid, &MessageListQuery::default())
        .await?;
    let SessionMessage::Compaction(c) = &page.data[0] else {
        return Err("the newest message is not the compaction".into());
    };
    assert_eq!(c.summary.as_deref(), Some("Goal: greet."));
    assert_eq!(c.status, plasma_protocol::CompactionState::Completed);
    h.prompt(&sid, "p2", "and now?").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let body = h.last_body();
    assert!(
        body.contains("Goal: greet.") && !body.contains("hello"),
        "{body}"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_command_streams_as_a_tool_step_the_model_sees_next() -> Test {
    let h = Harness::start(vec![text(&["seen"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.client.shell(&sid, "echo hi").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    let t = types(&seen);
    for want in [
        "session.execution.started",
        "session.tool.called",
        "session.tool.success",
        "session.step.ended",
    ] {
        assert!(t.contains(&want), "missing {want} in {t:?}");
    }
    let page = h
        .client
        .messages(&sid, &MessageListQuery::default())
        .await?;
    let SessionMessage::Assistant(a) = &page.data[0] else {
        return Err("the shell step is not an assistant message".into());
    };
    let shown = format!("{:?}", a.content);
    assert!(
        shown.contains("shell") && shown.contains(r#"text: "hi\nExit code: 0""#),
        "{shown}"
    );
    h.prompt(&sid, "p1", "what did it print?").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let body = h.last_body();
    assert!(body.contains("echo hi") && body.contains("hi\\n"), "{body}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupt_stops_a_shell_command() -> Test {
    let h = Harness::start(Vec::new()).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let other = Client::new(h.endpoint.clone())?;
    let run = {
        let sid = sid.clone();
        tokio::spawn(async move { other.shell(&sid, "sleep 30").await })
    };
    until(&mut ev, "session.tool.called").await?;
    assert!(h.client.interrupt(&sid).await?.interrupted);
    until(&mut ev, "session.execution.interrupted").await?;
    tokio::time::timeout(WAIT, run).await???;
    assert!(h.client.active_sessions().await?.is_empty());
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_diff_lists_changed_files_in_the_session_directory() -> Test {
    let h = Harness::start(Vec::new()).await?;
    let git = |args: &[&str]| -> Result<(), Box<dyn std::error::Error>> {
        let o = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&h.work)
            .output()?;
        if o.status.success() {
            return Ok(());
        }
        Err(format!("git {args:?}: {}", String::from_utf8_lossy(&o.stderr)).into())
    };
    git(&["init", "-q"])?;
    std::fs::write(h.work.join("f.txt"), "one\n")?;
    git(&["add", "."])?;
    git(&["commit", "-qm", "chore: init"])?;
    std::fs::write(h.work.join("f.txt"), "one\ntwo\n")?;
    std::fs::write(h.work.join("new.txt"), "n\n")?;
    let sid = h.session().await?;
    let mut diff = h.client.session_diff(&sid).await?;
    diff.sort_by(|a, b| a.file.cmp(&b.file));
    let got: Vec<(&str, u64, &str)> = diff
        .iter()
        .map(|d| (d.file.as_str(), d.additions, d.status.as_str()))
        .collect();
    assert_eq!(got, vec![("f.txt", 1, "modified"), ("new.txt", 0, "added")]);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_moves_to_a_directory_relative_to_its_own() -> Test {
    let h = Harness::start(Vec::new()).await?;
    std::fs::create_dir_all(h.work.join("sub"))?;
    let sid = h.session().await?;
    h.client.move_session(&sid, "sub").await?;
    let moved = h.client.session(&sid).await?;
    assert_eq!(
        moved.location.directory,
        std::fs::canonicalize(h.work.join("sub"))?.to_string_lossy()
    );
    let err = h
        .client
        .move_session(&sid, "missing")
        .await
        .err()
        .ok_or("moved to a missing directory")?;
    assert!(err.message().contains("not a directory"), "{err}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_session_list_spans_directories_and_flags_a_missing_one() -> Test {
    let h = Harness::start(Vec::new()).await?;
    std::fs::create_dir_all(h.work.join("other"))?;
    let here = h.session().await?;
    let there = h.session().await?;
    h.client.move_session(&there, "other").await?;
    let page = h.client.sessions(&Default::default()).await?;
    let find = |id: &str| page.data.iter().find(|s| s.id == id);
    let (a, b) = (
        find(&here).ok_or("here is listed")?,
        find(&there).ok_or("there is listed")?,
    );
    assert_ne!(a.location.directory, b.location.directory);
    assert!(!a.missing && !b.missing);
    std::fs::remove_dir_all(h.work.join("other"))?;
    let page = h.client.sessions(&Default::default()).await?;
    let b = page
        .data
        .iter()
        .find(|s| s.id == there)
        .ok_or("still listed")?;
    assert!(b.missing, "a directory that is gone is flagged");
    let a = page
        .data
        .iter()
        .find(|s| s.id == here)
        .ok_or("still listed")?;
    assert!(!a.missing);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_prompt_can_be_cancelled_before_it_runs() -> Test {
    let h = Harness::start(vec![hang("partial")]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "go").await?;
    until(&mut ev, "session.text.delta").await?;
    h.prompt(&sid, "p2", "next").await?;
    h.client.cancel_inbox(&sid, "p2").await?;
    let seen = until(&mut ev, "session.inbox.cancelled").await?;
    assert_eq!(
        seen.last().and_then(|e| e.data["inboxID"].as_str()),
        Some("p2")
    );
    let again = h.client.cancel_inbox(&sid, "p2").await.err();
    assert!(
        matches!(again, Some(plasma_protocol::Error::NotFound(_))),
        "{again:?}"
    );
    assert!(h.client.interrupt(&sid).await?.interrupted);
    until(&mut ev, "session.execution.interrupted").await?;
    h.client.wait_idle(&sid).await?;
    let page = h
        .client
        .messages(&sid, &MessageListQuery::default())
        .await?;
    let users = page
        .data
        .iter()
        .filter(|m| matches!(m, SessionMessage::User(_)))
        .count();
    assert_eq!(users, 1);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attached_files_reach_the_model_and_a_missing_one_is_rejected() -> Test {
    let h = Harness::start(vec![text(&["ok"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let note = h.work.join("notes.txt");
    std::fs::write(&note, "remember the milk")?;
    let file = PromptFile::local(&note.to_string_lossy(), "notes.txt", 5, 15)
        .ok_or("not an absolute path")?;
    h.client
        .prompt(
            &sid,
            &PromptRequest {
                text: "read @notes.txt".into(),
                files: vec![file],
                skills: Vec::new(),
                id: Some("p1".into()),
                resume: None,
            },
        )
        .await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let body = h.last_body();
    assert!(
        body.contains("remember the milk") && body.contains("notes.txt"),
        "{body}"
    );
    let gone = PromptFile::local(&h.work.join("gone.txt").to_string_lossy(), "gone.txt", 0, 9)
        .ok_or("not an absolute path")?;
    let err = h
        .client
        .prompt(
            &sid,
            &PromptRequest {
                text: "read @gone.txt".into(),
                files: vec![gone],
                skills: Vec::new(),
                id: Some("p2".into()),
                resume: None,
            },
        )
        .await
        .err()
        .ok_or("a missing attachment was accepted")?;
    assert!(err.message().contains("cannot read"), "{err}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wait_returns_only_once_the_session_takes_a_retry() -> Test {
    let runs = 20;
    let h = Harness::start((0..runs * 2).map(|_| text(&["hi"])).collect()).await?;
    for i in 0..runs {
        let sid = h.session().await?;
        h.prompt(&sid, &format!("p{i}"), "hi").await?;
        h.client.wait_idle(&sid).await?;
        h.client.retry(&sid).await?;
        h.client.wait_idle(&sid).await?;
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_ids_stay_unique_across_connections() -> Test {
    let h = Harness::start(vec![text(&["a", "b"]), text(&["c", "d"])]).await?;
    let sid = h.session().await?;
    let mut ids = Vec::new();
    for p in ["p1", "p2"] {
        let mut ev = h.events().await?;
        h.prompt(&sid, p, "go").await?;
        let seen = until(&mut ev, "session.execution.succeeded").await?;
        ids.extend(
            seen.into_iter()
                .filter(|e| e.event_type == "session.text.delta")
                .map(|e| e.id),
        );
    }
    let unique: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(ids.len(), 4, "{ids:?}");
    assert_eq!(
        unique.len(),
        ids.len(),
        "a reconnect reused live ids: {ids:?}"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lagging_stream_resets_instead_of_dropping_deltas() -> Test {
    let n = 3000;
    let part = "x".repeat(1024);
    let parts: Vec<&str> = (0..n).map(|_| part.as_str()).collect();
    let h = Harness::start_with(vec![text(&parts)], |c| c.bus = 4).await?;
    let sid = h.session().await?;
    let res = reqwest::Client::new()
        .get(format!("{}api/event", h.url))
        .header(
            "authorization",
            plasma_protocol::basic_authorization("plasma", "pw"),
        )
        .send()
        .await?;
    h.prompt(&sid, "p1", "go").await?;
    h.client.wait_idle(&sid).await?;
    let mut body = res.bytes_stream();
    let mut buf = String::new();
    let (mut deltas, mut reset) = (0, false);
    while let Ok(Some(b)) = tokio::time::timeout(Duration::from_millis(500), body.next()).await {
        buf.push_str(&String::from_utf8_lossy(&b?));
        while let Some(end) = buf.find("\n\n") {
            let frame: String = buf.drain(..end + 2).collect();
            deltas += usize::from(frame.contains("\"session.text.delta\""));
            reset |= frame.contains("\"stream.reset\"");
        }
    }
    assert!(
        deltas == n || reset,
        "{deltas} of {n} deltas arrived without a stream.reset"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_oversized_body_is_refused_before_it_is_read() -> Test {
    let h = Harness::start(Vec::new()).await?;
    let sid = h.session().await?;
    let addr = h.url.trim_start_matches("http://").trim_end_matches('/');
    let mut sock = tokio::net::TcpStream::connect(addr).await?;
    let head = format!(
        "POST /api/session/{sid}/prompt HTTP/1.1\r\nhost: x\r\nauthorization: {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{{\"text\":\"",
        plasma_protocol::basic_authorization("plasma", "pw"),
        100 << 20
    );
    sock.write_all(head.as_bytes()).await?;
    let mut buf = [0u8; 256];
    let n = tokio::time::timeout(Duration::from_secs(2), sock.read(&mut buf)).await??;
    let reply = String::from_utf8_lossy(&buf[..n]);
    assert!(reply.starts_with("HTTP/1.1 413"), "{reply}");
    h.shutdown().await;
    Ok(())
}

async fn status(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Result<(u16, Value), Box<dyn std::error::Error>> {
    let mut req = reqwest::Client::new()
        .request(method, format!("{}{path}", h.url))
        .header(
            "authorization",
            plasma_protocol::basic_authorization("plasma", "pw"),
        );
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await?;
    let code = res.status().as_u16();
    let text = res.text().await?;
    Ok((code, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn effort_is_a_model_variant_and_delivery_picks_steer_or_queue() -> Test {
    use reqwest::Method;
    let h = Harness::start(vec![hang("partial")]).await?;
    let models = h.client.models(None).await?;
    let variants: Vec<&str> = models[0].variants.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(variants, ["low", "medium", "high"]);
    let sid = h.session().await?;
    let low = ModelRef {
        id: "m".into(),
        provider_id: "fake".into(),
        variant: Some("low".into()),
    };
    h.client.switch_model(&sid, &low).await?;
    assert_eq!(h.client.session(&sid).await?.model, Some(low));
    h.prompt(&sid, "p1", "go").await?;
    let sent = async {
        while h.last_body().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(WAIT, sent).await?;
    assert!(h.last_body().contains("\"reasoning_effort\":\"low\""));

    let path = format!("api/session/{sid}/prompt");
    for (body, want) in [
        (
            json!({ "text": "a", "id": "p2", "delivery": "queue" }),
            "queue",
        ),
        (json!({ "text": "b", "id": "p3" }), "steer"),
    ] {
        let (code, v) = status(&h, Method::POST, &path, Some(body)).await?;
        assert_eq!(code, 200, "{v}");
        assert_eq!(v["data"]["delivery"], want, "{v}");
    }
    let bad = json!({ "text": "c", "delivery": "later" });
    let (code, _) = status(&h, Method::POST, &path, Some(bad)).await?;
    assert_eq!(code, 400);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_requests_are_rejected() -> Test {
    use reqwest::Method;
    let h = Harness::start(vec![text(&["one"]), hang("partial")]).await?;
    let mut ev = h.events().await?;
    let a = h.session().await?;
    let b = h.session().await?;
    h.prompt(&a, "p1", "first").await?;
    until(&mut ev, "session.execution.succeeded").await?;

    let reused = json!({ "text": "x", "id": "p1" });
    let (code, _) = status(
        &h,
        Method::POST,
        &format!("api/session/{b}/prompt"),
        Some(reused),
    )
    .await?;
    assert_eq!(code, 409, "a prompt id from another session was accepted");
    let dup = json!({ "text": "changed", "id": "p1" });
    let (code, v) = status(
        &h,
        Method::POST,
        &format!("api/session/{a}/prompt"),
        Some(dup),
    )
    .await?;
    assert_eq!(code, 200);
    assert_eq!(v["data"]["payload"]["text"], "first", "{v}");

    for (m, path, want) in [
        (
            Method::POST,
            "api/session/ses_nope/interrupt".to_owned(),
            404,
        ),
        (Method::GET, "api/session/ses_nope/task".to_owned(), 404),
        (
            Method::GET,
            format!("api/session/{a}/message?limit=abc"),
            400,
        ),
        (
            Method::GET,
            format!("api/session/{a}/message?limit=-1"),
            400,
        ),
        (
            Method::GET,
            format!("api/session/{a}/message?cursor=zzz"),
            400,
        ),
        (
            Method::GET,
            format!("api/session/{a}/message?order=up"),
            400,
        ),
        (Method::GET, "api/session?limit=x".to_owned(), 400),
        (Method::GET, "api/event?after=abc".to_owned(), 400),
    ] {
        let (code, _) = status(&h, m, &path, None).await?;
        assert_eq!(code, want, "{path}");
    }
    let (_, desc) = status(&h, Method::GET, &format!("api/session/{a}/message"), None).await?;
    let (_, asc) = status(
        &h,
        Method::GET,
        &format!("api/session/{a}/message?order=asc"),
        None,
    )
    .await?;
    assert_eq!(desc["data"][0]["type"], "assistant", "{desc}");
    assert_eq!(asc["data"][0]["type"], "user", "{asc}");

    let (code, _) = status(
        &h,
        Method::POST,
        "api/session",
        Some(json!({ "location": { "directory": "/nonexistent/x" } })),
    )
    .await?;
    assert_eq!(code, 400, "a missing directory was accepted");
    let (code, _) = status(
        &h,
        Method::POST,
        "api/session",
        Some(json!({ "id": "ses_custom" })),
    )
    .await?;
    assert_eq!(code, 400, "an unknown session id was silently replaced");
    let (code, v) = status(&h, Method::POST, "api/session", Some(json!({ "id": a }))).await?;
    assert_eq!((code, v["data"]["id"].as_str()), (200, Some(a.as_str())));
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_permission_reply_must_name_the_requests_session() -> Test {
    let h = Harness::start(vec![
        tool("call_1", "write", json!({"path": "a.txt", "content": "x"})),
        text(&["done"]),
    ])
    .await?;
    let mut ev = h.events().await?;
    let a = h.session().await?;
    let b = h.session().await?;
    h.prompt(&a, "p1", "write").await?;
    until(&mut ev, "permission.asked").await?;
    let open = h.client.permissions(&a).await?;
    let err = h
        .client
        .reply_permission(&b, &open[0].id, PermissionReply::Once, None)
        .await
        .err()
        .ok_or("another session's path answered the request")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    assert_eq!(h.client.permissions(&a).await?.len(), 1);
    h.client
        .reply_permission(&a, &open[0].id, PermissionReply::Once, None)
        .await?;
    until(&mut ev, "session.execution.succeeded").await?;
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_event_streams_are_counted() -> Test {
    let mut h = Harness::start(Vec::new()).await?;
    let ev = h.events().await?;
    let other = h.events().await?;
    tokio::time::timeout(WAIT, h.clients.wait_for(|n| *n == 2)).await??;
    drop(ev);
    drop(other);
    tokio::time::timeout(WAIT, h.clients.wait_for(|n| *n == 0)).await??;
    h.shutdown().await;
    Ok(())
}
fn dynamic(script: &str) -> plasma_protocol::WorkflowStartRequest {
    plasma_protocol::WorkflowStartRequest {
        workflow: "dyn".into(),
        input: None,
        script: Some(script.into()),
        path: None,
        digest: None,
    }
}

async fn eventually<F, Fut>(what: &str, mut check: F) -> Test
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<bool, Box<dyn std::error::Error>>>,
{
    let t = std::time::Instant::now();
    while !check().await? {
        if t.elapsed() > WAIT {
            return Err(format!("timed out waiting for {what}").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_a_workflow_cancels_its_running_subagents() -> Test {
    let h = Harness::start(vec![hang("x"), hang("y")]).await?;
    let sid = h.session().await?;
    let script = "export const meta = { name: 'dyn', description: 'd' }\nreturn await parallel([1, 2].map((i) => () => agent(`child ${i}`)))";
    let run = h.client.start_workflow(&sid, &dynamic(script)).await?;
    eventually("both children to stream", || async {
        Ok(h.bodies.lock().map(|b| b.len()).unwrap_or(0) == 2)
    })
    .await?;
    h.client.cancel_workflow(&run.id).await?;
    eventually("both tasks to end cancelled", || async {
        let ts = h.client.tasks(&sid).await?;
        Ok(ts.len() == 2
            && ts
                .iter()
                .all(|t| t.status == plasma_protocol::TaskStatus::Cancelled))
    })
    .await?;
    for t in h.client.tasks(&sid).await? {
        let child = t.session_id.ok_or("no child session")?;
        h.client.wait_idle(&child).await?;
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_retries_start_a_run_once() -> Test {
    let h = Harness::start((0..20).map(|_| hang("x")).collect()).await?;
    let sid = h.session().await?;
    let script =
        "export const meta = { name: 'dyn', description: 'd' }\nreturn await agent('slow')";
    let run = h.client.start_workflow(&sid, &dynamic(script)).await?;
    for _ in 0..5 {
        eventually("the run to be running", || async {
            Ok(h.kernel.workflow(&run.id)?.map(|d| d.run.status)
                == Some(plasma_workflow::Status::Running))
        })
        .await?;
        h.client.cancel_workflow(&run.id).await?;
        eventually("the run to stop", || async {
            Ok(h.kernel.workflow(&run.id)?.map(|d| d.run.status)
                == Some(plasma_workflow::Status::Cancelled)
                && !h.kernel.pause_workflow(&run.id))
        })
        .await?;
        let tries: Vec<_> = (0..8)
            .map(|_| {
                let k = h.kernel.clone();
                let id = run.id.clone();
                tokio::spawn(async move { k.continue_workflow(&id).await })
            })
            .collect();
        let mut started = 0;
        for t in tries {
            if t.await?? {
                started += 1;
            }
        }
        assert_eq!(started, 1);
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_schema_correction_shows_the_schema_once_and_counts_both_replies() -> Test {
    let h = Harness::start(vec![text(&["{\"n\": \"two\"}"]), text(&["{\"n\": 2}"])]).await?;
    let sid = h.session().await?;
    let script = "export const meta = { name: 'dyn', description: 'd' }\nconst r = await agent('count', { schema: { type: 'object', required: ['n'], properties: { n: { type: 'number' } } } })\nreturn r.n";
    let run = h.client.start_workflow(&sid, &dynamic(script)).await?;
    eventually("the run to complete", || async {
        Ok(h.kernel.workflow(&run.id)?.map(|d| d.run.status)
            == Some(plasma_workflow::Status::Completed))
    })
    .await?;
    let d = h.kernel.workflow(&run.id)?.ok_or("no run")?;
    assert_eq!(d.run.result, Some(json!(2)));
    assert_eq!(d.run.projection.tokens, 26);
    let fix = h.last_body();
    assert!(fix.contains("did not match"), "{fix}");
    assert_eq!(fix.matches(r#"\"required\""#).count(), 1, "{fix}");
    h.shutdown().await;
    Ok(())
}

/// Answers every token request with the same token body.
async fn token_server() -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/oauth/token", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 8192];
            let _ = sock.read(&mut buf).await;
            let body = json!({ "access_token": "acc", "refresh_token": "ref", "expires_in": 3600 })
                .to_string();
            let res = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(res.as_bytes()).await;
        }
    });
    Ok(url)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chatgpt_logs_in_through_the_browser_callback_or_a_pasted_url() -> Test {
    let tmp = tempfile::tempdir()?;
    let creds = tmp.path().join("creds");
    let chatgpt = plasma_provider::builtins()
        .into_iter()
        .find(|c| c.auth == Auth::ChatGpt)
        .ok_or("no chatgpt cell")?;
    let port = TcpListener::bind("127.0.0.1:0").await?.local_addr()?.port();
    let oauth = plasma_provider::OAuth {
        token_url: token_server().await?,
        redirect: format!("http://localhost:{port}/auth/callback"),
        ..plasma_provider::OAuth::default()
    };
    let kernel = Kernel::open(
        &tmp.path().join("data"),
        Config::new(vec![chatgpt.clone()], creds.clone()),
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/", listener.local_addr()?);
    let stop = CancellationToken::new();
    let (clients, _watching) = tokio::sync::watch::channel(0);
    tokio::spawn(plasma_server::serve(
        kernel.clone(),
        listener,
        Opts {
            dir: tmp.path().to_string_lossy().into_owned(),
            password: "pw".into(),
            version: "test".into(),
            model: None,
            config: None,
            cells: tmp.path().join("cells"),
            oauth,
            clients,
        },
        stop.clone(),
    ));
    let client = Client::new(Endpoint::parse(&url)?.with_password("pw"))?;
    let id = chatgpt.name.as_str();

    let list = client.integrations(None).await?;
    assert_eq!(list.len(), 2, "chatgpt and custom");
    assert_eq!(list[0].id, id);
    assert!(list[0].connections.is_empty());
    let method = list[0].methods[0].id.clone().ok_or("no method id")?;

    let attempt = client.connect_oauth(None, id, &method).await?;
    assert_eq!(attempt.mode, "code");
    let state = attempt
        .url
        .split("state=")
        .nth(1)
        .and_then(|s| s.split('&').next())
        .ok_or("no state")?
        .to_owned();
    let redirect = format!("http://127.0.0.1:{port}/auth/callback?code=c&state={state}");
    let http = reqwest::Client::new();
    eventually("the browser callback", || async {
        Ok(http.get(&redirect).send().await.is_ok())
    })
    .await?;
    eventually("the attempt to complete", || async {
        Ok(client
            .oauth_status(None, id, &attempt.attempt_id)
            .await?
            .status
            == "complete")
    })
    .await?;
    assert_eq!(client.integrations(None).await?[0].connections.len(), 1);

    std::fs::remove_file(creds.join("chatgpt.toml"))?;
    let attempt = client.connect_oauth(None, id, &method).await?;
    let state = attempt
        .url
        .split("state=")
        .nth(1)
        .and_then(|s| s.split('&').next())
        .ok_or("no state")?
        .to_owned();
    let pasted = format!("http://localhost:{port}/auth/callback?code=c&state={state}");
    client
        .complete_oauth(None, id, &attempt.attempt_id, Some(&pasted))
        .await?;
    assert_eq!(
        client
            .oauth_status(None, id, &attempt.attempt_id)
            .await?
            .status,
        "complete"
    );
    assert!(creds.join("chatgpt.toml").is_file());

    stop.cancel();
    kernel.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_or_a_custom_provider_logs_in_and_lists_its_models() -> Test {
    let tmp = tempfile::tempdir()?;
    let creds = tmp.path().join("creds");
    let models = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1", models.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = models.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = json!({ "data": [{ "id": "m1" }] }).to_string();
            let res = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(res.as_bytes()).await;
        }
    });
    let cell = |name: &str, auth: Auth| Cell {
        name: name.into(),
        wire: Wire::OpenaiChat,
        base_url: base.clone(),
        auth,
        headers: Vec::new(),
        models: Vec::new(),
        reasoning: Reasoning::default(),
    };
    let keyed = cell(
        "keyed",
        Auth::Key {
            env: "PLASMA_TEST_UNSET_KEY".into(),
            header: None,
        },
    );
    let kernel = Kernel::open(
        &tmp.path().join("data"),
        Config::new(vec![keyed, cell("ollama", Auth::None)], creds.clone()),
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/", listener.local_addr()?);
    let stop = CancellationToken::new();
    let (clients, _watching) = tokio::sync::watch::channel(0);
    tokio::spawn(plasma_server::serve(
        kernel.clone(),
        listener,
        Opts {
            dir: tmp.path().to_string_lossy().into_owned(),
            password: "pw".into(),
            version: "test".into(),
            model: None,
            config: None,
            cells: tmp.path().join("cells"),
            oauth: plasma_provider::OAuth::default(),
            clients,
        },
        stop.clone(),
    ));
    let client = Client::new(Endpoint::parse(&url)?.with_password("pw"))?;

    let list = client.integrations(None).await?;
    let ids: Vec<&str> = list.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        ["keyed", "custom"],
        "a cell without auth needs no login"
    );
    let kind = |id: &str| {
        list.iter()
            .find(|i| i.id == id)
            .map(|i| i.methods[0].kind.clone())
    };
    assert_eq!(kind("keyed").as_deref(), Some("key"));
    assert_eq!(kind("custom").as_deref(), Some("custom"));

    let before: Vec<String> = client
        .models(None)
        .await?
        .into_iter()
        .map(|m| format!("{}/{}", m.provider_id, m.model_id))
        .collect();
    assert_eq!(
        before,
        ["ollama/m1"],
        "a keyed cell lists once it has a key"
    );
    client.connect_key(None, "keyed", "sk-k").await?;
    assert_eq!(std::fs::read_to_string(creds.join("keyed"))?, "sk-k");
    let keyed = client.integrations(None).await?;
    assert!(
        keyed
            .iter()
            .any(|i| i.id == "keyed" && !i.connections.is_empty())
    );
    assert!(client.connect_key(None, "ollama", "k").await.is_err());

    assert!(
        client
            .connect_custom(None, "Bad Name", &base, None)
            .await
            .is_err()
    );
    client
        .connect_custom(None, "box", &base, Some("sk-box"))
        .await?;
    assert!(tmp.path().join("cells/box/cell.toml").is_file());
    assert_eq!(std::fs::read_to_string(creds.join("box"))?, "sk-box");
    let slugs: Vec<String> = client
        .models(None)
        .await?
        .into_iter()
        .map(|m| format!("{}/{}", m.provider_id, m.model_id))
        .collect();
    assert_eq!(slugs, ["keyed/m1", "ollama/m1", "box/m1"]);

    stop.cancel();
    kernel.shutdown().await;
    Ok(())
}

async fn aclp_endpoint(reply: Value) -> Result<String, Box<dyn std::error::Error>> {
    let schema = plasma_kernel::result_schema()?;
    let cbs =
        aclp::Callbacks::new().request(&schema, move |_: aclp::events::InputSubmittedParams| {
            let reply = reply.clone();
            async move { Ok::<_, std::convert::Infallible>(reply) }
        });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/events", listener.local_addr()?);
    tokio::spawn(
        aclp::Server::new(cbs, aclp::ServerOptions::new())?.serve(listener, std::future::pending()),
    );
    Ok(url)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_aclp_decision_shows_live_and_in_the_message_list() -> Test {
    let endpoint = aclp_endpoint(json!({ "context": ["use tabs", "be brief"] })).await?;
    let h = Harness::start_with(vec![text(&["ok"])], |c| {
        c.aclp.push(plasma_kernel::Binding::new(
            "style",
            &["input.submitted"],
            &endpoint,
            plasma_kernel::Delivery::Request,
        ));
    })
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "hi").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    let hook = seen
        .iter()
        .find(|e| e.event_type == "session.hook.decided")
        .ok_or("no session.hook.decided")?;
    assert_eq!(hook.data["message"]["metadata"]["source"], "aclp");
    assert_eq!(hook.data["message"]["metadata"]["actor"], "style");
    assert_eq!(
        hook.data["message"]["metadata"]["outcome"]["type"],
        "context"
    );
    assert_eq!(
        hook.data["message"]["metadata"]["outcome"]["context"],
        json!(["use tabs", "be brief"])
    );

    let page = h
        .client
        .messages(&sid, &MessageListQuery::default())
        .await?;
    let notes: Vec<_> = page
        .data
        .iter()
        .filter_map(|m| match m {
            SessionMessage::Synthetic(s) => Some(s.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notes, ["aclp style: injected 16 bytes of context"]);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aclp_servers_list_toggle_and_test_over_http() -> Test {
    let endpoint = aclp_endpoint(json!({})).await?;
    let h = Harness::start(vec![]).await?;
    let dir = h.work.join(".plasma");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("config.toml");
    std::fs::write(
        &file,
        format!(
            "# mine\n[[aclp]]\nname = \"fixture\"\nurl = \"{endpoint}?k=secret\"\nevents = [\"input.submitted\"]\n"
        ),
    )?;

    let all = h.client.aclp(None).await?;
    let one = all
        .iter()
        .find(|a| a.name == "fixture")
        .ok_or("not listed")?;
    assert_eq!(one.url, endpoint);
    assert_eq!(one.events, ["input.submitted"]);
    assert_eq!(one.delivery, "request");
    assert_eq!(one.state, "untrusted");
    assert!(one.stats.is_none());

    let off = h.client.aclp_set("fixture", false, None).await?;
    assert_eq!(off.state, "disabled");
    assert!(std::fs::read_to_string(&file)?.contains("enabled = false"));
    assert!(std::fs::read_to_string(&file)?.starts_with("# mine"));

    let p = h.client.aclp_test("fixture", None).await?;
    assert!(p.handshake.is_none(), "{p:?}");
    assert!(p.discovery.is_some());
    assert!(h.client.aclp_set("nope", true, None).await.is_err());
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_synthetic_message_runs_a_turn_and_reads_back_by_its_description() -> Test {
    let h = Harness::start(vec![text(&["ok"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.client
        .synthetic(
            &sid,
            &SyntheticRequest {
                text: "do the thing".into(),
                description: Some("Thing".into()),
                metadata: Some(json!({ "source": "test" })),
            },
        )
        .await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    let queued = seen
        .iter()
        .find(|e| e.event_type == "session.inbox.enqueued")
        .ok_or("no enqueue")?;
    assert_eq!(queued.data["item"]["type"], "synthetic");
    assert_eq!(queued.data["item"]["payload"]["description"], "Thing");

    let page = h
        .client
        .messages(&sid, &MessageListQuery::default())
        .await?;
    let SessionMessage::Synthetic(m) = &page.data[1] else {
        return Err("oldest message is not synthetic".into());
    };
    assert_eq!(m.text, "do the thing");
    assert_eq!(m.description.as_deref(), Some("Thing"));
    assert_eq!(m.metadata, Some(json!({ "source": "test" })));
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_goal_set_through_the_api_persists_runs_and_completes() -> Test {
    let h = Harness::start(vec![text(&["done\nGOAL COMPLETE"])]).await?;
    let sid = h.session().await?;
    let goal = json!({ "goal": { "text": "ship", "status": "active" } });
    h.client
        .update_session(
            &sid,
            &SessionUpdate {
                title: None,
                metadata: Some(goal),
            },
        )
        .await?;
    let mut done = None;
    for _ in 0..200 {
        let m = h.client.session(&sid).await?.metadata;
        if m.as_ref()
            .is_some_and(|m| m["goal"]["status"] == "completed")
        {
            done = m;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let done = done.ok_or("goal never completed")?;
    assert_eq!(done["goal"]["text"], "ship");
    let bodies = h.bodies.lock().map_err(|_| "poisoned")?.clone();
    assert!(bodies[0].to_string().contains("Session goal: ship"));
    h.shutdown().await;
    Ok(())
}

async fn mcp_fake() -> Result<String, Box<dyn std::error::Error>> {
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
                let (head, len) = loop {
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
                let req: Value = serde_json::from_slice(&buf[head..head + len]).unwrap_or_default();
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
                    _ => None,
                };
                let (status, body) = match (req.get("id"), result) {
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
                let _ = sock.shutdown().await;
            });
        }
    });
    Ok(url)
}

fn mcp_cfg(c: &mut Config, url: &str) {
    c.mcp.push(plasma_mcp::ServerCfg {
        name: "ping".into(),
        transport: plasma_mcp::Transport::Http {
            url: format!("{url}?key=sekret"),
            headers: vec![("Authorization".into(), "Bearer sekret".into())],
        },
        tools: None,
        timeout: Duration::from_secs(10),
    });
    c.mcp.push(plasma_mcp::ServerCfg {
        name: "gone".into(),
        transport: plasma_mcp::Transport::Stdio {
            command: "/nonexistent/mcp-server".into(),
            args: vec!["--token=sekret".into()],
            env: Vec::new(),
            cwd: None,
        },
        tools: None,
        timeout: Duration::from_secs(10),
    });
    c.mcp_off
        .push(("idle".into(), "set enabled = true to run it".into()));
}

async fn mcp_rows(
    h: &Harness,
    want: &str,
) -> Result<Vec<plasma_protocol::McpServer>, Box<dyn std::error::Error>> {
    for _ in 0..200 {
        let rows = h.client.mcp_servers(None).await?;
        if rows
            .iter()
            .find(|r| r.name == "ping")
            .is_some_and(|r| r.status.status == want)
            && rows
                .iter()
                .find(|r| r.name == "gone")
                .is_some_and(|r| r.status.status != "pending")
        {
            return Ok(rows);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("ping never became {want}").into())
}

#[tokio::test]
async fn mcp_login_and_logout_refuse_what_cannot_log_in_and_name_what_is_missing() -> Test {
    let url = mcp_fake().await?;
    let h = Harness::start_with(vec![], |c| mcp_cfg(c, &url)).await?;
    mcp_rows(&h, "connected").await?;
    let why = |e: plasma_protocol::Error| e.to_string();
    let none = h.client.mcp_login("nope", None).await.err().map(why);
    assert!(none.is_some_and(|e| e.contains("no mcp server named nope")));
    let stdio = h.client.mcp_login("gone", None).await.err().map(why);
    assert!(stdio.is_some_and(|e| e.contains("HTTP servers")));
    let fixed = h.client.mcp_login("ping", None).await.err().map(why);
    assert!(fixed.is_some_and(|e| e.contains("Authorization header")));
    assert!(h.client.mcp_logout("nope", None).await.is_err());
    h.client.mcp_logout("ping", None).await?;
    mcp_rows(&h, "connected").await?;
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn mcp_list_shows_connected_failed_and_disabled_servers_without_secrets() -> Test {
    let url = mcp_fake().await?;
    let h = Harness::start_with(vec![], |c| mcp_cfg(c, &url)).await?;
    let rows = mcp_rows(&h, "connected").await?;
    let by = |n: &str| rows.iter().find(|r| r.name == n);
    let ping = by("ping").ok_or("no ping")?;
    assert_eq!(ping.tools, Some(1));
    assert!(ping.tokens.is_some_and(|t| t > 0));
    assert_eq!(ping.tool_names, vec!["mcp__ping__echo".to_string()]);
    assert_eq!(
        ping.transport.as_deref(),
        url.strip_prefix("http://")
            .and_then(|u| u.split('/').next())
    );
    let gone = by("gone").ok_or("no gone")?;
    assert_eq!(gone.status.status, "failed");
    assert!(
        gone.status
            .error
            .as_deref()
            .is_some_and(|e| e.contains("cannot start"))
    );
    assert_eq!(gone.transport.as_deref(), Some("stdio mcp-server"));
    let idle = by("idle").ok_or("no idle")?;
    assert_eq!(idle.status.status, "disabled");
    assert_eq!(
        idle.status.error.as_deref(),
        Some("set enabled = true to run it")
    );
    let raw = serde_json::to_string(&json!(rows.iter().map(|r| &r.name).collect::<Vec<_>>()))?;
    assert!(!raw.contains("sekret"));
    let body = reqwest::Client::new()
        .get(format!("{}api/mcp", h.url))
        .basic_auth("plasma", Some("pw"))
        .send()
        .await?
        .text()
        .await?;
    assert!(!body.contains("sekret"), "{body}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn mcp_connect_and_disconnect_toggle_one_server_and_explain_what_cannot_be_toggled() -> Test {
    let url = mcp_fake().await?;
    let h = Harness::start_with(vec![], |c| mcp_cfg(c, &url)).await?;
    mcp_rows(&h, "connected").await?;
    h.client.mcp_connect(None, "ping", false).await?;
    let rows = h.client.mcp_servers(None).await?;
    let ping = rows.iter().find(|r| r.name == "ping").ok_or("no ping")?;
    assert_eq!(ping.status.status, "disabled");
    assert_eq!(ping.tools, Some(0));
    h.client.mcp_connect(None, "ping", true).await?;
    mcp_rows(&h, "connected").await?;

    let err = h
        .client
        .mcp_connect(None, "nope", true)
        .await
        .err()
        .ok_or("no error")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    let err = h
        .client
        .mcp_connect(None, "idle", true)
        .await
        .err()
        .ok_or("no error")?;
    assert!(err.to_string().contains("set enabled = true"), "{err}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_metadata_change_streams_as_session_updated() -> Test {
    let h = Harness::start(vec![]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let goal =
        json!({ "goal": { "text": "ship it", "status": "paused", "reason": "interrupted" } });
    h.client
        .update_session(
            &sid,
            &plasma_protocol::SessionUpdate {
                title: None,
                metadata: Some(goal.clone()),
            },
        )
        .await?;
    let seen = until(&mut ev, "session.updated").await?;
    let hit = seen.last().ok_or("no event")?;
    assert_eq!(hit.data["sessionID"], json!(sid));
    assert_eq!(hit.data["metadata"], goal);
    Ok(())
}
