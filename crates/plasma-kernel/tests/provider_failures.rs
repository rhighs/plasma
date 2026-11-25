#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use plasma_kernel::{Config, Delivery, Hook, Kernel, Lifecycle, NewSession, Outcome, Signal, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc};

type Test = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug)]
struct Capture(mpsc::UnboundedSender<Lifecycle>);

impl Hook for Capture {
    fn actor(&self) -> &str {
        "capture"
    }

    fn revision(&self) -> &str {
        "1"
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        matches!(method, "model.finished" | "run.finished" | "error.occurred")
            .then_some(Delivery::Notification)
    }

    fn call<'a>(&'a self, event: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            self.0.send(event.clone()).map_err(|e| e.to_string())?;
            Ok(Outcome::Noop)
        })
    }
}

async fn serve(
    status: u16,
    count: usize,
    retry_after: u32,
) -> Result<(String, tokio::task::JoinHandle<usize>), std::io::Error> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1?api_key=url-secret", listener.local_addr()?);
    let task = tokio::spawn(async move {
        for _ in 0..count {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0; 8192];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                assert_ne!(n, 0);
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
                        .unwrap();
                    if buf.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let body = json!({"error":{"message":format!("Authorization: Bearer body-secret {}", "x".repeat(10_000)),"api_key":"key-secret"}}).to_string();
            let response = format!(
                "HTTP/1.1 {status} Failure\r\ncontent-type: application/json\r\nretry-after: {retry_after}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        }
        count
    });
    Ok((url, task))
}

async fn open(
    tmp: &tempfile::TempDir,
    url: &str,
) -> Result<(Kernel, String, mpsc::UnboundedReceiver<Lifecycle>), Box<dyn std::error::Error>> {
    open_wire(tmp, url, Wire::OpenaiChat).await
}

async fn open_wire(
    tmp: &tempfile::TempDir,
    url: &str,
    wire: Wire,
) -> Result<(Kernel, String, mpsc::UnboundedReceiver<Lifecycle>), Box<dyn std::error::Error>> {
    open_wire_with_rules(tmp, url, wire, plasma_kernel::Rules::default()).await
}

