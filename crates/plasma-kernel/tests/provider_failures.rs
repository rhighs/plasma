#![allow(
    clippy::unwrap_used,
    reason = "integration test helpers panic directly on setup failure"
)]

mod common;

use std::time::Duration;

use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::broadcast;

type Test = Result<(), Box<dyn std::error::Error>>;

async fn serve(
    status: u16,
    count: usize,
    retry_after: u32,
) -> Result<(String, tokio::task::JoinHandle<usize>), std::io::Error> {
    let (listener, addr, _) = common::Server::bind().await?;
    let url = format!("http://{addr}/v1?api_key=url-secret");
    let task = tokio::spawn(async move {
        for _ in 0..count {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = common::read_http(&mut socket).await.unwrap();
            let body = json!({"error":{"message":format!("Authorization: Bearer body-secret {}", "x".repeat(10_000)),"api_key":"key-secret"}}).to_string();
            common::write_http_error(&mut socket, status, retry_after, &body)
                .await
                .unwrap();
        }
        count
    });
    Ok((url, task))
}

async fn open(
    tmp: &tempfile::TempDir,
    url: &str,
) -> Result<(Kernel, String), Box<dyn std::error::Error>> {
    open_wire(tmp, url, Wire::OpenaiChat).await
}

async fn open_wire(
    tmp: &tempfile::TempDir,
    url: &str,
    wire: Wire,
) -> Result<(Kernel, String), Box<dyn std::error::Error>> {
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
    let k = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = k
        .create(NewSession {
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    Ok((k, sid))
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
        let (k, sid) = open(&tmp, &url).await?;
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
        k.shutdown().await;
        drop(k);
        let (k, _) = open(&tmp, &url).await?;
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
async fn a_rejection_names_the_error_type_and_stores_no_provider_message() -> Test {
    let openai =
        json!({"message":"body-secret","type":"invalid_request_error","code":"model_not_found"});
    for (wire, error, code) in [
        (
            Wire::Anthropic,
            json!({"message":"body-secret","type":"invalid_request_error"}),
            " (invalid_request_error)",
        ),
        (
            Wire::OpenaiChat,
            openai,
            " (invalid_request_error, model_not_found)",
        ),
        (
            Wire::Gemini,
            json!({"message":"body-secret","code":400,"status":"INVALID_ARGUMENT"}),
            " (INVALID_ARGUMENT)",
        ),
        (
            Wire::OpenaiChat,
            json!({"message":"body-secret","type":"Bearer body-secret"}),
            "",
        ),
    ] {
        let tmp = tempfile::tempdir()?;
        let body = json!({"type":"error","error":error}).to_string();
        let server = common::Server::spawn(move |mut socket| {
            let body = body.clone();
            async move {
                let _ = common::read_http(&mut socket).await.unwrap();
                common::write_http_error(&mut socket, 400, 0, &body)
                    .await
                    .unwrap();
            }
        })
        .await?;
        let (k, sid) = open_wire(&tmp, &server.url, wire).await?;
        let mut rx = k.subscribe();
        let expected = format!("provider returned HTTP 400{code}");
        k.prompt(&sid, "request", "go").await?;
        assert_eq!(
            until(&mut rx, kind::TURN_FINISHED).await?["error"],
            expected
        );
        k.compact(&sid).await?;
        assert_eq!(
            until(&mut rx, kind::TURN_FINISHED).await?["error"],
            expected
        );
        let events = k.reader().await?.aggregate(&sid)?;
        let failed: Vec<_> = events
            .iter()
            .filter(|e| e.kind == kind::STEP_FAILED)
            .map(|e| &e.data["error"])
            .collect();
        assert_eq!(failed, [&expected, &expected]);
        let text = serde_json::to_string(&events.iter().map(|e| &e.data).collect::<Vec<_>>())?;
        assert!(!text.contains("body-secret"), "{text}");
        k.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn gemini_api_key_daily_quota_fails_once_as_a_plan_limit() -> Test {
    let tmp = tempfile::tempdir()?;
    let (listener, _, url) = common::Server::bind().await?;
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&hits);
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = common::read_http(&mut socket).await.unwrap();
            let body = json!({"error":{"code":429,"message":"You exceeded your current quota.","status":"RESOURCE_EXHAUSTED","details":[{"@type":"type.googleapis.com/google.rpc.QuotaFailure","violations":[{"quotaId":"GenerateRequestsPerDayPerProjectPerModel-FreeTier","quotaValue":"50"}]},{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"0s"}]}}).to_string();
            let head = format!(
                "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        }
    });
    let (k, sid) = open_wire(&tmp, &url, Wire::Gemini).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "request", "go").await?;
    let done = until(&mut rx, kind::TURN_FINISHED).await?;
    assert_eq!(done["reason"], "failed");
    assert_eq!(done["retryable"], false);
    let msg = done["error"].as_str().unwrap_or_default();
    assert!(
        msg.starts_with(
            "Gemini API key quota exhausted (GenerateRequestsPerDayPerProjectPerModel-FreeTier)"
        ),
        "{done}"
    );
    let events = k.reader().await?.aggregate(&sid)?;
    assert!(!events.iter().any(|e| e.kind == kind::STEP_RETRYING));
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    server.abort();
    k.shutdown().await;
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
        let (listener, _, url) = common::Server::bind().await?;
        let server = tokio::spawn(async move {
            let count = if retryable { 2 } else { 1 };
            for index in 0..count {
                let (mut socket, _) = listener.accept().await?;
                let _ = common::read_http(&mut socket).await?;
                let body = if index == 0 {
                    common::chunk(
                        json!({"type":"response.failed","response":{"error":{"code":code,"message":"temporary fixture failure"}}}),
                    )
                } else {
                    "data: {\"type\":\"response.output_text.delta\",\"delta\":\"done once\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[]}}\n\n".into()
                };
                socket.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await?;
            }
            Ok::<_, std::io::Error>(count)
        });
        let (k, sid) = open_wire(&tmp, &url, Wire::OpenaiResponses).await?;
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
    use tokio::io::{AsyncBufReadExt, BufReader};

    let tmp = tempfile::tempdir()?;
    let marker = tmp.path().join("retry-invocations.txt");
    let command = r"printf '%s\n' invoked >> retry-invocations.txt && printf '%s\n' 'committed fixture result'";
    let (listener, _, url) = common::Server::bind().await?;
    let (k, sid) = open_wire(&tmp, &url, Wire::OpenaiResponses).await?;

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
            assert_eq!(history.len(), 2, "{history:?}");
            assert_eq!(
                history[0],
                &json!({
                    "type": "function_call", "call_id": call_id,
                    "name": "shell", "arguments": args.to_string()
                })
            );
            assert_eq!(history[1]["type"], "function_call_output");
            assert_eq!(history[1]["call_id"], call_id);
            assert!(
                history[1]["output"].as_str().is_some_and(|s| {
                    s == output || s.starts_with(&format!("{output}\n<plasma-state "))
                }),
                "{}",
                history[1]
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
    let (k, sid) = open(&tmp, "http://127.0.0.1:1/v1").await?;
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
    let (k, sid) = open(&tmp, &url).await?;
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
    let (listener, _, url) = common::Server::bind().await?;
    let server = tokio::spawn(async move {
        for index in 0..2 {
            let (mut socket, _) = listener.accept().await?;
            let _ = common::read_http(&mut socket).await?;
            let frames: Vec<String> = if index == 0 {
                vec![
                    json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":1}})
                        .to_string(),
                    json!({"error":{"message":"Overloaded","type":"server_error","code":"503"}})
                        .to_string(),
                ]
            } else {
                vec![
                    json!({"choices":[{"index":0,"delta":{"content":"ok"}}]}).to_string(),
                    json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}).to_string(),
                    json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":5}})
                        .to_string(),
                    "[DONE]".to_owned(),
                ]
            };
            socket.write_all(common::SSE_HEAD.as_bytes()).await?;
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
    let (k, sid) = open_wire(&tmp, &url, Wire::OpenaiChat).await?;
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
