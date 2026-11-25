//! The Rust server driven through the TUI's own protocol client: every
//! response and event below is decoded by `plasma-protocol` types.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use plasma_kernel::{Config, Kernel};
use plasma_protocol::sse::{EventClient, EventSource};
use plasma_protocol::{
    Client, CommandRequest, Endpoint, Event, FormAnswer, FormValue, MessageListQuery, ModelRef,
    PermissionReply, PromptFile, PromptRequest, SessionCreateRequest, SessionMessage,
    SessionUpdate, SkillSettingsPatch,
};
use plasma_provider::{Auth, Effort, Model, Provider, Reasoning, Wire};
use plasma_server::Opts;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
const WAIT: Duration = Duration::from_secs(10);

struct Script {
    head: Option<String>,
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
        head: None,
        chunks,
        hang: false,
    }
}

fn tool(id: &str, name: &str, args: Value) -> Script {
    tools(&[(id, name, args)])
}

fn tools(calls: &[(&str, &str, Value)]) -> Script {
    let calls: Vec<_> = calls.iter().enumerate().map(|(i, (id, name, args))| {
        json!({"index":i,"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}})
    }).collect();
    Script {
        head: None,
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":calls}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn hang(t: &str) -> Script {
    Script {
        head: None,
        chunks: vec![chunk(
            json!({"choices":[{"index":0,"delta":{"content":t}}]}),
        )],
        hang: true,
    }
}

const FAILURE_BODY_MARKER: &str = "loopback-provider-private-body";

fn http_failure(status: u16, retry_after_secs: u64) -> Script {
    let body = json!({
        "error": {
            "message": format!("Bearer {FAILURE_BODY_MARKER} {}", "x".repeat(10_000)),
        },
    })
    .to_string();
    Script {
        head: Some(format!(
            "HTTP/1.1 {status} Failure\r\ncontent-type: application/json\r\n\
             retry-after: {retry_after_secs}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )),
        chunks: vec![body],
        hang: false,
    }
}

type Bodies = Arc<Mutex<Vec<String>>>;

/// Serves one script per request and records each request body.
async fn provider(scripts: Vec<Script>, bodies: Bodies) -> std::io::Result<String> {
    gated_provider(scripts, bodies, None).await
}

async fn gated_provider(
    scripts: Vec<Script>,
    bodies: Bodies,
    release: Option<CancellationToken>,
) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    tokio::spawn(async move {
        for s in scripts {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let Some(body) = read_request(&mut sock).await else {
                return;
            };
            if let Ok(mut b) = bodies.lock() {
                b.push(body);
            }
            let head = s.head.as_deref().unwrap_or(SSE_HEAD);
            if sock.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            for c in s.chunks {
                if sock.write_all(c.as_bytes()).await.is_err() {
                    return;
                }
            }
            let _ = sock.flush().await;
            if s.hang {
                let release = release.clone();
                tokio::spawn(async move {
                    if let Some(release) = release {
                        release.cancelled().await;
                        for c in text(&[]).chunks {
                            if sock.write_all(c.as_bytes()).await.is_err() {
                                return;
                            }
                        }
                        let _ = sock.shutdown().await;
                    } else {
                        let _sock = sock;
                        tokio::time::sleep(Duration::from_secs(3600)).await;
                    }
                });
            } else {
                let _ = sock.shutdown().await;
            }
        }
    });
    Ok(url)
}

/// Reads one HTTP request and returns its body.
async fn read_request(sock: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = sock.read(&mut tmp).await.ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&tmp[..n]);
        let t = String::from_utf8_lossy(&buf).to_string();
        let Some(end) = t.find("\r\n\r\n") else {
            continue;
        };
        let len = t[..end]
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .and_then(|v| v.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        if buf.len() >= end + 4 + len {
            return Some(String::from_utf8_lossy(&buf[end + 4..]).into_owned());
        }
    }
}

struct Harness {
    tmp: tempfile::TempDir,
    bodies: Bodies,
    work: std::path::PathBuf,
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
        Self::start_seeded(scripts, tune, |_, _| Ok(())).await
    }

    async fn start_seeded(
        scripts: Vec<Script>,
        tune: impl FnOnce(&mut Config),
        seed: impl FnOnce(&std::path::Path, &std::path::Path) -> Test,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let bodies = Bodies::default();
        let provider = Provider {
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
        Self::boot_with_store(
            vec![provider],
            Some("fake/m"),
            Default::default(),
            bodies,
            tune,
            seed,
        )
        .await
    }

    async fn boot(
        providers: Vec<Provider>,
        model: Option<&str>,
        oauth: plasma_provider::OAuth,
        bodies: Bodies,
        tune: impl FnOnce(&mut Config),
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::boot_with_store(providers, model, oauth, bodies, tune, |_, _| Ok(())).await
    }

    async fn boot_with_store(
        providers: Vec<Provider>,
        model: Option<&str>,
        oauth: plasma_provider::OAuth,
        bodies: Bodies,
        tune: impl FnOnce(&mut Config),
        seed: impl FnOnce(&std::path::Path, &std::path::Path) -> Test,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&work)?;
        let mut cfg = Config::new(providers, tmp.path().join("creds"));
        cfg.model = model.map(Into::into);
        cfg.skill_load = skill_dir;
        tune(&mut cfg);
        seed(&tmp.path().join("data"), &work)?;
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
                model: model.map(Into::into),
                config: Some(tmp.path().join("config.toml")),
                providers: tmp.path().join("cells"),
                oauth,
                clients,
            },
            stop.clone(),
        ));
        let endpoint = Endpoint::parse(&url)?.with_password("pw");
        Ok(Self {
            client: Client::new(endpoint.clone())?,
            tmp,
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
                    id: Some(id.into()),
                    delivery: None,
                },
            )
            .await?;
        Ok(())
    }

    fn requests(&self) -> usize {
        self.bodies.lock().map_or(0, |b| b.len())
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

/// Skills the test wrote under `<location>`, with a home directory of its own
/// in place of the user's.
fn skill_dir(cwd: &std::path::Path) -> plasma_kernel::skills::Scan {
    plasma_kernel::skills::scan(&cwd.join("home"), cwd)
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

async fn status(
    h: &Harness,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(u16, Value), Box<dyn std::error::Error>> {
    let mut req = reqwest::Client::new()
        .request(method, format!("{}{path}", h.url))
        .basic_auth("plasma", Some("pw"));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await?;
    let code = res.status().as_u16();
    let text = res.text().await?;
    Ok((code, serde_json::from_str(&text).unwrap_or(Value::Null)))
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
async fn a_prompt_streams_and_finishes_through_the_protocol_client() -> Test {
    let h = Harness::start(vec![text(&["hel", "lo"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "hi").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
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
    let sessions = h.client.sessions(&Default::default()).await?;
    assert_eq!(sessions.data[0].tokens.output, 3.0);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signed_reasoning_stream_matches_retained_history() -> Test {
    use futures_util::FutureExt;
    use std::panic::{AssertUnwindSafe, resume_unwind};

    const SIG_A: &str = "sig-a";
    const SIG_B: &str = "sig-b";
    const REDACTED: &str = "opaque";
    let assert_public = |surface: &str, wire: &[u8]| {
        for private in [
            SIG_A,
            SIG_B,
            REDACTED,
            "\"signature\"",
            "\"redacted_thinking\"",
        ] {
            let marker = private.as_bytes();
            assert!(
                !wire.windows(marker.len()).any(|bytes| bytes == marker),
                "{surface} exposed {private:?}"
            );
        }
    };

    // Same signed/redacted/signed sequence as the kernel provider replay test.
    let think = |index: u32, text: &str, signature: &str| {
        [
            json!({"type":"content_block_start","index":index,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":index,"delta":{"type":"thinking_delta","thinking":text}}),
            json!({"type":"content_block_delta","index":index,"delta":{"type":"signature_delta","signature":signature}}),
            json!({"type":"content_block_stop","index":index}),
        ]
    };
    let mut frames = vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":9,"output_tokens":1}}}),
    ];
    frames.extend(think(0, "first", SIG_A));
    frames.extend([
        json!({"type":"content_block_start","index":1,"content_block":{"type":"redacted_thinking","data":REDACTED}}),
        json!({"type":"content_block_stop","index":1}),
    ]);
    frames.extend(think(2, "second", SIG_B));
    frames.extend([
        json!({"type":"content_block_start","index":3,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":3,"delta":{"type":"text_delta","text":"done"}}),
        json!({"type":"content_block_stop","index":3}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}),
        json!({"type":"message_stop"}),
    ]);
    let script = Script {
        head: None,
        chunks: frames.into_iter().map(chunk).collect(),
        hang: false,
    };
    let bodies = Bodies::default();
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::Anthropic,
        base_url: provider(vec![script], Arc::clone(&bodies)).await?,
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let h = Harness::boot(
        vec![provider],
        Some("fake/m"),
        Default::default(),
        bodies,
        |_| {},
    )
    .await?;

    let result = AssertUnwindSafe(assert_reasoning_stream_matches_retained_history(
        &h,
        assert_public,
    ))
    .catch_unwind()
    .await;
    h.shutdown().await;
    match result {
        Ok(result) => result,
        Err(panic) => resume_unwind(panic),
    }
}

async fn assert_reasoning_stream_matches_retained_history(
    h: &Harness,
    assert_public: impl Fn(&str, &[u8]),
) -> Test {
    let sid = h.session().await?;
    let http = reqwest::Client::builder().no_proxy().build()?;

    // Inspect wire JSON before protocol decoding can discard unknown fields.
    let response = http
        .get(format!("{}api/event", h.url))
        .basic_auth("plasma", Some("pw"))
        .send()
        .await?
        .error_for_status()?;
    let mut stream = response.bytes_stream();
    let mut decoder = plasma_protocol::sse::SseDecoder::new();
    let live = tokio::time::timeout(WAIT, async {
        let mut seen = Vec::new();
        let mut terminal = None;
        while let Some(bytes) = stream.next().await {
            let mut idle = false;
            for frame in decoder.push(&bytes?) {
                let plasma_protocol::sse::Frame::Data(data) = frame else {
                    continue;
                };
                assert_public("SSE", data.as_bytes());
                let event: Event = serde_json::from_str(&data)?;
                if event.event_type == "server.connected" {
                    h.prompt(&sid, "reasoning-parity", "go").await?;
                } else if event.data["sessionID"] == sid {
                    match event.event_type.as_str() {
                        "session.execution.succeeded"
                        | "session.execution.failed"
                        | "session.execution.interrupted" => {
                            assert!(
                                terminal.replace(event.event_type).is_none(),
                                "multiple terminal events for {sid}"
                            );
                        }
                        "session.idle" => idle = true,
                        kind if kind.starts_with("session.reasoning.") => seen.push(event),
                        _ => {}
                    }
                }
            }
            if idle {
                assert_eq!(terminal.as_deref(), Some("session.execution.succeeded"));
                return Ok::<_, Box<dyn std::error::Error>>(seen);
            }
        }
        Err("SSE closed before the reasoning session went idle".into())
    })
    .await??;
    drop(stream);

    let response = http
        .get(format!("{}api/session/{sid}/message", h.url))
        .basic_auth("plasma", Some("pw"))
        .send()
        .await?;
    let code = response.status().as_u16();
    let body = response.bytes().await?;
    assert_public("HTTP history", &body);
    assert_eq!(code, 200);
    let page: Value = serde_json::from_slice(&body)?;
    let assistant = &page["data"][0];
    assert_eq!(assistant["type"], "assistant");
    let mid = assistant["id"].as_str().ok_or("missing assistant ID")?;
    assert!(live.iter().all(|e| e.data["assistantMessageID"] == mid));

    // Ends come from persistence, so compare each family in observed order
    // without assuming an end is emitted before the next live start.
    let mut streaming = Vec::new();
    let mut ended = Vec::new();
    for event in &live {
        let ordinal = event.data["ordinal"]
            .as_u64()
            .ok_or("missing reasoning ordinal")?;
        match event.event_type.as_str() {
            "session.reasoning.started" => streaming.push(("start", ordinal, None)),
            "session.reasoning.delta" => {
                streaming.push(("delta", ordinal, event.data["delta"].as_str()));
            }
            "session.reasoning.ended" => {
                let text = event.data["text"]
                    .as_str()
                    .ok_or("missing reasoning end text")?;
                ended.push((ordinal, text));
            }
            other => return Err(format!("unexpected reasoning event: {other}").into()),
        }
    }
    assert_eq!(
        streaming,
        [
            ("start", 0, None),
            ("delta", 0, Some("first")),
            ("start", 1, None),
            ("delta", 1, Some("second")),
        ]
    );
    assert_eq!(ended, [(0, "first"), (1, "second")]);

    let history = assistant["content"]
        .as_array()
        .ok_or("missing assistant content")?
        .iter()
        .filter(|part| part["type"] == "reasoning")
        .enumerate()
        .map(|(ordinal, part)| {
            // Dense history uses the visible position as its implicit ordinal.
            assert!(
                part.get("ordinal").is_none(),
                "unexpected dense history ordinal: {part}"
            );
            part["text"]
                .as_str()
                .map(|text| (ordinal as u64, text))
                .ok_or("missing retained reasoning text")
        })
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(history, ended);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_http_failures_preserve_public_cause_and_finalize_once() -> Test {
    use plasma_kernel::kind;
    use plasma_protocol::{FailureCause, FailureKind};

    for (status, requests, retryable) in [(400, 1, false), (429, 9, true)] {
        let h = Harness::start((0..requests).map(|_| http_failure(status, 0)).collect()).await?;
        let sid = h.session().await?;
        let cursor = h
            .kernel
            .reader()
            .await?
            .aggregate(&sid)?
            .iter()
            .find(|e| e.kind == plasma_store::kind::SESSION_CREATED)
            .ok_or("missing pre-prompt session event")?
            .stream_seq;
        let mut ev = h.events().await?;
        let request_id = "provider-http-failure";
        h.prompt(&sid, request_id, "go").await?;

        let seen = tokio::time::timeout(WAIT, async {
            let mut seen = until(&mut ev, "session.idle").await?;
            assert_eq!(
                seen.last().ok_or("missing idle event")?.data["sessionID"],
                sid
            );

            // Read through a later durable event, not just the first idle frame.
            let marker = json!({ "providerFailureReplayBarrier": status });
            h.client
                .update_session(
                    &sid,
                    &SessionUpdate {
                        title: None,
                        metadata: Some(marker.clone()),
                    },
                )
                .await?;
            let tail = until(&mut ev, "session.updated").await?;
            let boundary = tail.last().ok_or("missing stream boundary")?;
            assert_eq!(boundary.data["sessionID"], sid);
            assert_eq!(boundary.data["metadata"], marker);
            seen.extend(tail);
            Ok::<_, Box<dyn std::error::Error>>(seen)
        })
        .await??;

        let receipt = h
            .client
            .input(&sid, request_id)
            .await?
            .ok_or("missing input receipt")?;
        assert_eq!(receipt.session_id, sid);
        assert_eq!(receipt.state, plasma_protocol::InputState::Consumed);
        let turn = receipt.turn_id.as_deref().ok_or("missing receipt turn")?;
        let reader = h.kernel.reader().await?;
        assert_eq!(
            reader.session(&sid)?.val.ok_or("missing session")?.status,
            "idle"
        );
        let stored = reader.aggregate(&sid)?;
        drop(reader);
        for e in &stored {
            assert!(
                !e.data.to_string().contains(FAILURE_BODY_MARKER),
                "HTTP {status}: provider body leaked into durable {}",
                e.kind
            );
        }
        let steps: Vec<_> = stored
            .iter()
            .filter(|e| e.kind == kind::STEP_FAILED)
            .collect();
        let turns: Vec<_> = stored
            .iter()
            .filter(|e| e.kind == kind::TURN_FINISHED)
            .collect();
        let ([step], [finished]) = (steps.as_slice(), turns.as_slice()) else {
            return Err(format!(
                "HTTP {status}: expected one durable failed step and terminal turn"
            )
            .into());
        };
        assert_eq!(step.data["turn_id"], turn);
        assert_eq!(finished.data["turn_id"], turn);
        assert_eq!(finished.data["reason"], "failed");
        assert!(!stored.iter().any(|e| e.kind == kind::STEP_FINISHED));
        assert_eq!(
            stored
                .iter()
                .filter(|e| e.kind == kind::STEP_RETRYING)
                .count(),
            requests - 1
        );
        assert_eq!(h.bodies.lock().map_err(|e| e.to_string())?.len(), requests);

        let mut failed_steps = Vec::new();
        let mut terminals = Vec::new();
        let mut idle = 0;
        let mut idle_status = 0;
        for e in &seen {
            if e.data["sessionID"] != sid {
                continue;
            }
            assert!(!e.data.to_string().contains(FAILURE_BODY_MARKER));
            match e.event_type.as_str() {
                "session.step.failed" => failed_steps.push(e),
                "session.step.ended" => {
                    return Err(format!("HTTP {status}: unexpected successful step").into());
                }
                "session.execution.failed"
                | "session.execution.succeeded"
                | "session.execution.interrupted" => terminals.push(e),
                "session.idle" => idle += 1,
                "session.status" if e.data["status"]["type"] == "idle" => idle_status += 1,
                _ => {}
            }
        }
        let ([public_step], [terminal]) = (failed_steps.as_slice(), terminals.as_slice()) else {
            return Err(format!(
                "HTTP {status}: expected one public failed step and terminal turn"
            )
            .into());
        };
        assert_eq!(idle, 1);
        assert_eq!(idle_status, 1);
        assert_eq!(terminal.event_type, "session.execution.failed");
        assert_eq!(terminal.data["turnID"], turn);

        // The public step has no turnID; its durable source supplies the turn.
        let message_id = step.data["message_id"]
            .as_str()
            .ok_or("missing durable step message ID")?;
        assert_eq!(public_step.data["assistantMessageID"], message_id);

        let expected = FailureCause {
            kind: FailureKind::Provider,
            message: format!("provider returned HTTP {status}"),
            status: Some(status),
            retryable,
        };
        for (public, durable) in [(*public_step, *step), (*terminal, *finished)] {
            assert_eq!(public.id, format!("{}:0", durable.id));
            assert_eq!(
                serde_json::from_value::<FailureCause>(public.data["cause"].clone())?,
                expected
            );
            assert_eq!(public.data["cause"], durable.data["cause"]);
            assert_eq!(public.data["cause"], json!(expected));
            assert_eq!(public.data["recoverable"], durable.data["retryable"]);
            assert_eq!(public.data["recoverable"], retryable);
            assert_eq!(durable.data["error"], expected.message);
        }
        assert_eq!(public_step.data["error"]["message"], expected.message);
        assert_eq!(terminal.data["error"], expected.message);

        let boundary = seen.last().ok_or("missing live replay boundary")?;
        let replayed = tokio::time::timeout(WAIT, async {
            let response = reqwest::Client::new()
                .get(format!("{}api/event", h.url))
                .basic_auth("plasma", Some("pw"))
                .header("Last-Event-ID", cursor.to_string())
                .send()
                .await?
                .error_for_status()?;
            let mut stream = response.bytes_stream();
            let mut decoder = plasma_protocol::sse::SseDecoder::new();
            let mut failures = Vec::new();
            while let Some(chunk) = stream.next().await {
                for decoded in decoder.push(&chunk?) {
                    let plasma_protocol::sse::Frame::Data(data) = decoded else {
                        continue;
                    };
                    let event: Event = serde_json::from_str(&data)?;
                    if event.data["sessionID"] != sid {
                        continue;
                    }
                    assert!(!data.contains(FAILURE_BODY_MARKER));
                    if event.id == boundary.id {
                        assert_eq!(event.event_type, boundary.event_type);
                        assert_eq!(event.data, boundary.data);
                        return Ok::<_, Box<dyn std::error::Error>>(failures);
                    }
                    if matches!(
                        event.event_type.as_str(),
                        "session.step.failed"
                            | "session.step.ended"
                            | "session.execution.failed"
                            | "session.execution.succeeded"
                            | "session.execution.interrupted"
                    ) {
                        failures.push(event);
                    }
                }
            }
            Err("replay ended before the metadata boundary".into())
        })
        .await??;

        assert_eq!(replayed.len(), 2, "HTTP {status}: replayed failure count");
        for (replay, live) in replayed.iter().zip([*public_step, *terminal]) {
            assert_eq!(replay.id, live.id);
            assert_eq!(replay.event_type, live.event_type);
            assert_eq!(replay.data, live.data);
        }
        h.shutdown().await;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupt_during_provider_retry_backoff_finalizes_once() -> Test {
    use plasma_kernel::kind;

    // Keep the provider listening so an unexpected second request is recorded.
    let h = Harness::start(vec![http_failure(429, 60), text(&["unexpected retry"])]).await?;
    let sid = h.session().await?;
    let mut ev = h.events().await?;
    let request_id = "interrupt-provider-retry";
    h.prompt(&sid, request_id, "go").await?;

    let seen = tokio::time::timeout(WAIT, async {
        let mut seen = Vec::new();
        loop {
            let e = ev.next().await?;
            let retry = e.event_type == "session.status"
                && e.data["sessionID"] == sid
                && e.data["status"]["type"] == "retry";
            if retry {
                assert_eq!(e.data["status"]["attempt"], 1);
                assert_eq!(e.data["status"]["wait"], 60_000);
            }
            seen.push(e);
            if retry {
                break;
            }
        }
        assert!(h.client.interrupt(&sid).await?.interrupted);
        seen.extend(until(&mut ev, "session.idle").await?);

        // Read past idle to catch duplicate or conflicting terminal events.
        let marker = json!({ "providerRetryInterruptBarrier": true });
        h.client
            .update_session(
                &sid,
                &SessionUpdate {
                    title: None,
                    metadata: Some(marker.clone()),
                },
            )
            .await?;
        let tail = until(&mut ev, "session.updated").await?;
        let boundary = tail.last().ok_or("missing stream boundary")?;
        assert_eq!(boundary.data["sessionID"], sid);
        assert_eq!(boundary.data["metadata"], marker);
        seen.extend(tail);
        Ok::<_, Box<dyn std::error::Error>>(seen)
    })
    .await??;

    let mut terminals = Vec::new();
    let mut idle = 0;
    for e in seen.iter().filter(|e| e.data["sessionID"] == sid) {
        match e.event_type.as_str() {
            "session.execution.failed"
            | "session.execution.succeeded"
            | "session.execution.interrupted" => terminals.push(e),
            "session.idle" => idle += 1,
            _ => {}
        }
    }
    let [terminal] = terminals.as_slice() else {
        return Err(format!("expected one public terminal, got {}", terminals.len()).into());
    };
    assert_eq!(terminal.event_type, "session.execution.interrupted");
    assert!(terminal.data.get("cause").is_none());
    assert!(terminal.data.get("error").is_none());
    assert_eq!(idle, 1);
    assert_eq!(h.bodies.lock().map_err(|e| e.to_string())?.len(), 1);

    let receipt = h
        .client
        .input(&sid, request_id)
        .await?
        .ok_or("missing input receipt")?;
    let turn = receipt.turn_id.as_deref().ok_or("missing receipt turn")?;
    assert_eq!(terminal.data["turnID"], turn);
    let reader = h.kernel.reader().await?;
    assert_eq!(
        reader.session(&sid)?.val.ok_or("missing session")?.status,
        "idle"
    );
    let stored = reader.aggregate(&sid)?;
    drop(reader);
    let retry_message = seen
        .iter()
        .find(|e| {
            e.event_type == "session.status"
                && e.data["sessionID"] == sid
                && e.data["status"]["type"] == "retry"
        })
        .and_then(|e| e.data["status"]["messageID"].as_str())
        .filter(|id| !id.is_empty())
        .ok_or("missing retry message ID")?;
    let attempts: Vec<_> = stored
        .iter()
        .filter(|e| e.kind == "step.provider.started")
        .map(|e| e.data["message_id"].as_str())
        .collect();
    assert_eq!(attempts, [Some(retry_message)]);
    let mut turns = stored.iter().filter(|e| e.kind == kind::TURN_FINISHED);
    let finished = turns.next().ok_or("missing durable terminal turn")?;
    assert!(turns.next().is_none(), "duplicate durable terminal turn");
    assert_eq!(finished.data["turn_id"], turn);
    assert_eq!(finished.data["reason"], "interrupted");
    assert_eq!(finished.data["by"], "user");
    assert!(finished.data.get("cause").is_none());
    assert!(finished.data.get("error").is_none());
    assert_eq!(terminal.id, format!("{}:0", finished.id));
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn prompt_preflight_rejects_unknown_session_and_model_provider() -> Test {
    use plasma_protocol::Error;

    const SID: &str = "ses_unavailable_default";
    const MISSING: &str = "ses_missing";
    const DEFAULT_MODEL: &str = "missing-fixture-cell/m";
    const UNKNOWN_SESSION_REQUEST: &str = "unknown-session-prompt";
    const UNKNOWN_PROVIDER_REQUEST: &str = "unknown-cell-prompt";

    let h = Harness::boot_with_store(
        vec![],
        Some(DEFAULT_MODEL),
        Default::default(),
        Bodies::default(),
        |_| {},
        |data, work| {
            // Public creation validates the default. Seed an unused legacy
            // session so startup pins the configured default without resolving it.
            let mut store = plasma_store::Store::open(data)?;
            store.append(vec![plasma_store::NewEvent {
                id: "unavailable-default-session-created".into(),
                aggregate_id: SID.into(),
                kind: plasma_store::kind::SESSION_CREATED.into(),
                version: 1,
                data: json!({"title": "Unavailable default", "directory": work}),
            }])?;
            Ok(())
        },
    )
    .await?;

    let reader = h.kernel.reader().await?;
    let session = reader.session(SID)?.val.ok_or("missing fixture session")?;
    assert_eq!(session.model.as_deref(), Some(DEFAULT_MODEL));
    let before = reader.aggregate(SID)?;

    let prompt = |id: &str| PromptRequest {
        text: "hello".into(),
        files: vec![],
        id: Some(id.into()),
        delivery: None,
    };
    let unknown_session = h
        .client
        .prompt(MISSING, &prompt(UNKNOWN_SESSION_REQUEST))
        .await;
    assert!(
        matches!(&unknown_session, Err(Error::NotFound(message))
            if message == &format!("unknown session {MISSING}")),
        "unexpected prompt response: {unknown_session:?}"
    );
    let unknown_provider = h
        .client
        .prompt(SID, &prompt(UNKNOWN_PROVIDER_REQUEST))
        .await;
    assert!(
        matches!(&unknown_provider, Err(Error::Rejected { status: 400, message })
            if message == "unknown provider `missing-fixture-cell`: install its cell or pick another model"),
        "unexpected prompt response: {unknown_provider:?}"
    );

    assert!(matches!(
        h.client.input(MISSING, UNKNOWN_SESSION_REQUEST).await,
        Err(Error::NotFound(message)) if message == format!("unknown session {MISSING}")
    ));
    assert_eq!(h.client.input(SID, UNKNOWN_PROVIDER_REQUEST).await?, None);

    // The receipt route's 404 alone cannot rule out orphan durable events.
    let reader = h.kernel.reader().await?;
    assert!(reader.aggregate(MISSING)?.is_empty());
    let after = reader.aggregate(SID)?;
    assert!(
        !after
            .iter()
            .any(|event| event.kind == "step.provider.started"),
        "rejected prompt dispatched to a provider"
    );
    assert_eq!(
        after, before,
        "prompt preflight must not append session events"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_grant_answered_over_http_covers_new_sessions() -> Test {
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
    let other = h.session().await?;
    h.prompt(&first, "p1", "write").await?;
    until(&mut ev, "permission.asked").await?;
    let open = h.client.permissions(&first).await?;
    assert_eq!(open.len(), 1);
    let err = h
        .client
        .reply_permission(&other, &open[0].id, PermissionReply::Once, None)
        .await
        .err()
        .ok_or("another session's path answered the request")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    let path = format!("api/session/{first}/permission/{}/reply", open[0].id);
    let body = json!({ "decision": "always", "scope": "project" });
    let (code, _) = status(&h, Method::POST, &path, Some(body)).await?;
    assert_eq!(code, 204);
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    assert!(types(&seen).contains(&"permission.replied"));
    assert_eq!(std::fs::read_to_string(h.work.join("b.txt"))?, "x");
    assert!(h.client.permissions(&first).await?.is_empty());

    let second = h.session().await?;
    h.prompt(&second, "p2", "write").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    assert!(!types(&seen).contains(&"permission.asked"));
    assert_eq!(std::fs::read_to_string(h.work.join("b.txt"))?, "z");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_prompt_is_cancelled_and_interrupt_stops_the_turn() -> Test {
    let h = Harness::start(vec![hang("partial")]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "go").await?;
    until(&mut ev, "session.text.delta").await?;
    assert_eq!(h.client.active_sessions().await?, vec![sid.clone()]);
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
    assert!(!h.client.interrupt(&sid).await?.interrupted);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_tools_publish_before_the_first_call_finishes() -> Test {
    parallel_tools(false).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupting_parallel_tools_leaves_completed_calls_intact() -> Test {
    parallel_tools(true).await
}

async fn parallel_tools(interrupt: bool) -> Test {
    let release = CancellationToken::new();
    let _release_on_exit = release.clone().drop_guard();
    let bodies = Bodies::default();
    let url = gated_provider(
        vec![
            tools(&[
                (
                    "slow",
                    "agent",
                    json!({"description":"held", "prompt":"Wait for the gate"}),
                ),
                (
                    "fast",
                    "agent",
                    json!({"description":"fast", "prompt":"Finish immediately", "model":"fast/m"}),
                ),
            ]),
            hang("held child started"),
            text(&["parent done"]),
        ],
        Arc::clone(&bodies),
        Some(release.clone()),
    )
    .await?;
    let fast = provider(vec![text(&["fast child done"])], Bodies::default()).await?;
    let provider = |name: &str, base_url| Provider {
        name: name.into(),
        wire: Wire::OpenaiChat,
        base_url,
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let h = Harness::boot(
        vec![provider("slow", url), provider("fast", fast)],
        Some("slow/m"),
        Default::default(),
        bodies,
        |cfg| cfg.rules.set_yolo(true),
    )
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    // Unattended runs keep foreground children attached, even past the grace period.
    h.kernel
        .set_metadata(&sid, json!({"stem":"replay"}))
        .await?;
    h.prompt(&sid, "p1", "run both agents").await?;
    let mut terminals = Vec::new();
    let mut child_terminals = Vec::new();
    let mut slow_started = false;
    let mut fast_finished = false;
    let mut parent_done = false;
    let mut acted = false;
    tokio::time::timeout(WAIT, async {
        while !parent_done {
            let e = ev.next().await?;
            if e.event_type == "task.updated" && e.data["task"]["parentID"] == sid {
                let t = &e.data["task"];
                if matches!(t["status"].as_str(), Some("completed" | "cancelled" | "failed")) {
                    fast_finished |= t["title"] == "fast" && t["status"] == "completed";
                    child_terminals.push((t["title"].clone(), t["status"].clone()));
                }
            }
            slow_started |= e.event_type == "session.text.delta" && e.data["delta"] == "held child started";
            if e.data["sessionID"] == sid {
                match e.event_type.as_str() {
                    "session.tool.success" | "session.tool.failed" => terminals.push((e.data["id"].clone(), e.event_type)),
                    "session.execution.succeeded" if !interrupt => parent_done = true,
                    "session.execution.interrupted" if interrupt => parent_done = true,
                    _ => {}
                }
            }
            if slow_started && fast_finished && !terminals.is_empty() && !acted {
                assert_eq!(terminals, [(json!("fast"), "session.tool.success".into())]);
                assert_eq!(tool_terminals(&h, &sid).await?, [(json!("fast"), json!("completed"))]);
                acted = true;
                if interrupt {
                    assert!(h.client.interrupt(&sid).await?.interrupted);
                } else {
                    release.cancel();
                }
            }
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    }).await.map_err(|_| format!("no parent completion: slow started={slow_started}, fast task finished={fast_finished}, parent tool terminals={terminals:?}"))??;
    assert_eq!(
        terminals,
        [
            (json!("fast"), "session.tool.success".into()),
            (
                json!("slow"),
                if interrupt {
                    "session.tool.failed"
                } else {
                    "session.tool.success"
                }
                .into()
            ),
        ]
    );
    assert_eq!(
        child_terminals,
        [
            (json!("fast"), json!("completed")),
            (
                json!("held"),
                json!(if interrupt { "cancelled" } else { "completed" })
            ),
        ]
    );
    assert_eq!(
        tool_terminals(&h, &sid).await?,
        [
            (json!("fast"), json!("completed")),
            (
                json!("slow"),
                json!(if interrupt { "error" } else { "completed" })
            )
        ]
    );
    if !interrupt {
        let body: Value = serde_json::from_str(&h.last_body())?;
        let ids: Vec<_> = body["messages"]
            .as_array()
            .ok_or("missing provider messages")?
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["tool_call_id"].clone())
            .collect();
        assert_eq!(ids, [json!("slow"), json!("fast")]);
    }
    h.shutdown().await;
    Ok(())
}

async fn tool_terminals(
    h: &Harness,
    sid: &str,
) -> Result<Vec<(Value, Value)>, Box<dyn std::error::Error>> {
    Ok(h.kernel
        .reader()
        .await?
        .aggregate(sid)?
        .into_iter()
        .filter(|e| e.kind == "message.part.updated")
        .filter_map(|e| {
            let p = &e.data["data"];
            matches!(p["status"].as_str(), Some("completed" | "error"))
                .then(|| (p["call_id"].clone(), p["status"].clone()))
        })
        .collect())
}

/// `(id, type)` of each frame until a reset arrives or the stream is quiet.
async fn frames(
    res: reqwest::Response,
) -> Result<Vec<(Option<i64>, String)>, Box<dyn std::error::Error>> {
    let mut body = res.bytes_stream();
    let mut buf = String::new();
    let mut out = Vec::new();
    while let Ok(b) = tokio::time::timeout(Duration::from_millis(500), body.next()).await {
        buf.push_str(&String::from_utf8_lossy(&b.ok_or("stream ended")??));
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
            let reset = t == "stream.reset";
            out.push((id, t));
            if reset {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

async fn tail(h: &Harness, query: &str) -> Result<reqwest::Response, Box<dyn std::error::Error>> {
    Ok(reqwest::Client::new()
        .get(format!("{}api/event{query}", h.url))
        .basic_auth("plasma", Some("pw"))
        .send()
        .await?)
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

    let got = frames(tail(&h, &format!("?after={mid}")).await?).await?;
    assert_eq!(got[0].1, "server.connected");
    let seqs: Vec<i64> = got.iter().filter_map(|f| f.0).collect();
    assert!(seqs.iter().all(|s| *s > mid && *s <= head), "{seqs:?}");
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");
    assert_eq!(seqs.last(), Some(&finished), "{seqs:?}");
    let types: Vec<&str> = got.iter().map(|f| f.1.as_str()).collect();
    let starts = types
        .iter()
        .filter(|t| **t == "session.execution.started")
        .count();
    assert_eq!(starts, 1, "{types:?}");
    assert!(
        !types.contains(&"session.text.delta"),
        "live deltas are never replayed"
    );

    let reset = frames(tail(&h, &format!("?after={}", head + 1000)).await?).await?;
    assert_eq!(reset.last().map(|f| f.1.as_str()), Some("stream.reset"));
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
    let res = tail(&h, "").await?;
    h.prompt(&sid, "p1", "go").await?;
    h.client.wait_idle(&sid).await?;
    let got = frames(res).await?;
    let deltas = got.iter().filter(|f| f.1 == "session.text.delta").count();
    let reset = got.iter().any(|f| f.1 == "stream.reset");
    assert!(
        deltas == n || reset,
        "{deltas} of {n} deltas arrived without a stream.reset"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workflow_runs_its_agents_as_subagents_and_streams_its_run() -> Test {
    let h = Harness::start(vec![text(&["alpha"]), text(&["{\"n\": 2}"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let defs = h.client.workflow_definitions(&sid).await?;
    assert!(defs.iter().any(|d| d.name == "ultra"));

    let script = "export const meta = { name: 'pair', description: 'two agents', phases: [{ title: 'Go' }] }\nphase('Go')\nconst a = await agent('first')\nconst b = await agent('count', { schema: { type: 'object', required: ['n'], properties: { n: { type: 'number' } } } })\nreturn { a, n: b.n }";
    h.client
        .start_workflow(
            &sid,
            &plasma_protocol::WorkflowStartRequest {
                workflow: "pair".into(),
                input: None,
                args: None,
                script: Some(script.into()),
                path: None,
                digest: None,
            },
        )
        .await?;
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.run.updated" {
            let r: plasma_protocol::WorkflowRun = serde_json::from_value(e.data["run"].clone())?;
            if r.status == plasma_protocol::WorkflowStatus::Completed {
                assert_eq!(r.result, Some(json!({ "a": "alpha", "n": 2 })));
                break;
            }
        }
    }

    let tasks = h.client.tasks(&sid).await?;
    assert_eq!(tasks.len(), 2);
    assert!(tasks.iter().all(|t| t.result.is_some()));
    assert_eq!(h.client.workflows(&sid).await?.len(), 1);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saving_a_workflow_copies_its_source_and_passes_args() -> Test {
    use plasma_protocol::{WorkflowSaveRequest, WorkflowStartRequest, WorkflowStatus};

    let h = Harness::start(Vec::new()).await?;
    let mut events = h.events().await?;
    let sid = h.session().await?;
    let script = "export const meta = { name: 'original', description: 'Echo arguments', phases: [] }\nreturn { args }";
    let dir = h.work.join(".plasma/workflows");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("original.js");
    std::fs::write(&path, script)?;
    let original = h
        .client
        .start_workflow(
            &sid,
            &WorkflowStartRequest {
                workflow: "original".into(),
                input: None,
                args: None,
                script: None,
                path: None,
                digest: None,
            },
        )
        .await?;
    std::fs::remove_file(path)?;
    let request = WorkflowSaveRequest {
        name: "echo-arguments".into(),
        scope: "project",
        overwrite: false,
    };
    let saved = h.client.save_workflow(&original.id, &request).await?;
    assert_eq!(saved.name, request.name);
    assert_eq!(saved.description.as_deref(), Some("Echo arguments"));
    assert!(
        h.client
            .workflow_definitions(&sid)
            .await?
            .iter()
            .any(|d| d.name == saved.name)
    );
    let source = h.client.workflow_script(&sid, &saved.name).await?;
    assert!(source.script.contains("return { args }"));
    assert!(matches!(
        h.client.save_workflow(&original.id, &request).await,
        Err(plasma_protocol::Error::Conflict(_))
    ));
    assert_eq!(
        h.client.workflow_script(&sid, &saved.name).await?.digest,
        source.digest
    );

    for (args, expected) in [
        (
            Some(json!({ "list": [1, true, null] })),
            json!({ "list": [1, true, null] }),
        ),
        (Some(Value::Null), Value::Null),
        (None, json!("fallback")),
    ] {
        let run = h
            .client
            .start_workflow(
                &sid,
                &WorkflowStartRequest {
                    workflow: saved.name.clone(),
                    input: Some("fallback".into()),
                    args,
                    script: None,
                    path: None,
                    digest: Some(source.digest.clone()),
                },
            )
            .await?;
        assert_eq!(run.workflow, saved.name);
        tokio::time::timeout(WAIT, async {
            loop {
                let event = events.next().await?;
                if event.event_type != "workflow.run.updated" || event.data["run"]["id"] != run.id {
                    continue;
                }
                let observed: plasma_protocol::WorkflowRun =
                    serde_json::from_value(event.data["run"].clone())?;
                assert_ne!(
                    observed.status,
                    WorkflowStatus::Failed,
                    "{:?}",
                    observed.error
                );
                if observed.status == WorkflowStatus::Completed {
                    assert_eq!(observed.result, Some(json!({ "args": expected })));
                    return Ok::<_, Box<dyn std::error::Error>>(());
                }
            }
        })
        .await??;
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn workflow_skip_resolves_a_running_agent_to_null_over_http() -> Test {
    use plasma_protocol::{WorkflowRun, WorkflowStatus, WorkflowStepState};

    // The first agent hangs mid-stream until it is skipped; the next one answers.
    let h = Harness::start(vec![hang("stuck"), text(&["after"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let run = h.client.start_workflow(&sid, &plasma_protocol::WorkflowStartRequest {
        workflow: "skip".into(),
        input: None,
        args: None,
        script: Some("export const meta = { name: 'skip', description: 'skip one agent', phases: [] }\nconst a = await agent('skip me')\nconst b = await agent('after')\nreturn { a, b }".into()),
        path: None,
        digest: None,
    }).await?;
    let step = tokio::time::timeout(WAIT, async {
        loop {
            let d = h.client.workflow(&run.id).await?;
            if let Some(s) = d
                .steps
                .into_iter()
                .find(|s| s.state == WorkflowStepState::Running)
            {
                return Ok::<_, plasma_protocol::Error>(s);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "the agent never started")??;
    eventually("the agent reaches the provider", || async {
        Ok(h.requests() >= 1)
    })
    .await?;

    let skipped = h.client.skip_workflow_step(&run.id, &step.id).await?;
    assert_eq!(skipped.skipped, Some(true));
    assert_eq!(skipped.state, WorkflowStepState::Cancelled);
    assert_eq!(skipped.result, None);
    assert!(
        h.client
            .skip_workflow_step(&run.id, &step.id)
            .await
            .is_err()
    );
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.run.updated" {
            let updated: WorkflowRun = serde_json::from_value(e.data["run"].clone())?;
            if updated.id == run.id && updated.status == WorkflowStatus::Completed {
                assert_eq!(updated.result, Some(json!({ "a": null, "b": "after" })));
                break;
            }
        }
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn workflow_restart_replaces_one_running_agent_over_http() -> Test {
    use plasma_protocol::{WorkflowRun, WorkflowStatus, WorkflowStepState};

    // Both agents hang mid-stream; the restarted attempt then answers.
    let h = Harness::start(vec![hang("stuck"), hang("stuck"), text(&["again"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let run = h.client.start_workflow(&sid, &plasma_protocol::WorkflowStartRequest {
        workflow: "pair".into(),
        input: None,
        args: None,
        script: Some("export const meta = { name: 'pair', description: 'two agents', phases: [] }\nconst [a, b] = await parallel([() => agent('skip me'), () => agent('restart me')])\nreturn { a, b }".into()),
        path: None,
        digest: None,
    }).await?;
    let running = tokio::time::timeout(WAIT, async {
        loop {
            let d = h.client.workflow(&run.id).await?;
            if d.steps.len() == 2 && d.steps.iter().all(|s| s.task_id.is_some()) {
                return Ok::<_, plasma_protocol::Error>(d);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "running agents never reported their tasks")??;
    eventually("both agents reach the provider", || async {
        Ok(h.requests() >= 2)
    })
    .await?;
    let by_title = |t: &str| {
        running
            .steps
            .iter()
            .find(|s| {
                s.input.as_ref().is_some_and(|i| i.to_string().contains(t)) || s.title.contains(t)
            })
            .cloned()
            .ok_or_else(|| format!("no step for {t}: {:?}", running.steps))
    };
    let skip = by_title("skip me")?;
    let again = by_title("restart me")?;
    let old_task = again.task_id.clone().ok_or("no task")?;

    let skipped = h.client.skip_workflow_step(&run.id, &skip.id).await?;
    assert_eq!(skipped.skipped, Some(true));
    assert_eq!(skipped.state, WorkflowStepState::Cancelled);
    assert_eq!(skipped.task_id, skip.task_id);
    let restarted = h.client.restart_task(&old_task).await?;
    assert_ne!(restarted.id, old_task);
    assert_eq!(restarted.parent_id, sid);
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.run.updated" {
            let updated: WorkflowRun = serde_json::from_value(e.data["run"].clone())?;
            if updated.id == run.id && updated.status == WorkflowStatus::Completed {
                assert_eq!(updated.result, Some(json!({ "a": null, "b": "again" })));
                break;
            }
        }
    }
    let done = h.client.workflow(&run.id).await?;
    let step = |id: &str| {
        done.steps
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or("no step")
    };
    assert_eq!(step(&skip.id)?.attempt, 1.0);
    assert_eq!(step(&again.id)?.attempt, 2.0);
    assert_eq!(
        step(&again.id)?.task_id.as_deref(),
        Some(restarted.id.as_str())
    );
    assert_eq!(h.client.tasks(&sid).await?.len(), 3);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn workflow_retry_streams_running_attempt_before_completion() -> Test {
    use plasma_protocol::{WorkflowRun, WorkflowStatus, WorkflowStep, WorkflowStepState};

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let retry_url = format!("http://{}/v1", listener.local_addr()?);
    let (fail, failed) = tokio::sync::oneshot::channel();
    let (finish, finished) = tokio::sync::oneshot::channel();
    let replay = tokio::spawn(async move {
        let success = format!("{SSE_HEAD}{}", text(&["retried"]).chunks.concat());
        for (gate, response) in [
            (
                failed,
                "HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    .to_owned(),
            ),
            (finished, success),
        ] {
            let (mut sock, _) = listener.accept().await?;
            read_request(&mut sock)
                .await
                .ok_or_else(|| std::io::Error::other("missing request"))?;
            gate.await.map_err(std::io::Error::other)?;
            sock.write_all(response.as_bytes()).await?;
            sock.shutdown().await?;
        }
        Ok::<_, std::io::Error>(())
    });
    let bodies = Bodies::default();
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: provider(
            vec![text(&["kept"]), text(&["noted"]), text(&["noted"])],
            Arc::clone(&bodies),
        )
        .await?,
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let retry_provider = Provider {
        name: "retry".into(),
        base_url: retry_url,
        ..provider.clone()
    };
    let h = Harness::boot(
        vec![provider, retry_provider],
        Some("fake/m"),
        Default::default(),
        bodies,
        |_| {},
    )
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let run = h.client.start_workflow(&sid, &plasma_protocol::WorkflowStartRequest {
        workflow: "retry".into(),
        input: None,
        args: None,
        script: Some("export const meta = { name: 'retry', description: 'retry an agent', phases: [] }\nconst a = await agent('sibling'); const b = await agent('retry target', { model: 'retry/m' }); return { a, b }".into()),
        path: None,
        digest: None,
    }).await?;
    let initial = loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.step.updated" {
            let step: WorkflowStep = serde_json::from_value(e.data["step"].clone())?;
            if step.run_id == run.id
                && step.model.as_deref() == Some("retry/m")
                && step.state == WorkflowStepState::Running
            {
                break step;
            }
        }
    };
    tokio::time::sleep(Duration::from_millis(10)).await;
    fail.send(()).map_err(|_| "failure gate closed")?;
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.run.updated" {
            let updated: WorkflowRun = serde_json::from_value(e.data["run"].clone())?;
            if updated.id == run.id && updated.status == WorkflowStatus::Failed {
                break;
            }
        }
    }
    let failed = h.client.workflow(&run.id).await?;
    let sibling = failed
        .steps
        .iter()
        .find(|s| s.id != initial.id)
        .ok_or("missing sibling")?;
    assert_eq!(sibling.state, WorkflowStepState::Completed);
    let failed_step = failed
        .steps
        .iter()
        .find(|s| s.id == initial.id)
        .ok_or("missing failed step")?;
    assert_eq!(failed_step.state, WorkflowStepState::Failed);
    assert!(failed_step.time.updated > initial.time.updated);
    tokio::time::sleep(Duration::from_millis(10)).await;
    h.client.retry_workflow(&run.id).await?;
    let mut run_updated = None;
    let retried = loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.run.updated" {
            let updated: WorkflowRun = serde_json::from_value(e.data["run"].clone())?;
            if updated.id == run.id {
                assert_ne!(updated.status, WorkflowStatus::Completed);
                run_updated = Some(updated.time.updated);
            }
        } else if e.event_type == "workflow.step.updated" {
            let step: WorkflowStep = serde_json::from_value(e.data["step"].clone())?;
            if step.run_id == run.id
                && step.id == initial.id
                && step.attempt == 2.0
                && step.state == WorkflowStepState::Running
            {
                break step;
            }
        }
    };
    assert_eq!(Some(retried.time.updated), run_updated);
    assert_eq!(retried.time.started, Some(retried.time.updated));
    assert!(retried.time.updated > failed_step.time.updated);
    assert_eq!(retried.time.created, initial.time.created);
    assert_eq!(retried.time.completed, None);
    assert_eq!(retried.error, None);
    let running = h.client.workflow(&run.id).await?;
    assert_eq!(running.run.status, WorkflowStatus::Running);
    assert_eq!(running.steps.len(), 2);
    finish.send(()).map_err(|_| "completion gate closed")?;
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "workflow.run.updated" {
            let updated: WorkflowRun = serde_json::from_value(e.data["run"].clone())?;
            if updated.id == run.id && updated.status == WorkflowStatus::Completed {
                assert_eq!(updated.result, Some(json!({ "a": "kept", "b": "retried" })));
                break;
            }
        }
    }
    let completed = h.client.workflow(&run.id).await?;
    for step in [&running.steps[0], &completed.steps[0]] {
        assert_eq!(step.id, sibling.id);
        assert_eq!(step.state, sibling.state);
        assert_eq!(step.attempt, sibling.attempt);
        assert_eq!(step.task_id, sibling.task_id);
        assert_eq!(step.result, sibling.result);
        assert_eq!(step.time.created, sibling.time.created);
        assert_eq!(step.time.updated, sibling.time.updated);
        assert_eq!(step.time.started, sibling.time.started);
        assert_eq!(step.time.completed, sibling.time.completed);
    }
    replay.await??;
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_moves_relative_to_its_directory_and_a_missing_one_is_flagged() -> Test {
    let h = Harness::start(Vec::new()).await?;
    std::fs::create_dir_all(h.work.join("sub"))?;
    let here = h.session().await?;
    let there = h.session().await?;
    h.client.move_session(&there, "sub").await?;
    assert_eq!(
        h.client.session(&there).await?.location.directory,
        std::fs::canonicalize(h.work.join("sub"))?.to_string_lossy()
    );
    let err = h
        .client
        .move_session(&there, "missing")
        .await
        .err()
        .ok_or("moved to a missing directory")?;
    assert!(err.message().contains("not a directory"), "{err}");
    std::fs::remove_dir_all(h.work.join("sub"))?;
    let page = h.client.sessions(&Default::default()).await?;
    let missing = |id: &str| page.data.iter().find(|s| s.id == id).map(|s| s.missing);
    assert_eq!((missing(&here), missing(&there)), (Some(false), Some(true)));
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attached_files_reach_the_model_and_a_missing_one_is_rejected() -> Test {
    let h = Harness::start(vec![text(&["ok"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    std::fs::write(h.work.join("notes.txt"), "remember the milk")?;
    let send = |name: &str, id: &str| {
        let path = h.work.join(name);
        let file = PromptFile::local(&path.to_string_lossy(), name, 5, 6 + name.len());
        let req = PromptRequest {
            text: format!("read @{name}"),
            files: file.into_iter().collect(),
            id: Some(id.into()),
            delivery: None,
        };
        let client = &h.client;
        let sid = sid.clone();
        async move { client.prompt(&sid, &req).await }
    };
    send("notes.txt", "p1").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let body = h.last_body();
    assert!(
        body.contains("remember the milk") && body.contains("notes.txt"),
        "{body}"
    );
    let err = send("gone.txt", "p2")
        .await
        .err()
        .ok_or("a missing attachment was accepted")?;
    assert!(err.message().contains("cannot read"), "{err}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_attached_file_with_a_plus_in_its_name_is_read() -> Test {
    let h = Harness::start(vec![text(&["ok"])]).await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let path = h.work.join("c++ notes.txt");
    std::fs::write(&path, "plus survives")?;
    let file = PromptFile::local(&path.to_string_lossy(), "c++ notes.txt", 5, 19);
    let req = PromptRequest {
        text: "read @c++ notes.txt".into(),
        files: file.into_iter().collect(),
        id: Some("p1".into()),
        delivery: None,
    };
    h.client.prompt(&sid, &req).await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let body = h.last_body();
    assert!(body.contains("plus survives"), "{body}");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn model_listing_refreshes_when_a_gateway_adds_a_model() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}/v1", listener.local_addr()?);
    let ids = Arc::new(Mutex::new(vec!["gpt-6.1-sol"]));
    let offered = Arc::clone(&ids);
    let server = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            if read_request(&mut sock).await.is_none() {
                continue;
            }
            let data: Vec<_> = offered
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .map(|id| json!({"id": id}))
                .collect();
            let body = json!({"data": data}).to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(reply.as_bytes()).await;
        }
    });
    let provider = Provider {
        name: "varco".into(),
        wire: Wire::OpenaiChat,
        base_url,
        auth: Auth::None,
        headers: Vec::new(),
        models: Vec::new(),
        reasoning: Reasoning::default(),
    };
    let h = Harness::boot(
        vec![provider],
        None,
        Default::default(),
        Bodies::default(),
        |_| {},
    )
    .await?;
    assert_eq!(h.client.models(None).await?.len(), 1);
    ids.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push("gpt-6.2-sol");
    let models = h.client.models(None).await?;
    assert!(models.iter().any(|m| m.model_id == "gpt-6.2-sol"));
    let sid = h.session().await?;
    let picked = ModelRef {
        id: "gpt-6.2-sol".into(),
        provider_id: "varco".into(),
        variant: None,
    };
    h.client
        .select_model(&plasma_protocol::ModelSelectionUpdate {
            session_id: Some(sid.clone()),
            model: Some(picked.clone()),
            effort: None,
        })
        .await?;
    assert_eq!(
        h.client.session(&sid).await?.model,
        Some(ModelRef {
            variant: Some("high".into()),
            ..picked
        })
    );
    h.shutdown().await;
    server.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switching_models_changes_the_next_provider_request() -> Test {
    let h = Harness::start_with(vec![text(&["one"]), text(&["two"])], |cfg| {
        cfg.providers[0].models.push(Model {
            id: "gpt-6.2-sol".into(),
            wire: Some(Wire::OpenaiChat),
            ..Model::default()
        });
    })
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "first").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let first: Value = serde_json::from_str(&h.last_body())?;
    assert_eq!(first["model"], "m");
    h.client
        .select_model(&plasma_protocol::ModelSelectionUpdate {
            session_id: Some(sid.clone()),
            model: Some(ModelRef {
                id: "gpt-6.2-sol".into(),
                provider_id: "fake".into(),
                variant: None,
            }),
            effort: None,
        })
        .await?;
    h.prompt(&sid, "p2", "second").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let second: Value = serde_json::from_str(&h.last_body())?;
    assert_eq!(second["model"], "gpt-6.2-sol");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn effort_is_a_model_variant_and_delivery_picks_steer_or_queue() -> Test {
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
    eventually("the request", || async { Ok(!h.last_body().is_empty()) }).await?;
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
        assert_eq!(
            (code, v["data"]["delivery"].as_str()),
            (200, Some(want)),
            "{v}"
        );
    }
    let bad = json!({ "text": "c", "delivery": "later" });
    assert_eq!(status(&h, Method::POST, &path, Some(bad)).await?.0, 400);
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn gpt_5_2_pro_catalog_lists_only_supported_effort_variants() -> Test {
    let h = Harness::start_with(vec![], |cfg| {
        let provider = &mut cfg.providers[0];
        provider.wire = Wire::OpenaiResponses;
        provider.models.extend(
            ["gpt-5.2", "gpt-5.2-pro", "gpt-5.2-pro-2025-12-11"]
                .into_iter()
                .map(|id| Model {
                    id: id.into(),
                    ..Model::default()
                }),
        );
    })
    .await?;
    let models = h.client.models(None).await?;
    for (id, expected) in [
        ("gpt-5.2", &["none", "low", "medium", "high", "xhigh"][..]),
        ("gpt-5.2-pro", &["medium", "high", "xhigh"][..]),
        ("gpt-5.2-pro-2025-12-11", &["medium", "high", "xhigh"][..]),
    ] {
        let model = models.iter().find(|m| m.id == id).ok_or(id)?;
        let variants: Vec<_> = model.variants.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(variants, expected, "{id}");
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_credentials_and_malformed_requests_are_rejected() -> Test {
    let h = Harness::start(vec![text(&["one"])]).await?;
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
    let mut ev = h.events().await?;
    let a = h.session().await?;
    let b = h.session().await?;
    h.prompt(&a, "p1", "first").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    let (pa, pb) = (
        format!("api/session/{a}/prompt"),
        format!("api/session/{b}/prompt"),
    );
    let dup = json!({ "text": "changed", "id": "p1" });
    let (_, v) = status(&h, Method::POST, &pa, Some(dup.clone())).await?;
    assert_eq!(v["data"]["payload"]["text"], "first", "{v}");

    let msgs = format!("api/session/{a}/message");
    for (m, path, body, want) in [
        (Method::POST, pb, Some(dup), 409),
        (
            Method::POST,
            "api/session/ses_nope/interrupt".into(),
            None,
            404,
        ),
        (Method::GET, "api/session/ses_nope/task".into(), None, 404),
        (Method::GET, format!("{msgs}?limit=abc"), None, 400),
        (Method::GET, format!("{msgs}?cursor=zzz"), None, 400),
        (Method::GET, "api/event?after=abc".into(), None, 400),
        (
            Method::POST,
            "api/session".into(),
            Some(json!({ "id": "ses_custom" })),
            400,
        ),
        (
            Method::POST,
            "api/session".into(),
            Some(json!({ "id": a })),
            200,
        ),
    ] {
        assert_eq!(status(&h, m, &path, body).await?.0, want, "{path}");
    }
    let missing = json!({ "location": { "directory": "/nonexistent/x" } });
    assert_eq!(
        status(&h, Method::POST, "api/session", Some(missing))
            .await?
            .0,
        400
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_event_streams_are_counted_and_metadata_streams_as_session_updated() -> Test {
    let mut h = Harness::start(Vec::new()).await?;
    let mut ev = h.events().await?;
    let other = h.events().await?;
    tokio::time::timeout(WAIT, h.clients.wait_for(|n| *n == 2)).await??;
    drop(other);
    tokio::time::timeout(WAIT, h.clients.wait_for(|n| *n == 1)).await??;

    let sid = h.session().await?;
    let goal = json!({ "goal": { "text": "ship it", "status": "paused" } });
    let update = SessionUpdate {
        title: None,
        metadata: Some(goal.clone()),
    };
    h.client.update_session(&sid, &update).await?;
    let seen = until(&mut ev, "session.updated").await?;
    let hit = seen.last().ok_or("no event")?;
    assert_eq!(hit.data["sessionID"], json!(sid));
    assert_eq!(hit.data["metadata"], goal);
    h.shutdown().await;
    Ok(())
}

/// Answers every request with the same JSON body.
async fn json_server(path: &str, body: Value) -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}{path}", listener.local_addr()?);
    let body = body.to_string();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 8192];
            let _ = sock.read(&mut buf).await;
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
async fn chatgpt_logs_in_through_the_browser_callback() -> Test {
    let chatgpt = plasma_provider::builtins()
        .into_iter()
        .find(|c| c.auth == Auth::ChatGpt)
        .ok_or("no chatgpt cell")?;
    let port = TcpListener::bind("127.0.0.1:0").await?.local_addr()?.port();
    let token = json!({ "access_token": "acc", "refresh_token": "ref", "expires_in": 3600 });
    let oauth = plasma_provider::OAuth {
        token_url: json_server("/oauth/token", token).await?,
        redirect: format!("http://localhost:{port}/auth/callback"),
        ..plasma_provider::OAuth::default()
    };
    let h = Harness::boot(
        vec![chatgpt.clone()],
        None,
        oauth,
        Bodies::default(),
        |_| {},
    )
    .await?;
    let (client, id) = (&h.client, chatgpt.name.as_str());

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
        .ok_or("no state")?;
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

    assert!(h.tmp.path().join("creds/chatgpt.toml").is_file());
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_or_a_custom_provider_logs_in_and_lists_its_models() -> Test {
    let base = json_server("/v1", json!({ "data": [{ "id": "m1" }] })).await?;
    let provider = |name: &str, auth: Auth| Provider {
        name: name.into(),
        wire: Wire::OpenaiChat,
        base_url: base.clone(),
        auth,
        headers: Vec::new(),
        models: Vec::new(),
        reasoning: Reasoning::default(),
    };
    let keyed = provider(
        "keyed",
        Auth::Key {
            env: "PLASMA_TEST_UNSET_KEY".into(),
            header: None,
        },
    );
    let providers = vec![keyed, provider("ollama", Auth::None)];
    let h = Harness::boot(
        providers,
        None,
        Default::default(),
        Bodies::default(),
        |_| {},
    )
    .await?;
    let creds = h.tmp.path().join("creds");
    let client = &h.client;
    let slugs = || async {
        Ok::<_, plasma_protocol::Error>(
            client
                .models(None)
                .await?
                .into_iter()
                .map(|m| format!("{}/{}", m.provider_id, m.model_id))
                .collect::<Vec<_>>(),
        )
    };

    let list = client.integrations(None).await?;
    let kinds: Vec<(&str, &str)> = list
        .iter()
        .map(|i| (i.id.as_str(), i.methods[0].kind.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [("keyed", "key"), ("custom", "custom")],
        "a cell without auth needs no login"
    );
    assert_eq!(
        slugs().await?,
        ["ollama/m1"],
        "a keyed cell lists once it has a key"
    );
    client.connect_key(None, "keyed", "sk-k").await?;
    assert_eq!(std::fs::read_to_string(creds.join("keyed"))?, "sk-k");
    assert!(client.connect_key(None, "ollama", "k").await.is_err());

    let bad = client.connect_custom(None, "Bad Name", &base, None).await;
    assert!(bad.is_err());
    client
        .connect_custom(None, "box", &base, Some("sk-box"))
        .await?;
    assert!(h.tmp.path().join("cells/box/cell.toml").is_file());
    assert_eq!(std::fs::read_to_string(creds.join("box"))?, "sk-box");
    assert_eq!(slugs().await?, ["keyed/m1", "ollama/m1", "box/m1"]);
    h.shutdown().await;
    Ok(())
}

async fn mcp_fake() -> Result<String, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let Some(body) = read_request(&mut sock).await else {
                    return;
                };
                let req: Value = serde_json::from_str(&body).unwrap_or_default();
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

async fn mcp_rows(
    h: &Harness,
) -> Result<Vec<plasma_protocol::McpServer>, Box<dyn std::error::Error>> {
    for _ in 0..200 {
        let rows = h.client.mcp_servers(None).await?;
        let of = |n: &str| {
            rows.iter()
                .find(|r| r.name == n)
                .map(|r| r.status.status.as_str())
        };
        if of("ping") == Some("connected") && of("gone").is_some_and(|s| s != "pending") {
            return Ok(rows);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("ping never connected".into())
}

#[tokio::test]
async fn mcp_servers_list_log_in_and_toggle_over_http_without_secrets() -> Test {
    let url = mcp_fake().await?;
    let h = Harness::start_with(vec![], |c| {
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
    })
    .await?;
    let rows = mcp_rows(&h).await?;
    let by = |n: &str| rows.iter().find(|r| r.name == n);
    let ping = by("ping").ok_or("no ping")?;
    assert_eq!(ping.tool_names, vec!["mcp__ping__echo".to_string()]);
    assert!(ping.tokens.is_some_and(|t| t > 0));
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
    let (_, body) = status(&h, Method::GET, "api/mcp", None).await?;
    assert!(!body.to_string().contains("sekret"), "{body}");

    let why = |e: Option<plasma_protocol::Error>| e.map(|e| e.to_string()).unwrap_or_default();
    assert!(why(h.client.mcp_login("nope", None).await.err()).contains("no mcp server named nope"));
    assert!(why(h.client.mcp_login("gone", None).await.err()).contains("HTTP servers"));
    assert!(why(h.client.mcp_login("ping", None).await.err()).contains("Authorization header"));
    assert!(h.client.mcp_logout("nope", None).await.is_err());
    h.client.mcp_logout("ping", None).await?;

    h.client.mcp_connect(None, "ping", false).await?;
    let rows = h.client.mcp_servers(None).await?;
    let ping = rows.iter().find(|r| r.name == "ping").ok_or("no ping")?;
    assert_eq!(
        (ping.status.status.as_str(), ping.tools),
        ("disabled", Some(0))
    );
    h.client.mcp_connect(None, "ping", true).await?;
    mcp_rows(&h).await?;
    let err = h
        .client
        .mcp_connect(None, "nope", true)
        .await
        .err()
        .ok_or("no error")?;
    assert!(matches!(err, plasma_protocol::Error::NotFound(_)), "{err}");
    assert!(
        why(h.client.mcp_connect(None, "idle", true).await.err()).contains("set enabled = true")
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn skills_list_run_by_slash_and_turn_off_over_http() -> Test {
    let h = Harness::start(vec![text(&["reviewed"])]).await?;
    std::fs::create_dir_all(h.work.join(".plasma/commands"))?;
    std::fs::write(
        h.work.join(".plasma/commands/ship.md"),
        "---\ndescription: Ship it\nargs: \"[version]\"\n---\nShip $0.",
    )?;
    for (file, text) in [
        (".plasma/skills/kit/SKILL.md", "Kit."),
        (
            ".plasma/skills/kit/commands/go.md",
            "---\nargument-hint: \"[where]\"\n---\nGo.",
        ),
        (
            ".plasma/skills/agent-only/SKILL.md",
            "---\nuser-invocable: false\n---\nOnly the model.",
        ),
    ] {
        let file = h.work.join(file);
        std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;
        std::fs::write(file, text)?;
    }
    let commands = h.client.commands(None).await?;
    let names: Vec<&str> = commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["review", "init", "kit", "ship", "kit:go", "go"]);
    assert_eq!(commands[0].args.as_deref(), Some("[commit|branch|pr]"));
    assert_eq!(commands[5].args.as_deref(), Some("[where]"));
    let skills = h.client.skills(None).await?;
    let scopes: Vec<Option<&str>> = skills.iter().map(|s| s.scope.as_deref()).collect();
    assert_eq!(
        scopes,
        [
            Some("bundled"),
            Some("bundled"),
            Some("bundled"),
            Some("project"),
            Some("project"),
            Some("project"),
            Some("plugin")
        ]
    );
    let agent = &skills[3];
    assert_eq!(
        (agent.name.as_str(), agent.user_invocable),
        ("agent-only", false)
    );
    assert!(agent.autoinvoke);
    assert_eq!(skills[6].plugin.as_deref(), Some("kit"));
    assert_eq!(skills[6].args.as_deref(), Some("[where]"));
    assert!(skills[0].user_invocable && !skills[0].autoinvoke);

    let mut ev = h.events().await?;
    let sid = h.session().await?;
    let run = |name: &str, text: &str| CommandRequest {
        name: name.into(),
        text: text.into(),
    };
    let missing = h.client.command(&sid, &run("nope", "")).await;
    assert!(
        matches!(missing, Err(plasma_protocol::Error::NotFound(_))),
        "{missing:?}"
    );
    h.client.command(&sid, &run("review", "HEAD~1")).await?;
    until(&mut ev, "skill.loading").await?;
    until(&mut ev, "skill.loaded").await?;
    until(&mut ev, "session.execution.succeeded").await?;
    assert!(h.last_body().contains("Input: HEAD~1"), "{}", h.last_body());
    let page = h
        .client
        .messages(&sid, &MessageListQuery::default())
        .await?;
    let SessionMessage::User(u) = &page.data[2] else {
        return Err("the oldest message is not the typed command".into());
    };
    assert_eq!(u.text, "/review HEAD~1");
    let SessionMessage::Synthetic(s) = &page.data[1] else {
        return Err("the expansion is not a synthetic message".into());
    };
    assert_eq!(s.description.as_deref(), Some("skill review"));
    assert_eq!(
        s.metadata.as_ref().and_then(|m| m["source"].as_str()),
        Some("skill")
    );

    let off = SkillSettingsPatch {
        enabled: Some(false),
        model: None,
    };
    let now = h.client.set_skill_settings(&off).await?;
    assert!(!now.enabled && now.model);
    assert_eq!(h.client.skill_settings().await?, now);
    assert!(h.client.commands(None).await?.is_empty());
    let file = std::fs::read_to_string(h.tmp.path().join("config.toml"))?;
    assert_eq!(file, "[skills]\nenabled = false\n");
    let refused = h.client.command(&sid, &run("review", "")).await;
    assert!(matches!(refused, Err(plasma_protocol::Error::NotFound(_))));
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn compaction_at_is_saved_applied_and_validated() -> Test {
    let h = Harness::start(vec![]).await?;
    assert!(h.client.set_compaction_at(40).await.is_err());
    assert!(h.client.set_compaction_at(100).await.is_err());
    let now = h.client.set_compaction_at(70).await?;
    assert_eq!(now.at, 70);
    assert_eq!(h.kernel.compaction_buffer(), plasma_kernel::Buffer::At(70));
    let file = std::fs::read_to_string(h.tmp.path().join("config.toml"))?;
    assert_eq!(file, "[compaction]\nat = \"70%\"\n");
    let cfg = h.client.config(None).await?;
    let info = cfg.iter().find_map(|e| match e {
        plasma_protocol::ConfigEntry::Document { info, .. } => info.compaction,
        _ => None,
    });
    assert_eq!(info.and_then(|c| c.at), Some(70));
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn mermaid_renders_through_the_protocol_and_falls_back() -> Test {
    let h = Harness::start(vec![]).await?;
    let source = "flowchart TD\nA[Start] --> B[End]";
    let unicode = h
        .client
        .render_mermaid(source, 80)
        .await?
        .ok_or("no unicode diagram")?;
    assert_eq!(unicode.kind, "flowchart");
    let text = unicode
        .lines
        .iter()
        .flatten()
        .map(|run| run.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Start") && text.contains("End"), "{text}");
    assert!(!text.is_ascii(), "{text}");
    let ascii = h
        .client
        .render_mermaid_with_glyphs(source, 80, true)
        .await?
        .ok_or("no ascii diagram")?;
    let text = ascii
        .lines
        .iter()
        .flatten()
        .map(|run| run.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.is_ascii(), "{text}");
    assert!(text.contains("Start") && text.contains("End"), "{text}");
    assert!(
        h.client
            .render_mermaid("pie\n  title Unsupported", 80)
            .await?
            .is_none()
    );
    assert!(h.client.render_mermaid(source, 1).await?.is_none());
    assert!(
        h.client
            .render_mermaid(&"x".repeat(2049), 80)
            .await?
            .is_none()
    );
    assert!(
        h.client
            .render_mermaid("graph TD\nA[\u{1b}[31m] --> B", 80)
            .await?
            .is_none()
    );
    let response = reqwest::Client::new()
        .post(format!("{}api/mermaid", h.url))
        .basic_auth("plasma", Some("pw"))
        .json(&json!({"source": source, "width": -1}))
        .send()
        .await?;
    assert_eq!(response.status(), 400);
    Ok(())
}

#[tokio::test]
async fn shell_rejects_missing_ambiguous_and_invalid_commands() -> Test {
    let h = Harness::start(vec![]).await?;
    let sid = h.session().await?;
    let client = reqwest::Client::new();
    for body in [
        json!({}),
        json!({"command": "printf foreground", "backgroundCommand": "printf background"}),
        json!({"command": null}),
        json!({"backgroundCommand": 1}),
        json!({"backgroundCommand": "  "}),
    ] {
        let response = client
            .post(format!("{}api/session/{sid}/shell", h.url))
            .basic_auth("plasma", Some("pw"))
            .json(&body)
            .send()
            .await?;
        assert_eq!(response.status(), 400, "{body}");
    }
    Ok(())
}

#[tokio::test]
async fn foreground_shell_executes_in_the_session_directory_over_http() -> Test {
    let h = Harness::start(vec![]).await?;
    let result = async {
        std::fs::write(h.work.join("shell-input"), "foreground-fixture\n")?;
        let sid = h.session().await?;
        let mut ev = h.events().await?;
        tokio::time::timeout(WAIT, h.client.shell(&sid, "cat ./shell-input")).await??;
        let e = tokio::time::timeout(WAIT, async {
            loop {
                let e = ev.next().await?;
                if e.data["sessionID"] == sid
                    && matches!(
                        e.event_type.as_str(),
                        "session.tool.success" | "session.tool.failed"
                    )
                {
                    break Ok::<_, Box<dyn std::error::Error>>(e);
                }
            }
        })
        .await??;
        Ok::<_, Box<dyn std::error::Error>>(e)
    }
    .await;
    h.shutdown().await;

    let e = result?;
    assert_eq!(e.event_type, "session.tool.success", "{}", e.data);
    let output = e.data["content"][0]["text"].as_str().unwrap_or_default();
    assert!(output.contains("foreground-fixture"), "{output}");
    assert!(output.contains("Exit code: 0"), "{output}");
    Ok(())
}

#[tokio::test]
async fn background_shell_executes_and_completes_its_task_over_http() -> Test {
    let h = Harness::start(vec![]).await?;
    let result = async {
        std::fs::write(h.work.join("shell-input"), "background-fixture\n")?;
        let sid = h.session().await?;
        let mut ev = h.events().await?;
        tokio::time::timeout(WAIT, h.client.user_shell(&sid, "cat ./shell-input", true)).await??;
        let task = tokio::time::timeout(WAIT, async {
            loop {
                let e = ev.next().await?;
                let task = &e.data["task"];
                if e.event_type == "task.updated"
                    && task["parentID"] == sid
                    && matches!(
                        task["status"].as_str(),
                        Some("completed" | "failed" | "cancelled")
                    )
                {
                    break Ok::<_, Box<dyn std::error::Error>>(task.clone());
                }
            }
        })
        .await??;
        Ok::<_, Box<dyn std::error::Error>>(task)
    }
    .await;
    h.shutdown().await;

    let task = result?;
    assert_eq!(task["kind"], "shell");
    assert_eq!(task["background"], true);
    assert_eq!(task["status"], "completed", "{task}");
    let output = task["result"].as_str().unwrap_or_default();
    assert!(output.starts_with("exit 0\n"), "{output}");
    assert!(output.contains("background-fixture"), "{output}");
    Ok(())
}

async fn shell_task_event(
    ev: &mut EventClient,
    sid: &str,
    matches_task: impl Fn(&Value) -> bool,
) -> Result<plasma_protocol::TaskInfo, Box<dyn std::error::Error>> {
    tokio::time::timeout(WAIT, async {
        loop {
            let e = ev.next().await?;
            let task = &e.data["task"];
            if e.event_type == "task.updated"
                && task["parentID"] == sid
                && task["kind"] == "shell"
                && matches_task(task)
            {
                return Ok(serde_json::from_value(task.clone())?);
            }
        }
    })
    .await?
}

#[tokio::test]
async fn background_shell_failure_and_log_tail_are_retrievable_over_http() -> Test {
    use plasma_protocol::TaskStatus;

    let h = Harness::start(vec![]).await?;
    let result = async {
        let sid = h.session().await?;
        let mut ev = h.events().await?;
        tokio::time::timeout(
            WAIT,
            h.client.user_shell(
                &sid,
                "printf 'shell-stdout\\n'; printf 'shell-stderr\\n' >&2; exit 7",
                true,
            ),
        )
        .await??;
        let terminal = shell_task_event(&mut ev, &sid, |task| {
            matches!(
                task["status"].as_str(),
                Some("failed" | "completed" | "cancelled")
            )
        })
        .await?;
        let task = tokio::time::timeout(WAIT, h.client.task(&terminal.id)).await??;
        assert_eq!(task.parent_id, sid);
        assert_eq!(task.kind.as_deref(), Some("shell"));
        assert!(task.background);
        assert_eq!(task.status, TaskStatus::Failed);
        assert_eq!(task.error.as_deref(), Some("exit 7"));
        let output = task.result.as_deref().ok_or("missing shell result")?;
        assert!(output.starts_with("exit 7\n"), "{output}");
        assert!(output.contains("shell-stdout"), "{output}");
        assert!(output.contains("shell-stderr"), "{output}");
        // The task API returns a tail and a path, not the full log bytes.
        assert!(
            output.lines().any(|line| {
                line.strip_prefix("full log: ")
                    .is_some_and(|path| path.ends_with(&format!("{}.log", task.id)))
            }),
            "{output}"
        );
        Ok(())
    }
    .await;
    h.shutdown().await;
    result
}

#[tokio::test]
async fn background_shell_cancellation_is_scoped_to_its_task_over_http() -> Test {
    use plasma_protocol::TaskStatus;

    let h = Harness::start(vec![]).await?;
    let result = async {
        let first = h.session().await?;
        let second = h.session().await?;
        let mut ev = h.events().await?;
        for sid in [&first, &second] {
            tokio::time::timeout(WAIT, h.client.user_shell(sid, "exec sleep 60", true)).await??;
        }
        let a = shell_task_event(&mut ev, &first, |task| task["status"] == "running").await?;
        let b = shell_task_event(&mut ev, &second, |task| task["status"] == "running").await?;
        assert_ne!(a.id, b.id);

        tokio::time::timeout(WAIT, h.client.cancel_task(&a.id)).await??;
        let cancelled = shell_task_event(&mut ev, &first, |task| {
            task["id"] == a.id && task["status"] == "cancelled"
        })
        .await?;
        assert_eq!(cancelled.error.as_deref(), Some("cancelled"));
        for (sid, id, expected) in [
            (&first, &a.id, TaskStatus::Cancelled),
            (&second, &b.id, TaskStatus::Running),
        ] {
            let tasks = tokio::time::timeout(WAIT, h.client.tasks(sid)).await??;
            assert_eq!(tasks.len(), 1, "{tasks:?}");
            assert_eq!(&tasks[0].id, id);
            assert_eq!(&tasks[0].parent_id, sid);
            assert_eq!(tasks[0].status, expected);
        }
        tokio::time::timeout(WAIT, h.client.cancel_task(&b.id)).await??;
        shell_task_event(&mut ev, &second, |task| {
            task["id"] == b.id && task["status"] == "cancelled"
        })
        .await?;
        Ok(())
    }
    .await;
    h.shutdown().await;
    result
}

#[tokio::test]
async fn a_full_session_queue_does_not_block_another_sessions_shell() -> Test {
    let h = Harness::start_with(vec![hang("holding the turn")], |cfg| cfg.queue = 1).await?;
    let result = async {
        let first = h.session().await?;
        let second = h.session().await?;
        let mut ev = h.events().await?;
        tokio::time::timeout(WAIT, h.prompt(&first, "active", "Hold this turn")).await??;
        until(&mut ev, "session.text.delta").await?;
        tokio::time::timeout(WAIT, h.prompt(&first, "waiting", "Queue this prompt")).await??;

        let request_id = "queue-overflow";
        let prompt = PromptRequest {
            text: "Reject this prompt".into(),
            files: Vec::new(),
            id: Some(request_id.into()),
            delivery: None,
        };
        let response = tokio::time::timeout(WAIT, h.client.prompt(&first, &prompt)).await?;
        assert!(
            matches!(&response, Err(plasma_protocol::Error::Conflict(message))
                if message == &format!("prompt queue is full for session {first}")),
            "unexpected prompt response: {response:?}"
        );
        assert_eq!(
            tokio::time::timeout(WAIT, h.client.input(&first, request_id)).await??,
            None
        );

        let (code, body) = tokio::time::timeout(
            WAIT,
            status(
                &h,
                Method::POST,
                &format!("api/session/{first}/shell"),
                Some(json!({"backgroundCommand": "printf blocked > shell-blocked"})),
            ),
        )
        .await??;
        assert_eq!(code, 409, "{body}");
        assert_eq!(
            body["message"],
            format!("prompt queue is full for session {first}"),
        );

        tokio::time::timeout(
            WAIT,
            h.client
                .user_shell(&second, "printf other-session-output", true),
        )
        .await??;
        let other = shell_task_event(&mut ev, &second, |task| {
            matches!(
                task["status"].as_str(),
                Some("completed" | "failed" | "cancelled")
            )
        })
        .await?;
        assert_eq!(other.status, plasma_protocol::TaskStatus::Completed);
        assert!(
            other
                .result
                .as_deref()
                .unwrap_or_default()
                .contains("other-session-output")
        );
        assert!(
            tokio::time::timeout(WAIT, h.client.tasks(&first))
                .await??
                .is_empty()
        );
        assert!(!h.work.join("shell-blocked").exists());

        tokio::time::timeout(WAIT, h.client.cancel_inbox(&first, "waiting")).await??;
        assert!(
            tokio::time::timeout(WAIT, h.client.interrupt(&first))
                .await??
                .interrupted
        );
        Ok(())
    }
    .await;
    h.shutdown().await;
    result
}

#[tokio::test]
#[allow(clippy::unwrap_used)]
async fn context_breakdown_matches_retained_request() -> Test {
    let h = Harness::start_with(
        vec![
            tool("read_1", "read", json!({"path":"sample.txt"})),
            tool("read_2", "read", json!({"path":"sample.txt"})),
            tool("shell_1", "shell", json!({"command":"printf shell-result"})),
            text(&["Finished"]),
            text(&["Next"]),
        ],
        |cfg| {
            cfg.hooks.clear();
            cfg.rules.set_yolo(true);
            cfg.system = Some("Context test instructions".into());
            cfg.providers[0].models[0].context = Some(100_000);
        },
    )
    .await?;
    std::fs::write(
        h.work.join("sample.txt"),
        "retained-file-content\n".repeat(100),
    )?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(
        &sid,
        "first",
        "Read the file twice and run the shell command.",
    )
    .await?;
    until(&mut ev, "session.idle").await?;
    let before = h.bodies.lock().map_err(|e| e.to_string())?.len();
    let context = h.client.context_breakdown(&sid).await?;
    assert!(context.estimated);
    assert_eq!(context.limit.context, 100_000);
    assert_eq!(
        context.total,
        context.categories.iter().map(|c| c.tokens).sum::<u64>()
    );
    for category in &context.categories {
        assert_eq!(
            category.tokens,
            category.items.iter().map(|i| i.tokens).sum::<u64>()
        );
    }
    let category = |name: &str| {
        context
            .categories
            .iter()
            .find(|c| c.category == name)
            .unwrap()
    };
    assert_eq!(category("files").items.len(), 2);
    assert!(
        category("files")
            .items
            .iter()
            .all(|i| i.label == "sample.txt")
    );
    assert_eq!(category("tool_results").items.len(), 1);
    assert_eq!(category("reasoning").tokens, 0);
    assert_eq!(h.bodies.lock().map_err(|e| e.to_string())?.len(), before);
    h.prompt(&sid, "next", "Continue").await?;
    until(&mut ev, "session.idle").await?;
    let body: Value = serde_json::from_str(&h.last_body())?;
    let estimate = |s: &str| s.len().div_ceil(4) as u64;
    assert_eq!(
        category("instructions").tokens,
        estimate(body["messages"][0]["content"].as_str().unwrap())
    );
    let tools = body["tools"].as_array().unwrap();
    let definitions: u64 = tools
        .iter()
        .map(|t| {
            let f = &t["function"];
            estimate(f["name"].as_str().unwrap())
                + estimate(f["description"].as_str().unwrap())
                + estimate(&f["parameters"].to_string())
        })
        .sum();
    assert_eq!(category("tool_definitions").tokens, definitions);
    let messages = body["messages"].as_array().unwrap();
    let outputs: Vec<_> = messages.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(outputs.len(), 3);
    assert!(
        outputs[1]["content"]
            .as_str()
            .unwrap()
            .starts_with("File unchanged since your read at step")
    );
    assert_eq!(
        category("files").tokens,
        outputs[..2]
            .iter()
            .map(|m| estimate(m["content"].as_str().unwrap()))
            .sum::<u64>()
    );
    assert_eq!(
        category("tool_results").tokens,
        estimate(outputs[2]["content"].as_str().unwrap())
    );
    let conversation: u64 = messages[1..messages.len() - 1]
        .iter()
        .filter(|m| m["role"] != "tool")
        .map(|m| {
            let text = m["content"].as_str().map_or(0, estimate);
            let calls: u64 = m["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    estimate(c["function"]["name"].as_str().unwrap())
                        + estimate(c["function"]["arguments"].as_str().unwrap())
                })
                .sum();
            text + calls
        })
        .sum();
    assert_eq!(category("conversation").tokens, conversation);
    assert_eq!(
        status(
            &h,
            Method::GET,
            "api/session/missing/context/breakdown",
            None
        )
        .await?
        .0,
        404
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_tools_match_the_model_visible_tools() -> Test {
    let h = Harness::start_with(
        vec![
            tool("insp_1", "session_inspect", json!({})),
            text(&["Done"]),
        ],
        |cfg| {
            cfg.hooks.clear();
            cfg.rules.set_yolo(true);
        },
    )
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "first", "Inspect the session.").await?;
    until(&mut ev, "session.idle").await?;
    let tools = h.client.session_tools(&sid).await?;
    assert!(!tools.tools.is_empty());
    assert!(tools.tools.iter().any(|t| t.name == "session_inspect"));
    assert!(
        tools
            .tools
            .iter()
            .all(|t| matches!(t.source.as_str(), "builtin" | "session" | "stems" | "mcp"))
    );
    assert!(
        tools
            .tools
            .iter()
            .all(|t| matches!(t.permission.as_str(), "allow" | "ask" | "deny"))
    );
    let body: Value = serde_json::from_str(&h.last_body())?;
    let model_tools: Vec<String> = body["tools"]
        .as_array()
        .ok_or("no tools in the model request")?
        .iter()
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        tools
            .tools
            .iter()
            .map(|t| t.name.clone())
            .collect::<Vec<_>>(),
        model_tools
    );
    assert_eq!(
        status(&h, Method::GET, "api/session/missing/tools", None)
            .await?
            .0,
        404
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn prompt_delivery_preserves_steer_and_queue_at_http_boundary() -> Test {
    use plasma_protocol::{InputAdmission, InputDelivery, InputIntent, InputState};

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}/v1", listener.local_addr()?);
    let (requests, mut received) = tokio::sync::mpsc::channel(3);
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let release = Arc::clone(&gate);
    let replay = tokio::spawn(async move {
        for script in [
            tool("read-file", "read", json!({"path":"a.txt"})),
            text(&["first turn done"]),
            text(&["queued turn done"]),
        ] {
            let (mut sock, _) = listener.accept().await?;
            let body = read_request(&mut sock)
                .await
                .ok_or_else(|| std::io::Error::other("missing request"))?;
            requests.send(body).await.map_err(std::io::Error::other)?;
            gate.acquire()
                .await
                .map_err(std::io::Error::other)?
                .forget();
            sock.write_all(SSE_HEAD.as_bytes()).await?;
            sock.write_all(script.chunks.concat().as_bytes()).await?;
            sock.shutdown().await?;
        }
        Ok::<_, std::io::Error>(())
    });
    let h = Harness::start_with(vec![], |cfg| cfg.providers[0].base_url = base_url).await?;
    std::fs::write(h.work.join("a.txt"), "hello")?;
    let sid = h.session().await?;
    let mut events = h.events().await?;
    h.prompt(&sid, "first", "start").await?;
    tokio::time::timeout(WAIT, received.recv())
        .await?
        .ok_or("missing first call")?;
    for (id, intent, admission) in [
        ("queued", InputIntent::Queue, InputAdmission::Queued),
        ("steered", InputIntent::Steer, InputAdmission::Steering),
    ] {
        h.client
            .prompt(
                &sid,
                &PromptRequest {
                    id: Some(id.into()),
                    text: format!("{id}-boundary-input"),
                    files: vec![],
                    delivery: Some(intent),
                },
            )
            .await?;
        let receipt = h.client.input(&sid, id).await?.ok_or("missing receipt")?;
        assert_eq!(receipt.intent, intent);
        assert_eq!(receipt.admission, Some(admission));
        assert_eq!(receipt.state, InputState::Admitted);
    }
    release.add_permits(1);
    let second = tokio::time::timeout(WAIT, received.recv())
        .await?
        .ok_or("missing second call")?;
    let pending = h
        .client
        .input(&sid, "queued")
        .await?
        .ok_or("missing queue")?;
    assert_eq!(pending.state, InputState::Admitted);
    assert_eq!(pending.turn_id, None);
    assert!(second.contains("steered-boundary-input"));
    assert!(!second.contains("queued-boundary-input"));
    release.add_permits(1);
    let third = tokio::time::timeout(WAIT, received.recv())
        .await?
        .ok_or("missing queued call")?;
    until(&mut events, "session.execution.succeeded").await?;
    let first = h
        .client
        .input(&sid, "first")
        .await?
        .ok_or("missing first")?;
    let steered = h
        .client
        .input(&sid, "steered")
        .await?
        .ok_or("missing steer")?;
    let queued = h
        .client
        .input(&sid, "queued")
        .await?
        .ok_or("missing queue")?;
    assert_eq!(steered.intent, InputIntent::Steer);
    assert_eq!(steered.actual_delivery, Some(InputDelivery::Steer));
    assert_eq!(steered.turn_id, first.turn_id);
    assert_eq!(queued.intent, InputIntent::Queue);
    assert_eq!(queued.actual_delivery, Some(InputDelivery::NextTurn));
    assert!(queued.turn_id.is_some());
    assert_ne!(queued.turn_id, first.turn_id);
    assert!(third.contains("queued-boundary-input"));
    release.add_permits(1);
    until(&mut events, "session.execution.succeeded").await?;
    tokio::time::timeout(WAIT, replay).await???;
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_input_errors_match_openapi() -> Test {
    use tokio::io::{AsyncBufReadExt, BufReader};

    let h = Harness::start(vec![text(&["done"])]).await?;
    let owner = h.session().await?;
    let other = h.session().await?;
    h.prompt(&owner, "msg_contract_conflict", "first").await?;
    let conflict_path = format!("api/session/{other}/prompt");
    let addr = h.url.trim_start_matches("http://").trim_end_matches('/');
    let auth = plasma_protocol::basic_authorization("plasma", "pw");
    let document: Value = serde_json::from_str(include_str!("../../plasma-protocol/openapi.json"))?;
    let http = reqwest::Client::builder().no_proxy().build()?;
    for (method, template, path, errors) in [
        (
            Method::POST,
            "/api/session/{sessionID}/prompt",
            "api/session/ses_missing/prompt",
            &["400", "401", "404", "409", "413", "500", "503"][..],
        ),
        (
            Method::GET,
            "/api/session/{sessionID}/input/{requestID}",
            "api/session/ses_missing/input/msg_missing",
            &["400", "401", "404", "413", "500", "503"][..],
        ),
    ] {
        let operation = &document["paths"][template][method.as_str().to_ascii_lowercase()];
        let responses = operation["responses"]
            .as_object()
            .ok_or("missing OpenAPI responses")?;
        let mut advertised: Vec<_> = responses
            .keys()
            .map(String::as_str)
            .filter(|code| !code.starts_with('2'))
            .collect();
        advertised.sort_unstable();
        assert_eq!(advertised, errors, "{method} {template}");
        // Pin the closed, message-only schema for every reachable error,
        // including server failures we don't induce in this fixture.
        for &code in errors {
            let pointer = responses[code]["content"]["application/json"]["schema"]["$ref"]
                .as_str()
                .and_then(|reference| reference.strip_prefix('#'))
                .ok_or_else(|| format!("{method} {template} {code}: missing local schema ref"))?;
            assert_eq!(
                document.pointer(pointer),
                Some(&json!({
                    "type": "object",
                    "properties": {"message": {"type": "string"}},
                    "required": ["message"],
                    "additionalProperties": false
                })),
                "{method} {template} {code}"
            );
        }

        let check_body = |expected: u16, bytes: &[u8]| -> Test {
            let body: Value = serde_json::from_slice(bytes)?;
            // Validate the instance against the closed schema checked above.
            assert!(
                body.as_object().is_some_and(|object| object.len() == 1)
                    && body["message"].is_string(),
                "{method} {template} {expected}: {body}"
            );
            Ok(())
        };
        let mut cases = vec![
            (401, path, false, "{"),
            (400, path, true, "{"),
            (404, path, true, r#"{"text":"hello"}"#),
        ];
        if method == Method::POST {
            cases.push((
                409,
                conflict_path.as_str(),
                true,
                r#"{"text":"second","id":"msg_contract_conflict"}"#,
            ));
        }
        for (expected, path, authenticated, body) in cases {
            let mut req = http
                .request(method.clone(), format!("{}{path}", h.url))
                .header("content-type", "application/json")
                .body(body);
            if authenticated {
                req = req.basic_auth("plasma", Some("pw"));
            }
            let response = req.send().await?;
            assert_eq!(response.status().as_u16(), expected, "{method} {path}");
            assert_eq!(
                response.headers()["content-type"],
                "application/json",
                "{method} {path} {expected}"
            );
            check_body(expected, &response.bytes().await?)?;
        }

        // Like the early-rejection test, declare an oversized body without
        // sending it. Read the framed response without waiting for EOF.
        let mut socket = BufReader::new(tokio::net::TcpStream::connect(addr).await?);
        let request = format!(
            "{method} /{path} HTTP/1.1\r\nhost: x\r\nauthorization: {auth}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
            100 << 20
        );
        socket.get_mut().write_all(request.as_bytes()).await?;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut line = String::new();
            socket.read_line(&mut line).await?;
            assert!(line.starts_with("HTTP/1.1 413 "), "{method} {path}: {line}");
            let mut length = None;
            let mut is_json = false;
            loop {
                line.clear();
                if socket.read_line(&mut line).await? == 0 {
                    return Err("incomplete 413 response headers".into());
                }
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.trim_end().split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = Some(value.trim().parse::<usize>()?);
                    }
                    if name.eq_ignore_ascii_case("content-type") {
                        is_json = value.trim() == "application/json";
                    }
                }
            }
            assert!(is_json, "{method} {path} 413: missing JSON content type");
            let mut body = vec![0; length.ok_or("missing 413 content length")?];
            socket.read_exact(&mut body).await?;
            check_body(413, &body)
        })
        .await??;
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn input_receipts_match_http_durable_events_and_lost_ack_replay() -> Test {
    let h = Harness::start(vec![text(&["done"])]).await?;
    let sid = h.session().await?;
    assert_eq!(h.client.input(&sid, "missing").await?, None);
    let mut events = h.events().await?;
    h.prompt(&sid, "receipt", "input").await?;
    let seen = until(&mut events, "session.execution.succeeded").await?;
    let receipt = h
        .client
        .input(&sid, "receipt")
        .await?
        .ok_or("missing receipt")?;
    assert_eq!(receipt.state, plasma_protocol::InputState::Consumed);
    assert!(receipt.message_id.is_some());
    assert!(receipt.turn_id.is_some());
    assert!(receipt.first_step_id.is_some());
    let frame = seen
        .iter()
        .rfind(|e| e.event_type == "session.input.updated")
        .ok_or("missing receipt event")?;
    assert_eq!(
        serde_json::from_value::<plasma_protocol::InputReceipt>(frame.data.clone())?,
        receipt
    );
    let first = seen
        .iter()
        .find(|e| e.event_type == "session.input.updated")
        .ok_or("missing admission")?;
    assert!(first.data.get("turnID").is_none());
    let stored = h.kernel.reader().await?.aggregate(&sid)?;
    let cursor = stored
        .iter()
        .find(|e| e.kind == plasma_store::kind::SESSION_CREATED)
        .ok_or("missing session event")?
        .stream_seq;
    let response = reqwest::Client::new()
        .get(format!("{}api/event", h.url))
        .basic_auth("plasma", Some("pw"))
        .header("Last-Event-ID", cursor.to_string())
        .send()
        .await?;
    let mut stream = response.bytes_stream();
    let mut decoder = plasma_protocol::sse::SseDecoder::new();
    let replayed = tokio::time::timeout(WAIT, async {
        while let Some(chunk) = stream.next().await {
            for decoded in decoder.push(&chunk?) {
                if let plasma_protocol::sse::Frame::Data(data) = decoded {
                    let event: Event = serde_json::from_str(&data)?;
                    if event.id == frame.id {
                        return Ok::<_, Box<dyn std::error::Error>>(event);
                    }
                }
            }
        }
        Err("missing replayed receipt".into())
    })
    .await??;
    assert_eq!(frame.data, replayed.data);
    h.prompt(&sid, "receipt", "lost acknowledgement retry")
        .await?;
    assert_eq!(h.client.input(&sid, "receipt").await?, Some(receipt));
    assert_eq!(h.bodies.lock().map_err(|e| e.to_string())?.len(), 1);
    assert!(matches!(
        h.client.input("missing-session", "receipt").await,
        Err(plasma_protocol::Error::NotFound(_))
    ));
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_duplicate_prompt_reads_only_queued_prompts() -> Test {
    let h = Harness::start(vec![text(&["done"])]).await?;
    let sid = h.session().await?;
    let mut events = h.events().await?;
    h.prompt(&sid, "dup", "first").await?;
    until(&mut events, "session.execution.succeeded").await?;
    let conn = rusqlite::Connection::open(h.tmp.path().join("data/kernel.db"))?;
    conn.busy_timeout(WAIT)?;
    let poisoned = conn.execute(
        "UPDATE events SET data = '{' WHERE aggregate_id = ?1 AND type != 'prompt.queued'",
        [&sid],
    )?;
    assert!(poisoned > 1);
    let res = h
        .client
        .prompt(
            &sid,
            &PromptRequest {
                text: "retry".into(),
                files: Vec::new(),
                id: Some("dup".into()),
                delivery: None,
            },
        )
        .await?;
    assert_eq!(res.id, "dup");
    assert_eq!(res.payload.text, "first");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_tool_output_reaches_the_client_before_the_tool_ends() -> Test {
    let h = Harness::start_with(
        vec![
            tool(
                "s1",
                "shell",
                json!({"command": "printf a; sleep 0.02; printf b; sleep 1"}),
            ),
            text(&["done"]),
        ],
        |cfg| cfg.rules.set_yolo(true),
    )
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "go").await?;
    let seen = until(&mut ev, "session.tool.success").await?;
    let outputs: Vec<&str> = seen
        .iter()
        .filter(|e| e.event_type == "session.tool.progress")
        .filter_map(|e| e.data["metadata"]["output"].as_str())
        .collect();
    assert_eq!(outputs.last().copied(), Some("ab"), "{outputs:?}");
    h.shutdown().await;
    Ok(())
}

fn events_of(sid: &str, evs: Vec<(&str, &str, Value)>) -> Vec<plasma_store::NewEvent> {
    evs.into_iter()
        .map(|(id, kind, data)| plasma_store::NewEvent {
            id: format!("{sid}:{id}"),
            aggregate_id: sid.into(),
            kind: kind.into(),
            version: 1,
            data,
        })
        .collect()
}

fn poison(h: &Harness, filter: &str) -> Test {
    let conn = rusqlite::Connection::open(h.tmp.path().join("data/kernel.db"))?;
    conn.busy_timeout(WAIT)?;
    let n = conn.execute(&format!("UPDATE events SET data = '{{' WHERE {filter}"), [])?;
    assert!(n > 0, "{filter} matched nothing");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_open_permission_list_reads_only_running_sessions() -> Test {
    let h = Harness::start_seeded(
        vec![tool(
            "call_1",
            "write",
            json!({"path": "b.txt", "content": "x"}),
        )],
        |_| {},
        |data, _| {
            let mut store = plasma_store::Store::open(data)?;
            for i in 0..30 {
                let sid = format!("idle{i}");
                store.append(events_of(
                    &sid,
                    vec![
                        (
                            "created",
                            plasma_store::kind::SESSION_CREATED,
                            json!({"title": "idle", "directory": "/tmp"}),
                        ),
                        (
                            "opened",
                            plasma_kernel::kind::REQUEST_OPENED,
                            json!({"request_id": format!("q{i}"), "type": "permission", "tool": "write"}),
                        ),
                        (
                            "finished",
                            plasma_kernel::kind::TURN_FINISHED,
                            json!({"turn_id": "t", "reason": "completed"}),
                        ),
                    ],
                ))?;
            }
            Ok(())
        },
    )
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "write").await?;
    until(&mut ev, "permission.asked").await?;
    poison(&h, "type = 'request.opened' AND aggregate_id LIKE 'idle%'")?;
    let (code, body) = status(&h, Method::GET, "api/permission/request", None).await?;
    assert_eq!(code, 200, "{body}");
    let rows = body["data"].as_array().ok_or("no data")?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["sessionID"], sid);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_session_tree_decodes_no_task_but_resumed_ones() -> Test {
    let h = Harness::start_seeded(
        Vec::new(),
        |_| {},
        |data, _| {
            let mut store = plasma_store::Store::open(data)?;
            for i in 0..30 {
                let sid = format!("p{i}");
                store.append(events_of(
                    &sid,
                    vec![
                        (
                            "created",
                            plasma_store::kind::SESSION_CREATED,
                            json!({"title": "p", "directory": "/tmp"}),
                        ),
                        (
                            "task",
                            plasma_kernel::kind::TASK_UPDATED,
                            json!({"task": {
                                "id": format!("t{i}"), "parent_id": sid, "session_id": "",
                                "agent": "build", "kind": "agent", "title": "t", "prompt": "p",
                                "model": null, "background": false, "status": "completed",
                                "attempt": 1, "result": null, "error": null, "created": 0,
                                "updated": 0, "started": null, "completed": null,
                            }}),
                        ),
                    ],
                ))?;
            }
            Ok(())
        },
    )
    .await?;
    poison(&h, "type = 'task.updated'")?;
    let (code, body) = status(&h, Method::GET, "api/session?tree=true", None).await?;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["data"].as_array().ok_or("no data")?.len(), 30);
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recent_workflows_read_only_the_newest_runs() -> Test {
    let h = Harness::start_seeded(
        Vec::new(),
        |_| {},
        |data, _| {
            let mut store = plasma_store::Store::open(data)?;
            for i in 0..30 {
                let sid = format!("old{i}");
                let mut evs = events_of(
                    &sid,
                    vec![
                        (
                            "created",
                            plasma_store::kind::SESSION_CREATED,
                            json!({"title": "old", "directory": "/tmp"}),
                        ),
                        (
                            "linked",
                            plasma_kernel::kind::WORKFLOW_LINKED,
                            json!({"run_id": format!("wfr_old{i}")}),
                        ),
                    ],
                );
                evs.extend(events_of(
                    &format!("wfr_old{i}"),
                    vec![("other", "unrelated.event", json!({}))],
                ));
                store.append(evs)?;
            }
            Ok(())
        },
    )
    .await?;
    let sid = h.session().await?;
    let script = "export const meta = { name: 'one', description: 'd', phases: [] }\nreturn 1";
    let mut started = Vec::new();
    for _ in 0..2 {
        let run = h
            .client
            .start_workflow(
                &sid,
                &plasma_protocol::WorkflowStartRequest {
                    workflow: "one".into(),
                    input: None,
                    args: None,
                    script: Some(script.into()),
                    path: None,
                    digest: None,
                },
            )
            .await?;
        started.push(run.id);
    }
    started.sort();
    poison(&h, "aggregate_id LIKE 'wfr_old%'")?;
    for path in [
        "api/workflow?limit=2".to_owned(),
        format!("api/workflow?limit=2&sessionID={sid}"),
    ] {
        let (code, body) = status(&h, Method::GET, &path, None).await?;
        assert_eq!(code, 200, "{body}");
        let mut ids: Vec<_> = body["data"]
            .as_array()
            .ok_or("no data")?
            .iter()
            .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
            .collect();
        ids.sort();
        assert_eq!(ids, started);
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn message_list_rejects_a_zero_limit_and_caps_a_huge_one() -> Test {
    let h = Harness::start_seeded(
        Vec::new(),
        |_| {},
        |data, _| {
            let mut store = plasma_store::Store::open(data)?;
            let ids: Vec<String> = (0..1005).map(|i| format!("m{i}")).collect();
            let mut evs = vec![(
                "created",
                plasma_store::kind::SESSION_CREATED,
                json!({"title": "big", "directory": "/tmp"}),
            )];
            for id in &ids {
                evs.push((
                    id,
                    plasma_store::kind::MESSAGE_CREATED,
                    json!({"id": id, "role": "user"}),
                ));
            }
            store.append(events_of("big", evs))?;
            Ok(())
        },
    )
    .await?;
    let (code, body) = status(&h, Method::GET, "api/session/big/message?limit=0", None).await?;
    assert_eq!(code, 400, "{body}");
    let (code, body) = status(
        &h,
        Method::GET,
        "api/session/big/message?limit=100000",
        None,
    )
    .await?;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["data"].as_array().map(Vec::len), Some(1000), "{body}");
    assert!(body["cursor"]["next"].is_string(), "{body}");
    h.shutdown().await;
    Ok(())
}

#[derive(Debug)]
struct DenyModel;

impl plasma_kernel::Hook for DenyModel {
    fn actor(&self) -> &str {
        "deny-model"
    }

    fn revision(&self) -> &str {
        "1"
    }

    fn delivery(&self, method: &str) -> Option<plasma_kernel::Delivery> {
        (method == "model.requested").then_some(plasma_kernel::Delivery::Request)
    }

    fn call<'a>(
        &'a self,
        _: &'a plasma_kernel::Lifecycle,
    ) -> futures_util::future::BoxFuture<'a, Result<plasma_kernel::Outcome, String>> {
        Box::pin(async { Ok(plasma_kernel::Outcome::Deny("test model denial".into())) })
    }
}

#[tokio::test]
async fn model_policy_denial_rejects_input_without_provider_dispatch() -> Test {
    let h = Harness::start_with(vec![], |cfg| {
        cfg.hooks.push(Arc::new(DenyModel));
    })
    .await?;
    let sid = h.session().await?;
    let request_id = "denied-model";
    let mut events = h.events().await?;
    h.prompt(&sid, request_id, "input").await?;
    let seen = until(&mut events, "session.execution.failed").await?;
    let failure = seen.last().ok_or("missing execution failure")?;
    let message = "model request denied: test model denial";
    assert_eq!(failure.data["error"], message);
    assert_eq!(failure.data["recoverable"], false);
    assert_eq!(
        serde_json::from_value::<plasma_protocol::FailureCause>(failure.data["cause"].clone())?,
        plasma_protocol::FailureCause {
            kind: plasma_protocol::FailureKind::Execution,
            message: message.into(),
            retryable: false,
            status: None,
        }
    );

    let receipt = h
        .client
        .input(&sid, request_id)
        .await?
        .ok_or("missing rejected receipt")?;
    assert_eq!(receipt.session_id, sid);
    assert_eq!(receipt.request_id, request_id);
    assert_eq!(receipt.state, plasma_protocol::InputState::Rejected);
    assert_eq!(
        receipt.reason,
        Some(plasma_protocol::InputReason {
            kind: "turnEnded".into(),
            message: "Turn ended before provider dispatch.".into(),
        })
    );
    assert!(receipt.message_id.is_some());
    let turn = receipt.turn_id.as_deref().ok_or("missing rejected turn")?;
    assert_eq!(failure.data["sessionID"], sid.as_str());
    assert_eq!(failure.data["turnID"], turn);
    assert!(receipt.first_step_id.is_none());

    let frame = seen
        .iter()
        .rfind(|e| {
            e.event_type == "session.input.updated"
                && e.data["sessionID"].as_str() == Some(sid.as_str())
                && e.data["requestID"].as_str() == Some(request_id)
        })
        .ok_or("missing receipt event")?;
    assert_eq!(
        serde_json::from_value::<plasma_protocol::InputReceipt>(frame.data.clone())?,
        receipt
    );
    // This fresh session has only the denied turn. Check the dispatch boundary,
    // not just the absence of a complete request at the loopback provider.
    let stored = h.kernel.reader().await?.aggregate(&sid)?;
    assert!(
        stored
            .iter()
            .any(|e| { e.kind == plasma_kernel::kind::STEP_STARTED && e.data["turn_id"] == turn })
    );
    assert!(!stored.iter().any(|e| e.kind == "step.provider.started"));
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn context_breakdown_does_not_authenticate() -> Test {
    let h = Harness::start_with(Vec::new(), |cfg| {
        cfg.providers[0].auth = Auth::Key {
            env: "PLASMA_CONTEXT_TEST_NO_KEY".into(),
            header: None,
        };
        cfg.hooks.clear();
    })
    .await?;
    let sid = h.session().await?;
    let context = h.client.context_breakdown(&sid).await?;
    assert_eq!(context.limit.context, 0);
    assert!(context.total > 0);
    assert!(context.estimated);
    assert!(h.bodies.lock().map_err(|e| e.to_string())?.is_empty());
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_tree_keeps_ancestors_outside_the_result_limit()
-> Result<(), Box<dyn std::error::Error>> {
    use plasma_kernel::NewSession;
    use plasma_protocol::{Order, SessionListQuery};

    let h = Harness::start(Vec::new()).await?;
    let root = h.session().await?;
    let child = h
        .kernel
        .create(NewSession {
            directory: h.work.to_string_lossy().into_owned(),
            parent_id: Some(root.clone()),
            title: "tree child".into(),
            ..Default::default()
        })
        .await?;

    // Session writes can share a millisecond. Ensure the child takes the
    // only result slot without depending on the server's tie-breaker.
    let root_updated = h.client.session(&root).await?.time.updated;
    tokio::time::timeout(WAIT, async {
        while h.client.session(&child).await?.time.updated <= root_updated {
            tokio::time::sleep(Duration::from_millis(1)).await;
            h.kernel.set_title(&child, "tree child").await?;
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| "child session did not become newer than its root")??;

    let flat = h.client.sessions(&SessionListQuery::default()).await?;
    assert_eq!(flat.data.len(), 1);
    assert_eq!(flat.data[0].id, root);
    let tree = h
        .client
        .sessions(&SessionListQuery {
            tree: true,
            limit: Some(1),
            order: Some(Order::Desc),
            ..Default::default()
        })
        .await?;
    assert!(tree.data.iter().any(|s| s.id == root));
    assert!(
        tree.data
            .iter()
            .any(|s| s.id == child && s.parent_id.as_deref() == Some(root.as_str()))
    );
    Ok(())
}

#[tokio::test]
async fn a_low_resource_reaches_a_new_stream_and_clears_on_recovery() -> Test {
    use plasma_kernel::resources::{Min, Settings};

    let fake = tempfile::tempdir()?;
    let file = fake.path().join("fake.json");
    let put = |free: u64| {
        std::fs::write(
            &file,
            json!({
                "disk": { "free": free << 20, "total": 100u64 << 30, "place": "/vol" },
                "memory": { "available": 8u64 << 30, "total": 16u64 << 30 },
            })
            .to_string(),
        )
    };
    put(900)?;
    let h = Harness::start_with(Vec::new(), |c| {
        c.resources = Settings {
            enabled: true,
            disk: Some(Min::Bytes(1000 << 20)),
            memory: Some(Min::Percent(10.0)),
            interval: Duration::from_millis(50),
            fake: Some(file.clone()),
        };
    })
    .await?;
    tokio::time::timeout(WAIT, async {
        while h.kernel.resources_low()["low"] == json!([]) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let mut ev = h.events().await?;
    let e = tokio::time::timeout(WAIT, ev.next()).await??;
    assert_eq!(e.event_type, "server.resources");
    assert_eq!(e.data["low"][0]["text"], "disk low: 0.9 GiB free");
    put(5000)?;
    loop {
        let e = tokio::time::timeout(WAIT, ev.next()).await??;
        if e.event_type == "server.resources" && e.data["low"] == json!([]) {
            break;
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_posted_question_is_listed_answered_by_id_and_refused_when_late() -> Test {
    let h = Harness::start(vec![
        tool(
            "call_1",
            "question",
            json!({"questions": [{"question": "Which db?", "options": ["pg", "sqlite"]}], "blocking": false}),
        ),
        text(&["done"]),
        text(&["noted"]),
    ])
    .await?;
    let mut ev = h.events().await?;
    let sid = h.session().await?;
    h.prompt(&sid, "p1", "go").await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    assert!(types(&seen).contains(&"form.created"));

    let open = h.client.questions().await?;
    assert_eq!(open.len(), 1);
    let meta = open[0].metadata.as_ref().ok_or("no metadata")?;
    assert_eq!(meta["kind"], "question");
    assert_eq!(meta["blocking"], false);
    assert_eq!(meta["status"], "open");
    assert!(meta["asked"].is_number());
    assert_eq!(open[0].session_id, sid);
    assert_eq!(h.client.forms(&sid).await?.len(), 1);
    let id = open[0].id.clone();
    let pick = |v: &str| FormAnswer::from([("q0".to_string(), FormValue::String(v.to_string()))]);

    let other = h.session().await?;
    let wrong = h.client.reply_form(&other, &id, pick("pg")).await.err();
    assert!(
        matches!(wrong, Some(plasma_protocol::Error::NotFound(_))),
        "{wrong:?}"
    );
    let (code, _) = status(
        &h,
        Method::POST,
        &format!("api/question/{id}/reply"),
        Some(json!({ "answer": { "q0": "  " } })),
    )
    .await?;
    assert_eq!(code, 400);

    h.client.reply_question(&id, pick("pg")).await?;
    let seen = until(&mut ev, "session.execution.succeeded").await?;
    assert!(types(&seen).contains(&"form.replied"));
    assert!(h.client.questions().await?.is_empty());

    let late = h.client.reply_question(&id, pick("sqlite")).await.err();
    assert!(
        matches!(&late, Some(plasma_protocol::Error::Conflict(m)) if m.contains("already answered")),
        "{late:?}"
    );
    let cancel = h.client.cancel_question(&id).await.err();
    assert!(
        matches!(cancel, Some(plasma_protocol::Error::Conflict(_))),
        "{cancel:?}"
    );
    let unknown = h.client.cancel_question("req_unknown").await.err();
    assert!(
        matches!(unknown, Some(plasma_protocol::Error::NotFound(_))),
        "{unknown:?}"
    );
    h.shutdown().await;
    Ok(())
}