async fn open_wire_with_rules(
    tmp: &tempfile::TempDir,
    url: &str,
    wire: Wire,
    rules: plasma_kernel::Rules,
) -> Result<(Kernel, String, mpsc::UnboundedReceiver<Lifecycle>), Box<dyn std::error::Error>> {
    plasma_provider::save_key(
        &tmp.path().join("credentials"),
        "local",
        "credential-secret",
    )?;
    let provider = Provider {
        name: "local".into(),
        wire,
        base_url: url.into(),
        auth: Auth::Key {
            env: "PLASMA_FAILURE_TEST_KEY".into(),
            header: None,
        },
        headers: vec![("Authorization".into(), "Bearer header-secret".into())],
        models: vec![Model {
            id: "m".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let mut cfg = Config::new(vec![provider], tmp.path().join("credentials"));
    cfg.model = Some("local/m".into());
    cfg.rules = rules;
    let (tx, rx) = mpsc::unbounded_channel();
    cfg.hooks.push(Arc::new(Capture(tx)));
    let k = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = k
        .create(NewSession {
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    Ok((k, sid, rx))
}

async fn until(
    rx: &mut broadcast::Receiver<Signal>,
    wanted: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    Ok(tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx.recv().await? {
                Signal::Durable(e) if e.kind == wanted => {
                    return Ok::<_, broadcast::error::RecvError>(e.data);
                }
                Signal::Live { kind, data, .. } if kind == wanted => return Ok(data),
                _ => {}
            }
        }
    })
    .await??)
}

#[tokio::test]
async fn http_failures_keep_the_same_safe_cause_and_retryability_through_turn_completion() -> Test {
    for (status, requests, retryable) in [(400, 1, false), (429, 9, true)] {
        let tmp = tempfile::tempdir()?;
        let (url, server) = serve(status, requests, 0).await?;
        let (k, sid, mut hooks) = open(&tmp, &url).await?;
        let mut rx = k.subscribe();
        k.prompt(&sid, "request", "go").await?;
        let done = until(&mut rx, kind::TURN_FINISHED).await?;
        assert_eq!(server.await?, requests);
        assert_eq!(done["reason"], "failed");
        let message = format!("provider returned HTTP {status}");
        let cause =
            json!({"type":"provider","message":message,"status":status,"retryable":retryable});
        assert_eq!(done["cause"], cause);
        assert_eq!(done["error"], message);
        assert_eq!(done["retryable"], retryable);
        assert_eq!(k.reader().await?.session(&sid)?.val.unwrap().status, "idle");
        assert!(message.len() < 100);
        let events = k.reader().await?.aggregate(&sid)?;
        let steps: Vec<_> = events
            .iter()
            .filter(|e| e.kind == kind::STEP_FAILED)
            .collect();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].data["cause"], cause);
        assert_eq!(steps[0].data["error"], done["error"]);
        assert_eq!(steps[0].data["retryable"], retryable);
        assert_eq!(steps[0].data["turn_id"], done["turn_id"]);
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == kind::TURN_FINISHED)
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == kind::STEP_RETRYING)
                .count(),
            requests - 1
        );
        assert!(!events.iter().any(|e| e.kind == kind::STEP_FINISHED));
        let text = serde_json::to_string(&events.iter().map(|e| &e.data).collect::<Vec<_>>())?;
        for secret in [
            "body-secret",
            "credential-secret",
            "key-secret",
            "header-secret",
            "url-secret",
            "Authorization",
        ] {
            assert!(!text.contains(secret), "{secret} leaked");
        }
        for _ in 0..3 {
            let event = tokio::time::timeout(Duration::from_secs(10), hooks.recv())
                .await?
                .ok_or("missing lifecycle event")?;
            let value = event.params().to_string();
            assert!(value.contains(&message), "{value}");
            assert!(!value.contains("-secret"), "{value}");
            if let Lifecycle::RunFinished(_) = event {
                assert!(value.contains("failed"), "{value}");
            }
        }
        k.shutdown().await;
        drop(k);
        let (k, _, _) = open(&tmp, &url).await?;
        let recovered = k.reader().await?.aggregate(&sid)?;
        assert_eq!(
            recovered
                .iter()
                .find(|e| e.kind == kind::TURN_FINISHED)
                .unwrap()
                .data["cause"],
            cause
        );
        k.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn responses_transient_failures_retry_before_output_but_permanent_failures_do_not() -> Test {
    for code in [
        "rate_limit_exceeded",
        "server_error",
        "invalid_request_error",
    ] {
        let tmp = tempfile::tempdir()?;
        let retryable = code != "invalid_request_error";
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1", listener.local_addr()?);
        let server = tokio::spawn(async move {
            let count = if retryable { 2 } else { 1 };
            for index in 0..count {
                let (mut socket, _) = listener.accept().await?;
                let mut bytes = Vec::new();
                loop {
                    let mut buf = [0; 8192];
                    let n = socket.read(&mut buf).await?;
                    if n == 0 {
                        return Err(std::io::Error::other("closed request"));
                    }
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                        let length = String::from_utf8_lossy(&bytes[..end])
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|n| n.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let body = if index == 0 {
                    format!(
                        "data: {}\n\n",
                        json!({"type":"response.failed","response":{"error":{"code":code,"message":"temporary fixture failure"}}})
                    )
                } else {
                    "data: {\"type\":\"response.output_text.delta\",\"delta\":\"done once\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[]}}\n\n".into()
                };
                socket.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await?;
            }
            Ok::<_, std::io::Error>(count)
        });
        let (k, sid, _) = open_wire(&tmp, &url, Wire::OpenaiResponses).await?;
        let mut rx = k.subscribe();
        k.prompt(&sid, "request", "go").await?;
        let done = until(&mut rx, kind::TURN_FINISHED).await?;
        assert_eq!(server.await??, if retryable { 2 } else { 1 });
        assert_eq!(done["reason"], if retryable { "stop" } else { "failed" });
        let events = k.reader().await?.aggregate(&sid)?;
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == kind::STEP_RETRYING)
                .count(),
            usize::from(retryable)
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == kind::STEP_FINISHED)
                .count(),
            usize::from(retryable)
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == kind::TURN_FINISHED)
                .count(),
            1
        );
        assert!(!events.iter().any(|event| event.kind == "tool.called"));
        k.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn responses_retry_replays_a_committed_tool_result_without_rerunning_it() -> Test {
    use plasma_kernel::{Action, Rule, Rules};
    use tokio::io::{AsyncBufReadExt, BufReader};

    let tmp = tempfile::tempdir()?;
    let marker = tmp.path().join("retry-invocations.txt");
    let command = r"printf '%s\n' invoked >> retry-invocations.txt && printf '%s\n' 'committed fixture result'";
    let rules = Rules::new(vec![Rule::exact("shell", command, Action::Allow)?]);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let (k, sid, _capture) = open_wire_with_rules(&tmp, &url, Wire::OpenaiResponses, rules).await?;

    let call_id = "call_committed_shell";
    let args = json!({"command": command});
    let answer = "done after retry";
    let completed = json!({
        "type": "response.completed", "response": {"status": "completed", "output": []}
    });
    let scripts = [
        vec![
            json!({
                "type": "response.output_item.added", "output_index": 0,
                "item": {"type": "function_call", "call_id": call_id, "name": "shell", "arguments": ""}
            }),
            json!({
                "type": "response.output_item.done", "output_index": 0,
                "item": {"type": "function_call", "call_id": call_id, "name": "shell", "arguments": args.to_string()}
            }),
            completed.clone(),
        ],
        vec![json!({
            "type": "response.failed",
            "response": {"error": {"code": "server_error", "message": "temporary fixture failure"}}
        })],
        vec![
            json!({"type": "response.output_text.delta", "delta": answer}),
            completed,
        ],
    ];

    let serve = async move {
        let mut requests = Vec::new();
        for frames in scripts {
            let (socket, _) = listener.accept().await?;
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            socket.read_line(&mut line).await?;
            assert_eq!(line.trim_end(), "POST /v1/responses HTTP/1.1");
            let mut len = None;
            loop {
                line.clear();
                if socket.read_line(&mut line).await? == 0 {
                    return Err("closed request headers".into());
                }
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    len = Some(value.trim().parse::<usize>()?);
                }
            }
            let mut bytes = vec![0; len.ok_or("missing request Content-Length")?];
            socket.read_exact(&mut bytes).await?;
            requests.push(serde_json::from_slice::<Value>(&bytes)?);

            let body: String = frames
                .iter()
                .map(|frame| format!("data: {frame}\n\n"))
                .collect();
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.get_mut().write_all(response.as_bytes()).await?;
        }
        Ok::<_, Box<dyn std::error::Error>>(requests)
    };
    let turn = async {
        let mut rx = k.subscribe();
        k.prompt(&sid, "request", "go").await?;
        until(&mut rx, kind::TURN_FINISHED).await
    };
    let (requests, done) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::try_join!(serve, turn)
    })
    .await??;
    assert_eq!(done["reason"], "stop");
    assert_eq!(std::fs::read_to_string(marker)?, "invoked\n");

    let reader = k.reader().await?;
    let events = reader.aggregate(&sid)?;
    let steps: Vec<_> = events
        .iter()
        .filter(|e| e.kind == kind::STEP_STARTED)
        .map(|e| &e.data["message_id"])
        .collect();
    let [tool_step, answer_step] = steps.as_slice() else {
        return Err("expected one tool step and one answer step".into());
    };
    assert!(tool_step.is_string() && answer_step.is_string());
    assert_ne!(tool_step, answer_step);

    let trace: Vec<_> = events
        .iter()
        .filter_map(|e| match e.kind.as_str() {
            kind::MESSAGE_PART_UPDATED if e.data["kind"] == "tool" => {
                assert_eq!(&e.data["message_id"], *tool_step);
                assert_eq!(e.data["data"]["call_id"], call_id);
                Some((e.data["data"]["status"].as_str().unwrap(), Some(*tool_step)))
            }
            kind::MESSAGE_PART_UPDATED
                if e.data["kind"] == "text" && steps.contains(&&e.data["message_id"]) =>
            {
                assert_eq!(&e.data["message_id"], *answer_step);
                assert_eq!(e.data["data"]["text"], answer);
                Some(("answer write", Some(*answer_step)))
            }
            kind::STEP_RETRYING => {
                assert_eq!(e.data["attempt"], 1);
                assert_eq!(e.data["error"], "provider is overloaded");
                Some((e.kind.as_str(), Some(&e.data["model_call_id"])))
            }
            kind::STEP_STARTED
            | "step.provider.started"
            | "step.provider.finished"
            | kind::STEP_FINISHED => Some((e.kind.as_str(), Some(&e.data["message_id"]))),
            kind::STEP_FAILED | kind::TURN_FINISHED => Some((e.kind.as_str(), None)),
            _ => None,
        })
        .collect();
    let first = Some(*tool_step);
    let second = Some(*answer_step);
    assert_eq!(
        trace,
        [
            (kind::STEP_STARTED, first),
            ("step.provider.started", first),
            ("step.provider.finished", first),
            ("pending", first),
            ("running", first),
            ("completed", first),
            (kind::STEP_FINISHED, first),
            (kind::STEP_STARTED, second),
            ("step.provider.started", second),
            ("step.provider.finished", second),
            (kind::STEP_RETRYING, second),
            ("step.provider.started", second),
            ("step.provider.finished", second),
            ("answer write", second),
            (kind::STEP_FINISHED, second),
            (kind::TURN_FINISHED, None),
        ]
    );
    let committed = events
        .iter()
        .find(|e| {
            e.kind == kind::MESSAGE_PART_UPDATED
                && e.data["kind"] == "tool"
                && e.data["data"]["status"] == "completed"
        })
        .ok_or("missing durable completed-tool event")?;
    let tool = &committed.data["data"];
    assert_eq!(tool["name"], "shell");
    assert_eq!(tool["input"], args);
    let output = tool["output"].as_str().ok_or("missing tool output")?;
    assert!(output.contains("committed fixture result"), "{output:?}");

    assert_eq!(requests.len(), 3);
    for (index, request) in requests.iter().enumerate() {
        let history: Vec<_> = request["input"]
            .as_array()
            .ok_or("missing Responses input")?
            .iter()
            .filter(|item| {
                matches!(
                    item["type"].as_str(),
                    Some("function_call" | "function_call_output")
                )
            })
            .collect();
        if index == 0 {
            assert!(history.is_empty());
        } else {
            assert_eq!(
                history,
                [
                    &json!({
                        "type": "function_call", "call_id": call_id,
                        "name": "shell", "arguments": args.to_string()
                    }),
                    &json!({
                        "type": "function_call_output", "call_id": call_id, "output": output
                    }),
                ],
            );
        }
    }
    assert_eq!(
        requests[1], requests[2],
        "retry changed the provider request"
    );

    let messages = reader.messages(&sid)?.val;
    let retained_tools: Vec<_> = messages
        .iter()
        .flat_map(|m| m.parts.iter().map(move |p| (m, p)))
        .filter(|(_, p)| p.kind == "tool")
        .collect();
    let [(message, retained)] = retained_tools.as_slice() else {
        return Err("expected exactly one retained tool result".into());
    };
    assert_eq!(
        committed.data["message_id"].as_str(),
        Some(message.id.as_str())
    );
    assert_eq!(committed.data["id"].as_str(), Some(retained.id.as_str()));
    assert_eq!(&retained.data, tool);
    let assistant_text: Vec<_> = messages
        .iter()
        .filter(|m| m.role == "assistant")
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "text")
        .map(|p| p.data["text"].as_str().unwrap())
        .collect();
    assert_eq!(assistant_text, [answer]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn credential_failure_keeps_its_provider_type_at_admission() -> Test {
    let tmp = tempfile::tempdir()?;
    let (k, sid, _) = open(&tmp, "http://127.0.0.1:1/v1").await?;
    std::fs::write(tmp.path().join("credentials/local"), [0xff])?;
    assert!(matches!(
        k.prompt(&sid, "request", "go").await,
        Err(plasma_kernel::Error::Provider(
            plasma_provider::Error::MissingKey { .. }
        ))
    ));
    assert_eq!(k.reader().await?.session(&sid)?.val.unwrap().status, "idle");
    assert!(
        !k.reader()
            .await?
            .aggregate(&sid)?
            .iter()
            .any(|e| e.kind == kind::TURN_STARTED)
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn cancellation_during_provider_retry_stays_interrupted() -> Test {
    let tmp = tempfile::tempdir()?;
    let (url, server) = serve(429, 1, 60).await?;
    let (k, sid, _) = open(&tmp, &url).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "request", "go").await?;
    until(&mut rx, kind::STEP_RETRYING).await?;
    assert!(k.interrupt(&sid));
    let done = until(&mut rx, kind::TURN_FINISHED).await?;
    assert_eq!(server.await?, 1);
    assert_eq!(done["reason"], "interrupted");
    assert!(done.get("cause").is_none());
    assert!(done.get("error").is_none());
    let events = k.reader().await?.aggregate(&sid)?;
    let failed: Vec<_> = events
        .iter()
        .filter(|e| e.kind == kind::STEP_FAILED)
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].data["aborted"], true);
    assert_eq!(failed[0].data["retryable"], true);
    assert_eq!(k.reader().await?.session(&sid)?.val.unwrap().status, "idle");
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == kind::TURN_FINISHED)
            .count(),
        1
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn usage_spent_by_a_failed_attempt_counts_toward_the_retried_step() -> Test {
    let tmp = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let server = tokio::spawn(async move {
        for index in 0..2 {
            let (mut socket, _) = listener.accept().await?;
            let mut bytes = Vec::new();
            loop {
                let mut buf = [0; 8192];
                let n = socket.read(&mut buf).await?;
                if n == 0 {
                    return Err(std::io::Error::other("closed request"));
                }
                bytes.extend_from_slice(&buf[..n]);
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let length = String::from_utf8_lossy(&bytes[..end])
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|n| n.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if bytes.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let frames: Vec<Value> = if index == 0 {
                vec![
                    json!({"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1}}}),
                    json!({"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}),
                ]
            } else {
                vec![
                    json!({"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1}}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}),
                    json!({"type":"message_stop"}),
                ]
            };
            socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n").await?;
            for f in &frames {
                socket
                    .write_all(format!("data: {f}\n\n").as_bytes())
                    .await?;
                socket.flush().await?;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            socket.shutdown().await?;
        }
        Ok::<_, std::io::Error>(())
    });
    let (k, sid, _) = open_wire(&tmp, &url, Wire::Anthropic).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "request", "go").await?;
    until(&mut rx, kind::TURN_FINISHED).await?;
    server.await??;
    let events = k.reader().await?.aggregate(&sid)?;
    let step = events
        .iter()
        .find(|e| e.kind == kind::STEP_FINISHED)
        .ok_or("no step.finished")?;
    assert_eq!(step.data["usage"]["input"], 200);
    assert_eq!(step.data["usage"]["output"], 6);
    k.shutdown().await;
    Ok(())
}
