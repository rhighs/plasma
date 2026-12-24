use std::time::{Duration, Instant};

use futures_util::StreamExt;
use plasma_provider::{
    Auth, Delta, Effort, Error, Finish, Key, Message, ModelRequest, Part, Provider, Reasoning,
    Role, Style, Tool, Usage, Wire, catalog, http_client, read_patches, stream,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;
mod common;
use common::serve;

type Test = Result<(), Box<dyn std::error::Error>>;

const IDLE: Duration = Duration::from_secs(5);

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

fn fixture(name: &str) -> std::io::Result<Vec<Vec<u8>>> {
    let bytes = std::fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    Ok(bytes.chunks(13).map(<[u8]>::to_vec).collect())
}

fn provider(wire: Wire, base_url: &str) -> Provider {
    Provider {
        name: "test".into(),
        wire,
        base_url: base_url.into(),
        auth: Auth::Key {
            env: "PLASMA_TEST_UNSET_KEY".into(),
            header: None,
        },
        headers: vec![("x-extra".into(), "1".into())],
        models: Vec::new(),
        reasoning: Reasoning::default(),
    }
}

fn request() -> ModelRequest {
    ModelRequest {
        model: "m".into(),
        system: Some("be brief".into()),
        messages: vec![
            Message {
                role: Role::User,
                parts: vec![Part::Text("hi".into())],
            },
            Message {
                role: Role::Assistant,
                parts: vec![
                    Part::Text("ok".into()),
                    Part::ToolCall {
                        id: "c0".into(),
                        name: "read".into(),
                        input: json!({ "path": "b" }),
                        extra: None,
                    },
                ],
            },
            Message {
                role: Role::User,
                parts: vec![
                    Part::ToolResult {
                        id: "c0".into(),
                        output: "data".into(),
                        is_error: false,
                    },
                    Part::Text("next".into()),
                ],
            },
        ],
        tools: vec![Tool {
            name: "read".into(),
            description: "Read a file".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
        }],
        max_tokens: Some(1000),
        effort: None,
        budget: None,
        clear: None,
        cache_key: None,
    }
}

fn fixture_for(wire: Wire) -> &'static str {
    match wire {
        Wire::Anthropic => "anthropic.sse",
        Wire::Gemini => "gemini.sse",
        Wire::OpenaiChat => "openai_chat.sse",
        Wire::OpenaiResponses => "openai_responses.sse",
    }
}

type Sent = (Vec<Result<Delta, Error>>, String);

async fn replay(
    wire: Wire,
    chunks: Vec<Vec<u8>>,
    req: &ModelRequest,
) -> Result<Sent, Box<dyn std::error::Error>> {
    let (url, server) = serve(SSE_HEAD, chunks, Duration::ZERO).await?;
    let key = Key::new("sk-test");
    let provider = provider(wire, &format!("{url}/v1"));
    let s = stream(&http_client()?, &provider, Some(&key), req, IDLE).await?;
    let out = s.collect().await;
    Ok((out, server.await??))
}

async fn run(wire: Wire, name: &str) -> Result<Sent, Box<dyn std::error::Error>> {
    replay(wire, fixture(name)?, &request()).await
}

async fn sent(wire: Wire, req: &ModelRequest) -> Result<Value, Box<dyn std::error::Error>> {
    let (_, raw) = replay(wire, fixture(fixture_for(wire))?, req).await?;
    Ok(serde_json::from_str(
        raw.split("\r\n\r\n").nth(1).ok_or("no body")?,
    )?)
}

#[tokio::test]
async fn tool_result_images_reach_every_wire() -> Test {
    let mut req = request();
    req.messages[2].parts.insert(
        1,
        Part::Image {
            media_type: "image/png".into(),
            data: "iVBORw0K".into(),
        },
    );

    let body = sent(Wire::Anthropic, &req).await?;
    let user = &body["messages"][2]["content"];
    assert_eq!(user[0]["type"], "tool_result", "{body}");
    assert_eq!(
        user[0]["content"],
        json!([
            { "type": "text", "text": "data" },
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "iVBORw0K" } },
        ])
    );
    assert_eq!(user[1]["text"], "next", "{body}");
    assert_eq!(user.as_array().map(Vec::len), Some(2), "{body}");

    let body = sent(Wire::OpenaiChat, &req).await?;
    let msgs = body["messages"].as_array().ok_or("messages")?;
    let tool = msgs
        .iter()
        .position(|m| m["role"] == "tool")
        .ok_or("tool")?;
    assert_eq!(msgs[tool]["content"], "data");
    assert_eq!(msgs[tool + 1]["role"], "user");
    assert_eq!(
        msgs[tool + 1]["content"],
        json!([
            { "type": "text", "text": "next" },
            { "type": "image_url", "image_url": { "url": "data:image/png;base64,iVBORw0K" } },
        ])
    );

    let body = sent(Wire::OpenaiResponses, &req).await?;
    let input = body["input"].as_array().ok_or("input")?;
    let out = input
        .iter()
        .position(|i| i["type"] == "function_call_output")
        .ok_or("function_call_output")?;
    assert_eq!(
        input[out],
        json!({
            "type": "function_call_output",
            "call_id": "c0",
            "output": [
                { "type": "input_text", "text": "data" },
                { "type": "input_image", "image_url": "data:image/png;base64,iVBORw0K" },
            ],
        })
    );
    assert_eq!(input[out + 1], json!({ "role": "user", "content": "next" }));

    let body = sent(Wire::Gemini, &req).await?;
    let contents = body["contents"].as_array().ok_or("contents")?;
    let fr = contents
        .iter()
        .position(|c| c["parts"][0].get("functionResponse").is_some())
        .ok_or("functionResponse")?;
    assert_eq!(
        contents[fr]["parts"][1],
        json!({ "inlineData": { "mimeType": "image/png", "data": "iVBORw0K" } }),
        "{body}"
    );
    assert_eq!(contents[fr]["parts"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        contents[fr + 1],
        json!({ "role": "user", "parts": [{ "text": "next" }] })
    );

    Ok(())
}

#[tokio::test]
async fn prompt_images_reach_the_responses_wire() -> Test {
    let mut req = request();
    req.messages[0].parts.push(Part::Image {
        media_type: "image/png".into(),
        data: "iVBORw0K".into(),
    });
    let body = sent(Wire::OpenaiResponses, &req).await?;
    assert_eq!(
        body["input"][1],
        json!({
            "role": "user",
            "content": [
                { "type": "input_text", "text": "hi" },
                { "type": "input_image", "image_url": "data:image/png;base64,iVBORw0K" },
            ],
        }),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_output_cap_field_follows_the_provider_style() -> Test {
    let path = std::env::temp_dir().join(format!("plasma-chat-cap-{}.toml", std::process::id()));
    for (name, base, style, cap, absent) in [
        (
            "openai",
            None,
            "style = \"openai\"\n",
            "max_completion_tokens",
            "max_tokens",
        ),
        (
            "openai-compatible",
            None,
            "",
            "max_tokens",
            "max_completion_tokens",
        ),
        (
            "direct-chat",
            Some("https://api.openai.com/v1"),
            "",
            "max_completion_tokens",
            "max_tokens",
        ),
        (
            "lookalike-gateway",
            Some("https://api.openai.com.example/v1"),
            "",
            "max_tokens",
            "max_completion_tokens",
        ),
        (
            "nondefault-port",
            Some("https://api.openai.com:8443/v1"),
            "",
            "max_tokens",
            "max_completion_tokens",
        ),
        (
            "direct-chat-override",
            Some("https://api.openai.com/v1"),
            "style = \"default\"\n",
            "max_tokens",
            "max_completion_tokens",
        ),
    ] {
        let (url, server) = serve(SSE_HEAD, fixture("openai_chat.sse")?, Duration::ZERO).await?;
        let local = format!("{url}/v1");
        let base = base.unwrap_or(&local);
        std::fs::write(
            &path,
            format!(
                "[providers.{name}]\nwire = \"openai-chat\"\nbase_url = \"{base}\"\n{style}\n[[providers.{name}.models]]\nid = \"gpt-5\"\nwire = \"openai-chat\"\nmax_output = 1000\nefforts = [\"low\"]\n"
            ),
        )?;
        let patches = read_patches(&path);
        std::fs::remove_file(&path)?;
        let mut provider = catalog(&patches?, &path)?
            .into_iter()
            .find(|p| p.name == name)
            .ok_or("missing provider")?;
        let mut req = ModelRequest {
            model: "gpt-5".into(),
            max_tokens: None,
            ..request()
        };
        provider.tune(&mut req, &Effort::LOW);
        provider.base_url = local;
        let out = stream(&http_client()?, &provider, None, &req, IDLE).await?;
        ok(out.collect().await)?;
        let raw = server.await??;
        let body: Value = serde_json::from_str(raw.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
        assert_eq!(body[cap], 1000, "{name}: {body}");
        assert!(body.get(absent).is_none(), "{name}: {body}");
        assert_eq!(body["reasoning_effort"], "low", "{name}: {body}");
    }
    Ok(())
}

async fn refused(head: &str) -> Result<Error, Box<dyn std::error::Error>> {
    let (url, _server) = serve(head, Vec::new(), Duration::ZERO).await?;
    let provider = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    match stream(&http_client()?, &provider, None, &request(), IDLE).await {
        Err(e) => Ok(e),
        Ok(_) => Err("expected an HTTP error".into()),
    }
}

fn expected() -> Vec<Delta> {
    vec![
        Delta::Text("Hello".into()),
        Delta::Text(" world".into()),
        Delta::ToolStart {
            idx: 0,
            id: "call_1".into(),
            name: "read".into(),
        },
        Delta::ToolArgs {
            idx: 0,
            fragment: "{\"path\":".into(),
        },
        Delta::ToolArgs {
            idx: 0,
            fragment: "\"a.txt\"}".into(),
        },
        Delta::ToolEnd { idx: 0 },
        Delta::Usage(Usage {
            input: 10,
            output: 5,
            cache_read: 2,
            cache_write: 0,
            reasoning: 0,
            charge: None,
        }),
        Delta::Finish(Finish::ToolUse),
    ]
}

fn ok(out: Vec<Result<Delta, Error>>) -> Result<Vec<Delta>, Error> {
    out.into_iter().collect()
}

#[tokio::test]
async fn missing_usage_is_not_a_reported_zero() -> Test {
    for (wire, missing, zero) in [
        (
            Wire::OpenaiChat,
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            r#"data: {"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":0}}"#,
        ),
        (
            Wire::OpenaiResponses,
            "",
            r#"data: {"type":"response.completed","response":{"usage":{"input_tokens":0,"output_tokens":0}}}"#,
        ),
    ] {
        let without = if matches!(wire, Wire::OpenaiResponses) {
            "data: {\"type\":\"response.completed\",\"response\":{}}\n\n"
        } else {
            missing
        };
        for (body, expected) in [
            (without.to_string(), None),
            (format!("{zero}\n\n{missing}"), Some(Usage::default())),
        ] {
            let (result, _) = replay(wire, vec![body.into_bytes()], &request()).await?;
            let deltas = ok(result)?;
            assert!(
                deltas.iter().any(|d| matches!(d, Delta::Finish(_))),
                "{wire:?}"
            );
            let usage = deltas
                .iter()
                .filter_map(|d| match d {
                    Delta::Usage(u) => Some(*u),
                    _ => None,
                })
                .next_back();
            assert_eq!(usage, expected, "{wire:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn every_wire_yields_the_same_deltas() -> Test {
    let (c, _) = run(Wire::OpenaiChat, fixture_for(Wire::OpenaiChat)).await?;
    let (r, _) = run(Wire::OpenaiResponses, fixture_for(Wire::OpenaiResponses)).await?;
    assert_eq!(ok(c)?, expected());
    assert_eq!(ok(r)?, expected());
    Ok(())
}

async fn gemini_refused(extra: &str, body: &str) -> Result<Error, Box<dyn std::error::Error>> {
    let head = format!(
        "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let (url, _server) = serve(&head, Vec::new(), Duration::ZERO).await?;
    let provider = provider(Wire::Gemini, &format!("{url}/v1beta"));
    match stream(&http_client()?, &provider, None, &request(), IDLE).await {
        Err(e) => Ok(e),
        Ok(_) => Err("expected an HTTP error".into()),
    }
}

fn gemini_quota(quota_id: &str, delay: &str) -> String {
    format!(
        r#"{{"error":{{"code":429,"message":"You exceeded your current quota.","status":"RESOURCE_EXHAUSTED","details":[{{"@type":"type.googleapis.com/google.rpc.QuotaFailure","violations":[{{"quotaMetric":"generativelanguage.googleapis.com/generate_content_free_tier_requests","quotaId":"{quota_id}","quotaValue":"50"}}]}},{{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"{delay}"}}]}}}}"#
    )
}

#[tokio::test]
async fn gemini_quota_429s_are_plan_limits_and_rate_429s_wait_for_retry_delay() -> Test {
    let daily = gemini_quota("GenerateRequestsPerDayPerProjectPerModel-FreeTier", "33s");
    let err = gemini_refused("", &daily).await?;
    assert!(matches!(err, Error::PlanLimit(_)), "{err}");
    assert!(!err.retryable(), "{err}");
    assert!(
        err.to_string().contains(
            "Gemini API key quota exhausted (GenerateRequestsPerDayPerProjectPerModel-FreeTier)"
        ),
        "{err}"
    );
    let minute = gemini_quota("GenerateRequestsPerMinutePerProjectPerModel-FreeTier", "7s");
    let err = gemini_refused("", &minute).await?;
    assert!(err.retryable(), "{err}");
    assert!(
        matches!(err, Error::Http { status: 429, retry_after: Some(d), .. } if d == Duration::from_secs(7)),
        "{err}"
    );
    let fractional = gemini_quota(
        "GenerateRequestsPerMinutePerProjectPerModel-FreeTier",
        "1.5s",
    );
    let err = gemini_refused("", &fractional).await?;
    assert!(
        matches!(err, Error::Http { retry_after: Some(d), .. } if d == Duration::from_millis(1500)),
        "{err}"
    );
    let err = gemini_refused("retry-after: 2\r\n", &minute).await?;
    assert!(
        matches!(err, Error::Http { status: 429, retry_after: Some(d), .. } if d == Duration::from_secs(2)),
        "{err}"
    );
    Ok(())
}

#[tokio::test]
async fn idle_stream_times_out() -> Test {
    let first = b"data: {\"choices\":[{\"delta\":{}}]}\n\n".to_vec();
    let (url, _server) = serve(
        SSE_HEAD,
        vec![first, b"\n".to_vec()],
        Duration::from_secs(3),
    )
    .await?;
    let idle = Duration::from_millis(200);
    let provider = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    let out: Vec<_> = stream(&http_client()?, &provider, None, &request(), idle)
        .await?
        .collect()
        .await;
    assert!(
        matches!(out.as_slice(), [Err(Error::Timeout(d))] if *d == idle),
        "{out:?}"
    );
    Ok(())
}

#[tokio::test]
async fn response_head_timeout_fails_within_idle() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move {
        let Ok((_sock, _)) = listener.accept().await else {
            return;
        };
        std::future::pending::<()>().await;
    });
    let idle = Duration::from_millis(120);
    let provider = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    let started = Instant::now();
    let res = stream(&http_client()?, &provider, None, &request(), idle).await;
    server.abort();
    assert!(
        matches!(res, Err(Error::Timeout(d)) if d == idle),
        "expected Timeout({idle:?}), got {}",
        match res {
            Ok(_) => "Ok(DeltaStream)".to_owned(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    Ok(())
}

#[tokio::test]
async fn keepalive_only_stream_times_out() -> Test {
    let (url, server) = serve(
        SSE_HEAD,
        vec![b": ping\n\n".to_vec(); 100],
        Duration::from_millis(20),
    )
    .await?;
    let idle = Duration::from_millis(120);
    let provider = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    let started = Instant::now();
    let s = stream(&http_client()?, &provider, None, &request(), idle).await?;
    let out: Vec<_> = tokio::time::timeout(Duration::from_secs(1), s.collect()).await?;
    server.abort();
    assert!(
        matches!(out.as_slice(), [Err(Error::Timeout(d))] if *d == idle),
        "{out:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    Ok(())
}

fn event(v: Value) -> Vec<u8> {
    format!("data: {v}\n\n").into_bytes()
}

#[tokio::test]
async fn long_thinking_with_live_empty_events_completes() -> Test {
    let mut chunks = vec![
        event(
            json!({ "type": "message_start", "message": { "usage": { "input_tokens": 10, "output_tokens": 1 } } }),
        ),
        event(
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "", "signature": "" } }),
        ),
    ];
    for _ in 0..5 {
        chunks.push(event(json!({ "type": "ping" })));
        chunks.extend(vec![
            event(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "" } }));
            3
        ]);
    }
    chunks.extend([
        event(json!({ "type": "content_block_stop", "index": 0 })),
        event(json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } })),
        event(json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "hi" } })),
        event(json!({ "type": "content_block_stop", "index": 1 })),
        event(json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 900 } })),
        event(json!({ "type": "message_stop" })),
    ]);
    let (url, server) = serve(SSE_HEAD, chunks, Duration::from_millis(50)).await?;
    let idle = Duration::from_millis(300);
    let provider = provider(Wire::Anthropic, &format!("{url}/v1"));
    let started = Instant::now();
    let out: Vec<_> = stream(&http_client()?, &provider, None, &request(), idle)
        .await?
        .collect()
        .await;
    server.abort();
    assert_eq!(texts(&out).1, "hi", "{out:?}");
    assert_eq!(ok(out)?.last(), Some(&Delta::Finish(Finish::Stop)));
    assert!(started.elapsed() > idle);
    Ok(())
}

#[tokio::test]
async fn thinking_tokens_are_reported() -> Test {
    let chunks = vec![
        event(
            json!({ "type": "message_start", "message": { "usage": { "input_tokens": 10, "output_tokens": 1 } } }),
        ),
        event(
            json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 900, "output_tokens_details": { "thinking_tokens": 880 } } }),
        ),
        event(json!({ "type": "message_stop" })),
    ];
    let deltas = ok(replay(Wire::Anthropic, chunks, &request()).await?.0)?;
    let last = deltas.iter().rev().find_map(|d| match d {
        Delta::Usage(u) => Some((u.output, u.reasoning)),
        _ => None,
    });
    assert_eq!(last, Some((900, 880)));
    Ok(())
}

#[tokio::test]
async fn steady_deltas_longer_than_idle_complete_without_timing_out() -> Test {
    let mut chunks =
        vec![b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n".to_vec(); 10];
    chunks.push(
        b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
            .to_vec(),
    );
    let (url, server) = serve(SSE_HEAD, chunks, Duration::from_millis(25)).await?;
    let idle = Duration::from_millis(120);
    let provider = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    let started = Instant::now();
    let out: Vec<_> = stream(&http_client()?, &provider, None, &request(), idle)
        .await?
        .collect()
        .await;
    server.await??;
    let deltas = ok(out)?;
    let text: String = deltas
        .iter()
        .filter_map(|d| match d {
            Delta::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "x".repeat(10));
    assert_eq!(deltas.last(), Some(&Delta::Finish(Finish::Stop)));
    assert!(
        started.elapsed() >= idle,
        "expected stream duration >= {idle:?}, got {:?}",
        started.elapsed()
    );
    Ok(())
}

#[tokio::test]
async fn a_429_for_an_exhausted_quota_is_not_retried() -> Test {
    let body = "{\"error\":{\"code\":\"insufficient_quota\"}}";
    let e = refused(&format!(
        "HTTP/1.1 429 Too Many Requests\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    ))
    .await?;
    assert!(matches!(e, Error::Http { status: 429, .. }), "{e}");
    assert!(!e.retryable());
    Ok(())
}

#[tokio::test]
async fn http_errors_retry_only_when_the_status_says_so() -> Test {
    let body = "{\"error\":{\"message\":\"bad key\"}}";
    let e = refused(&format!(
        "HTTP/1.1 401 Unauthorized\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    ))
    .await?;
    assert!(!e.retryable());
    assert!(
        matches!(&e, Error::Http { status: 401, body, .. } if body.contains("bad key")),
        "{e}"
    );
    let e = refused("HTTP/1.1 429 Too Many Requests\r\nretry-after: 7\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await?;
    assert!(e.retryable());
    assert!(
        matches!(e, Error::Http { status: 429, retry_after: Some(d), .. } if d == Duration::from_secs(7))
    );
    for (status, retry) in [
        (400, false),
        (404, false),
        (408, true),
        (409, true),
        (500, true),
        (501, false),
        (504, true),
        (505, false),
        (520, true),
        (521, true),
        (522, true),
        (523, true),
        (524, true),
        (525, false),
        (529, true),
    ] {
        let e = refused(&format!(
            "HTTP/1.1 {status} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        ))
        .await?;
        assert!(
            matches!(e, Error::Http { status: s, .. } if s == status),
            "{e}"
        );
        assert_eq!(e.retryable(), retry, "{status}");
    }
    Ok(())
}

#[tokio::test]
async fn a_request_that_cannot_be_built_is_not_retried() -> Test {
    let (url, server) = serve("", Vec::new(), Duration::ZERO).await?;
    for wire in [Wire::OpenaiChat, Wire::OpenaiResponses] {
        let res = stream(
            &http_client()?,
            &provider(wire, &url),
            Some(&Key::new("bad\nkey")),
            &request(),
            IDLE,
        )
        .await;
        let Err(e) = res else {
            return Err("expected the request to fail".into());
        };
        assert!(matches!(e, Error::Request(_)), "{e:?}");
        assert!(!e.retryable(), "{e}");
    }
    server.abort();
    Ok(())
}

#[tokio::test]
async fn error_frames_and_truncation_are_classified() -> Test {
    let mut cut = fixture("openai_responses.sse")?.concat();
    let end = String::from_utf8_lossy(&cut)
        .find("event: response.completed")
        .ok_or("fixture")?;
    cut.truncate(end);
    let (out, _) = replay(Wire::OpenaiResponses, vec![cut], &request()).await?;
    assert!(matches!(out.last(), Some(Err(Error::Truncated))), "{out:?}");

    let mut cut = fixture("openai_responses.sse")?.concat();
    let end = String::from_utf8_lossy(&cut)
        .find("event: response.completed")
        .ok_or("fixture")?;
    cut.truncate(end + 35);
    let (out, _) = replay(Wire::OpenaiResponses, vec![cut], &request()).await?;
    assert!(
        matches!(out.last(), Some(Err(e @ Error::Truncated)) if e.retryable()),
        "{out:?}"
    );

    for (code, retry) in [
        ("408", true),
        ("409", true),
        ("504", true),
        ("522", true),
        ("501", false),
        ("400", false),
    ] {
        let frame = format!(
            "data: {{\"error\": {{\"message\": \"upstream\", \"code\": {code}}}}}\n\ndata: [DONE]\n\n"
        );
        let (out, _) = replay(Wire::OpenaiChat, vec![frame.into_bytes()], &request()).await?;
        assert!(
            matches!(out.as_slice(), [Err(e)] if e.retryable() == retry),
            "{code}: {out:?}"
        );
    }

    for (kind, code, retry) in [
        ("rate_limit_error", "429", true),
        ("invalid_request_error", "400", false),
    ] {
        let frame = format!(
            "data: {{\"error\": {{\"message\": \"Error processing stream start\", \"type\": \"{kind}\", \"param\": null, \"code\": \"{code}\"}}}}\n\ndata: [DONE]\n\n"
        );
        let (out, _) = replay(Wire::OpenaiChat, vec![frame.into_bytes()], &request()).await?;
        let want = format!("Error processing stream start ({kind} {code})");
        assert!(
            matches!(out.as_slice(), [Err(e)] if e.retryable() == retry && e.to_string().ends_with(&want)),
            "{out:?}"
        );
    }

    for (code, retry) in [
        ("rate_limit_exceeded", true),
        ("server_error", true),
        ("invalid_request_error", false),
        ("invalid_prompt", false),
        ("unknown_error", false),
    ] {
        for kind in [None, Some("invalid_request_error")] {
            let with_code = format!("Upstream could not complete the response: {code}");
            for message in [
                "Upstream could not complete the response",
                &with_code,
                "",
                " \t\n",
            ] {
                let error = json!({ "code": code, "type": kind, "message": message });
                let failed = format!(
                    "event: response.failed\ndata: {}\n\n",
                    json!({ "type": "response.failed", "response": { "status": "failed", "error": error } })
                );
                let (out, _) =
                    replay(Wire::OpenaiResponses, vec![failed.into_bytes()], &request()).await?;
                let [Err(failure)] = out.as_slice() else {
                    return Err(format!("expected one stream failure for {error}: {out:?}").into());
                };
                assert_eq!(failure.retryable(), retry, "{error}: {failure}");
                let detail = match failure {
                    Error::Overloaded(detail) if retry => detail,
                    Error::Provider(detail) if !retry => detail,
                    _ => return Err(format!("unexpected error for {error}: {failure:?}").into()),
                };
                assert!(detail.contains(code), "{error}: {failure}");
                if message.trim().is_empty() {
                    let decoded: Value = serde_json::from_str(detail)
                        .map_err(|e| format!("invalid fallback for {error}: {detail:?}: {e}"))?;
                    assert_eq!(decoded, error, "fallback detail: {detail:?}");
                } else {
                    let expected = match (kind, message == with_code) {
                        (Some(kind), true) if kind != code => format!("{message} ({kind})"),
                        (Some(_), true) => message.to_owned(),
                        (Some(kind), false) => format!("{message} ({kind} {code})"),
                        (None, true) => message.to_owned(),
                        (None, false) => format!("{message} ({code})"),
                    };
                    assert_eq!(detail, &expected, "{error}: {failure}");
                }
            }
        }
    }
    Ok(())
}

fn texts(out: &[Result<Delta, Error>]) -> (String, String) {
    let (mut thought, mut said) = (String::new(), String::new());
    for d in out {
        match d {
            Ok(Delta::Reasoning(t)) => thought.push_str(t),
            Ok(Delta::Text(t)) => said.push_str(t),
            _ => {}
        }
    }
    (thought, said)
}

#[tokio::test]
async fn stalled_http_error_bodies_preserve_status_and_retry_after() -> Test {
    for wire in [Wire::OpenaiChat, Wire::OpenaiResponses] {
        for prefix in ["", "4\r\nbusy\r\n"] {
            let (url, server) = serve(
                "HTTP/1.1 429 Too Many Requests\r\nretry-after: 7\r\ntransfer-encoding: chunked\r\n\r\n",
                vec![prefix.as_bytes().to_vec()],
                Duration::from_secs(5),
            )
            .await?;
            let result = tokio::time::timeout(
                Duration::from_secs(2),
                stream(
                    &http_client()?,
                    &provider(wire, &url),
                    None,
                    &request(),
                    Duration::from_millis(100),
                ),
            )
            .await;
            server.abort();
            let Err(error) = result? else {
                return Err("expected HTTP error".into());
            };
            assert!(error.retryable());
            match error {
                Error::Http {
                    status,
                    body,
                    retry_after,
                } => {
                    assert_eq!(status, 429);
                    assert_eq!(body, if prefix.is_empty() { "" } else { "busy" });
                    assert_eq!(retry_after, Some(Duration::from_secs(7)));
                }
                other => return Err(format!("expected HTTP error, got {other:?}").into()),
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn oversized_http_error_body_stops_before_eof() -> Test {
    for text in ["x".repeat(9000), "😀".repeat(2250)] {
        let chunk = format!("{:x}\r\n{text}\r\n", text.len());
        let (url, server) = serve(
            "HTTP/1.1 401 Unauthorized\r\nretry-after: 3\r\ntransfer-encoding: chunked\r\n\r\n",
            vec![chunk.into_bytes()],
            Duration::from_secs(5),
        )
        .await?;
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            stream(
                &http_client()?,
                &provider(Wire::OpenaiChat, &url),
                None,
                &request(),
                IDLE,
            ),
        )
        .await;
        server.abort();
        let Err(error) = result? else {
            return Err("expected HTTP error".into());
        };
        assert!(!error.retryable());
        match error {
            Error::Http {
                status,
                body,
                retry_after,
            } => {
                assert_eq!(status, 401);
                assert_eq!(body, text.chars().take(2000).collect::<String>());
                assert_eq!(retry_after, Some(Duration::from_secs(3)));
            }
            other => return Err(format!("expected HTTP error, got {other:?}").into()),
        }
    }
    Ok(())
}

#[tokio::test]
async fn truncated_http_error_body_keeps_partial_diagnostic() -> Test {
    let (url, server) = serve(
        "HTTP/1.1 503 Service Unavailable\r\ntransfer-encoding: chunked\r\n\r\n",
        vec![b"4\r\nbusy\r\n".to_vec()],
        Duration::ZERO,
    )
    .await?;
    let result = stream(
        &http_client()?,
        &provider(Wire::OpenaiChat, &url),
        None,
        &request(),
        IDLE,
    )
    .await;
    server.await??;
    let Err(error) = result else {
        return Err("expected HTTP error".into());
    };
    assert!(error.retryable());
    assert!(
        matches!(error, Error::Http { status: 503, body, retry_after: None } if body == "busy")
    );
    Ok(())
}

#[tokio::test]
async fn responses_reasoning_summaries_stream_as_reasoning_with_parts_apart() -> Test {
    let (out, _) = run(Wire::OpenaiResponses, "openai_responses_reasoning.sse").await?;
    assert_eq!(
        texts(&out),
        (
            "**Weighing the retry policy**\n\nBackoff doubles each attempt.".into(),
            "Use exponential backoff.".into()
        )
    );
    let signed: Vec<_> = out
        .iter()
        .filter_map(|d| match d {
            Ok(Delta::Signature(s)) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(signed, ["enc-1"], "the encrypted reasoning is kept");
    Ok(())
}

#[tokio::test]
async fn responses_emit_reasoning_before_a_completion_arrives() -> Test {
    let frame = b"event: response.reasoning_summary_text.delta\ndata: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Weighing the retry policy\"}\n\n".to_vec();
    let (url, server) = serve(SSE_HEAD, vec![frame], Duration::ZERO).await?;
    let mut deltas = stream(
        &http_client()?,
        &provider(Wire::OpenaiResponses, &url),
        None,
        &request(),
        IDLE,
    )
    .await?;
    assert!(
        matches!(deltas.next().await, Some(Ok(Delta::Reasoning(text))) if text == "Weighing the retry policy")
    );
    assert!(matches!(deltas.next().await, Some(Err(Error::Truncated))));
    server.await??;
    Ok(())
}

#[tokio::test]
async fn chat_think_tags_and_reasoning_details_become_reasoning() -> Test {
    let (out, _) = run(Wire::OpenaiChat, "openai_chat_think.sse").await?;
    assert_eq!(texts(&out), ("Check 17*23.".into(), "It is 391.".into()));
    let (out, _) = run(Wire::OpenaiChat, "openai_chat_details.sse").await?;
    assert_eq!(texts(&out), ("Look closer.".into(), "<think>kept".into()));
    let (out, _) = run(Wire::OpenaiChat, "openai_chat_opencode_go.sse").await?;
    assert_eq!(
        texts(&out),
        (
            "Weighing the retry policyIt needs a backoff. Then I will call the tool.".into(),
            String::new()
        )
    );
    assert!(
        out.iter().any(|d| matches!(d, Ok(Delta::ToolStart { .. }))),
        "the tool call in the encrypted-reasoning chunk still starts"
    );
    Ok(())
}

#[test]
fn a_chat_gateway_takes_the_built_in_levels_of_known_families_capped_at_high() {
    let gateway = provider(Wire::OpenaiChat, "http://localhost:1");
    let tuned = |c: &Provider, model: &str, want: Effort| -> Option<Effort> {
        let mut req = ModelRequest {
            model: model.into(),
            ..request()
        };
        c.tune(&mut req, &want);
        req.effort
    };
    for (model, want) in [
        ("anthropic/claude-opus-4-5", Some(Effort::HIGH)),
        ("openai/gpt-5.6-terra", Some(Effort::HIGH)),
        ("llama-3.3-70b", None),
    ] {
        assert_eq!(tuned(&gateway, model, Effort::MAX), want, "{model}");
    }
    assert_eq!(
        tuned(&gateway, "claude-sonnet-5-5", Effort::LOW),
        Some(Effort::LOW)
    );
}

#[tokio::test]
async fn claude_chat_gateways_send_an_output_limit_above_the_thinking_budget() -> Test {
    let mut gateway = provider(Wire::OpenaiChat, "http://localhost:1");
    for (model, output) in [
        ("claude-haiku-4-5", 64_000),
        ("anthropic/claude-haiku-4-5", 64_000),
        ("claude-sonnet-4-5", 64_000),
        ("anthropic/claude-sonnet-4-5", 64_000),
        ("claude-sonnet-4-20250514", 64_000),
        ("anthropic/claude-opus-4-1-20250805", 32_000),
        ("claude-3-7-sonnet-20250219", 64_000),
        ("claude-3-5-sonnet-20241022", 8_192),
        ("claude-3-5-haiku-20241022", 8_192),
        ("claude-3-opus-20240229", 4_096),
        ("claude-3-sonnet-20240229", 4_096),
        ("claude-3-haiku-20240307", 4_096),
    ] {
        let mut req = ModelRequest {
            model: model.into(),
            ..request()
        };
        gateway.tune(&mut req, &Effort::HIGH);
        let body = sent(Wire::OpenaiChat, &req).await?;
        assert_eq!(body["model"], model);
        assert_eq!(body["max_tokens"], output);
        assert_eq!(gateway.spec(model).context, Some(200_000));
    }
    gateway.models.push(plasma_provider::Model {
        id: "claude-haiku-4-5".into(),
        max_output: Some(48_000),
        context: Some(100_000),
        ..Default::default()
    });
    let mut req = ModelRequest {
        model: "claude-haiku-4-5".into(),
        ..request()
    };
    gateway.tune(&mut req, &Effort::HIGH);
    assert_eq!(sent(Wire::OpenaiChat, &req).await?["max_tokens"], 48_000);
    assert_eq!(gateway.spec(&req.model).context, Some(100_000));
    Ok(())
}

#[tokio::test]
async fn openai_chat_latest_models_send_their_smaller_output_limit() -> Test {
    let openai = provider(Wire::OpenaiResponses, "http://localhost:1");
    for (model, output, context) in [
        ("gpt-5-chat-latest", 16_384, 128_000),
        ("gpt-5.1-chat-latest", 16_384, 128_000),
        ("gpt-5.2-chat-latest", 16_384, 128_000),
        ("gpt-5.3-chat-latest", 16_384, 128_000),
        ("gpt-5", 128_000, 400_000),
        ("gpt-5.5", 128_000, 1_050_000),
    ] {
        let mut req = ModelRequest {
            model: model.into(),
            ..request()
        };
        openai.tune(&mut req, &Effort::MEDIUM);
        let body = sent(Wire::OpenaiResponses, &req).await?;
        assert_eq!(body["max_output_tokens"], output, "{model}");
        assert_eq!(openai.spec(model).context, Some(context), "{model}");
    }
    Ok(())
}

fn said(t: &str) -> Message {
    Message {
        role: Role::User,
        parts: vec![Part::Text(t.into())],
    }
}

fn step(thought: &str, signature: Option<&str>, id: &str) -> [Message; 2] {
    [
        Message {
            role: Role::Assistant,
            parts: vec![
                Part::Reasoning {
                    text: thought.into(),
                    signature: signature.map(Into::into),
                },
                Part::ToolCall {
                    id: id.into(),
                    name: "read".into(),
                    input: json!({ "path": "b" }),
                    extra: None,
                },
            ],
        },
        Message {
            role: Role::User,
            parts: vec![Part::ToolResult {
                id: id.into(),
                output: "data".into(),
                is_error: false,
            }],
        },
    ]
}

#[tokio::test]
async fn current_turn_reasoning_stays_append_only_for_a_chat_model() -> Test {
    let mut messages = vec![said("do it")];
    messages.extend(step("plan one", None, "c0"));
    messages.extend(step("plan two", None, "c1"));
    let req = ModelRequest {
        messages,
        ..request()
    };
    let body = sent(Wire::OpenaiChat, &req).await?;
    let carried: Vec<_> = body["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .filter_map(|m| m.get("reasoning_content"))
        .collect();
    assert_eq!(carried, [&json!("plan one"), &json!("plan two")], "{body}");

    let (url, server) = serve(SSE_HEAD, fixture("openai_chat.sse")?, Duration::ZERO).await?;
    let mut or = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    or.reasoning.style = Style::Openrouter;
    ok(stream(&http_client()?, &or, None, &req, IDLE)
        .await?
        .collect()
        .await)?;
    let raw = server.await??;
    assert!(!raw.contains("reasoning_content"), "{raw}");

    let mut req = req;
    req.messages.push(said("now something else"));
    let body = sent(Wire::OpenaiChat, &req).await?;
    assert!(
        !body.to_string().contains("reasoning_content"),
        "a new prompt starts without it: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn openrouter_merges_reasoning_details_caches_claude_and_reports_its_charge() -> Test {
    let details = json!([
        {
            "type": "reasoning.text", "text": "Look closer.", "signature": "sig",
            "format": "anthropic-claude-v1", "index": 0,
        },
        { "type": "reasoning.text", "text": "Again.", "index": 0 },
        { "type": "reasoning.encrypted", "data": "opaque", "id": "r1", "index": 1 },
    ]);
    let fragments = [
        json!([{
            "type": "reasoning.text", "text": "Look ", "signature": null,
            "format": "anthropic-claude-v1", "index": 0,
        }]),
        json!([{ "type": "reasoning.text", "text": "closer.", "format": null, "index": 0 }]),
        json!([{ "type": "reasoning.text", "signature": "sig", "index": 0 }]),
        json!([details[1], details[2]]),
    ];
    let stored = details.as_array().ok_or("details")?.clone();
    let mut req = request();
    req.messages[1]
        .parts
        .push(Part::ReasoningDetails(stored.clone()));
    let ask = async |style: Style,
                     model: &str,
                     usage: Value|
           -> Result<(Vec<Delta>, Value), Box<dyn std::error::Error>> {
        let sse: String = fragments
            .iter()
            .map(|d| json!({ "choices": [{ "delta": { "reasoning_details": d } }] }))
            .chain([
                json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }),
                json!({ "choices": [], "usage": usage }),
            ])
            .map(|v| format!("data: {v}\n\n"))
            .chain(["data: [DONE]\n\n".to_owned()])
            .collect();
        let (url, server) = serve(SSE_HEAD, vec![sse.into_bytes()], Duration::ZERO).await?;
        let mut c = provider(Wire::OpenaiChat, &format!("{url}/v1"));
        c.reasoning.style = style;
        let req = ModelRequest {
            model: model.into(),
            ..req.clone()
        };
        let out = ok(stream(&http_client()?, &c, None, &req, IDLE)
            .await?
            .collect()
            .await)?;
        let raw = server.await??;
        let body = serde_json::from_str(raw.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
        Ok((out, body))
    };
    let charge = |out: &[Delta]| {
        out.iter().find_map(|d| match d {
            Delta::Usage(u) => u.charge,
            _ => None,
        })
    };
    let paid = json!({ "prompt_tokens": 10, "completion_tokens": 5, "cost": 0.25 });
    let byok = json!({
        "prompt_tokens": 10, "completion_tokens": 5, "cost": 0.25, "is_byok": true,
    });

    let claude = "anthropic/claude-opus-5.6";
    let (out, body) = ask(Style::Openrouter, claude, paid.clone()).await?;
    assert_eq!(
        out[out.len() - 2..],
        [Delta::ReasoningDetails(stored), Delta::Finish(Finish::Stop)]
    );
    assert_eq!(charge(&out), Some(0.25));
    assert_eq!(body["cache_control"], json!({ "type": "ephemeral" }));
    assert_eq!(body["messages"][2]["reasoning_details"], details, "{body}");

    let (out, body) = ask(Style::Openrouter, "openai/gpt-6.2-sol", byok).await?;
    assert_eq!(charge(&out), None);
    assert!(body.get("cache_control").is_none(), "{body}");
    assert_eq!(body["messages"][2]["reasoning_details"], details, "{body}");

    let (out, body) = ask(Style::Default, claude, paid).await?;
    assert_eq!(charge(&out), None);
    assert!(
        !out.iter().any(|d| matches!(d, Delta::ReasoningDetails(_))),
        "{out:?}"
    );
    assert!(body.get("cache_control").is_none(), "{body}");
    assert!(!body.to_string().contains("reasoning_details"), "{body}");
    Ok(())
}

#[tokio::test]
async fn chat_round_trips_signed_thinking_blocks() -> Test {
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"thinking_blocks\":[{\"type\":\"thinking\",\"thinking\":\"plan\",\"signature\":\"sig-1\"}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"thinking_blocks\":[{\"type\":\"redacted_thinking\",\"data\":\"opaque\"}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![sse.as_bytes().to_vec()], &request()).await?;
    let out: Vec<Delta> = out.into_iter().collect::<Result<_, _>>()?;
    assert!(out.contains(&Delta::Reasoning("plan".into())), "{out:?}");
    assert!(out.contains(&Delta::Signature("sig-1".into())), "{out:?}");
    assert!(out.contains(&Delta::Redacted("opaque".into())), "{out:?}");

    let mut messages = vec![said("do it")];
    let mut first = step("plan", Some("sig-1"), "c0");
    first[0].parts.insert(1, Part::Redacted("opaque".into()));
    messages.extend(first);
    let req = ModelRequest {
        messages,
        ..request()
    };
    let body = sent(Wire::OpenaiChat, &req).await?;
    let assistant = body["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .find(|m| m["role"] == "assistant")
        .ok_or("no assistant")?;
    assert_eq!(
        assistant["thinking_blocks"],
        json!([
            { "type": "thinking", "thinking": "plan", "signature": "sig-1" },
            { "type": "redacted_thinking", "data": "opaque" }
        ]),
        "{body}"
    );
    assert!(assistant.get("reasoning_content").is_none(), "{body}");
    Ok(())
}

#[tokio::test]
async fn responses_request_summaries_without_overriding_default_effort() -> Test {
    for model in ["gpt-5", "gpt-5.5", "o3"] {
        let req = ModelRequest {
            model: model.into(),
            ..request()
        };
        let body = sent(Wire::OpenaiResponses, &req).await?;
        assert_eq!(body["reasoning"], json!({"summary": "auto"}), "{model}");
        assert_eq!(
            body["include"],
            json!(["reasoning.encrypted_content"]),
            "{model}"
        );
    }
    let req = ModelRequest {
        model: "gpt-4.1".into(),
        ..request()
    };
    let body = sent(Wire::OpenaiResponses, &req).await?;
    assert!(body.get("reasoning").is_none(), "{body}");
    assert!(body.get("include").is_none(), "{body}");
    Ok(())
}

#[tokio::test]
async fn responses_get_back_every_turns_encrypted_reasoning() -> Test {
    let mut messages = vec![said("first")];
    messages.extend(step("summary", Some("enc-old"), "c0"));
    messages.push(Message {
        role: Role::Assistant,
        parts: vec![Part::Reasoning {
            text: "cut off".into(),
            signature: Some("enc-alone".into()),
        }],
    });
    messages.push(said("second"));
    messages.extend(step("summary", Some("enc-new"), "c1"));
    let req = ModelRequest {
        messages,
        effort: Some(Effort::LOW),
        budget: None,
        clear: None,
        cache_key: None,
        ..request()
    };
    let body = sent(Wire::OpenaiResponses, &req).await?;
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(
        body["reasoning"],
        json!({"effort": "low", "summary": "auto"})
    );
    let items: Vec<_> = body["input"]
        .as_array()
        .ok_or("no input")?
        .iter()
        .filter(|i| i["type"] == "reasoning")
        .collect();
    assert_eq!(items.len(), 2, "{body}");
    assert_eq!(items[0]["encrypted_content"], "enc-old");
    assert_eq!(items[1]["encrypted_content"], "enc-new");
    assert_eq!(items[1]["summary"][0]["text"], "summary");
    Ok(())
}

#[tokio::test]
async fn responses_round_trip_the_phase_of_an_assistant_message() -> Test {
    let data = concat!(
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"Looking.\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"message\",\"role\":\"assistant\",\"phase\":\"commentary\"}}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    );
    let (out, _) = replay(
        Wire::OpenaiResponses,
        vec![data.as_bytes().to_vec()],
        &request(),
    )
    .await?;
    assert_eq!(
        ok(out)?,
        [
            Delta::Text("Looking.".into()),
            Delta::Phase("commentary".into()),
            Delta::Finish(Finish::Stop),
        ]
    );

    let mut req = request();
    for m in &mut req.messages {
        m.parts.push(Part::Phase("commentary".into()));
    }
    let body = sent(Wire::OpenaiResponses, &req).await?;
    let phased: Vec<_> = body["input"]
        .as_array()
        .ok_or("no input")?
        .iter()
        .filter(|i| i.get("phase").is_some())
        .collect();
    assert_eq!(
        phased,
        [&json!({ "role": "assistant", "content": "ok", "phase": "commentary" })],
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn responses_keep_optional_tool_arguments_optional() -> Test {
    let mut req = request();
    let schema = json!({
        "type": "object",
        "properties": {
            "prompt": { "type": "string" },
            "namespace": { "type": "string" }
        },
        "required": ["prompt"]
    });
    req.tools = vec![Tool {
        name: "recall_run".into(),
        description: String::new(),
        schema: schema.clone(),
    }];
    let body = sent(Wire::OpenaiResponses, &req).await?;
    assert_eq!(body["tools"][0]["strict"], false);
    assert_eq!(body["tools"][0]["parameters"], schema);
    Ok(())
}

#[tokio::test]
async fn openai_drops_lookaround_patterns_and_names_a_nested_error() -> Test {
    let mut req = request();
    req.tools = vec![plasma_provider::Tool {
        name: "invite".into(),
        description: String::new(),
        schema: json!({ "type": "object", "properties": {
            "email": { "type": "string", "pattern": "^(?!.*\\.\\.)[^@]+@[^@]+$" },
            "id": { "type": "string", "pattern": "^[a-z]+$" },
        } }),
    }];
    for wire in [Wire::OpenaiResponses, Wire::OpenaiChat] {
        let body = sent(wire, &req).await?;
        let tools = body["tools"].to_string();
        assert!(!tools.contains("(?!"), "{tools}");
        assert!(tools.contains("^[a-z]+$"), "{tools}");
    }
    let frame = b"event: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"Invalid JSON schema\",\"type\":\"invalid_request_error\",\"code\":\"invalid_json_schema\"}}\n\n".to_vec();
    let (out, _) = replay(Wire::OpenaiResponses, vec![frame], &request()).await?;
    assert!(
        matches!(out.as_slice(), [Err(e)] if e.to_string() == "provider error: Invalid JSON schema (invalid_request_error invalid_json_schema)"),
        "{out:?}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_refusal_stays_visible_during_tagged_reasoning() -> Test {
    let data = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>reasoning\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"refusal\":\"I can't help\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"refusal\":\" with that request.\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let (thought, said) = texts(&out);
    assert_eq!(thought, "reasoning");
    assert_eq!(said, "I can't help with that request.");
    let last = ok(out)?.pop();
    assert_eq!(last, Some(Delta::Finish(Finish::Other("refusal".into()))));
    assert!(matches!(last, Some(Delta::Finish(f)) if f.refused()));
    Ok(())
}

#[tokio::test]
async fn responses_refusal_deltas_are_visible_once() -> Test {
    let data = concat!(
        "event: response.refusal.delta\ndata: {\"type\":\"response.refusal.delta\",\"delta\":\"I can't help\"}\n\n",
        "event: response.refusal.delta\ndata: {\"type\":\"response.refusal.delta\",\"delta\":\" with that request.\"}\n\n",
        "event: response.refusal.done\ndata: {\"type\":\"response.refusal.done\",\"refusal\":\"I can't help with that request.\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n"
    );
    let (out, _) = replay(
        Wire::OpenaiResponses,
        vec![data.as_bytes().to_vec()],
        &request(),
    )
    .await?;
    assert_eq!(texts(&out).1, "I can't help with that request.");
    assert_eq!(
        ok(out)?.last(),
        Some(&Delta::Finish(Finish::Other("refusal".into())))
    );
    Ok(())
}

#[tokio::test]
async fn chat_interleaved_tool_calls_keep_their_arguments() -> Test {
    let data = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"read\",\"arguments\":\"A\"}},{\"index\":1,\"id\":\"b\",\"function\":{\"name\":\"read\",\"arguments\":\"B\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"1\"}},{\"index\":1,\"function\":{\"arguments\":\"2\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let args: Vec<_> = out
        .into_iter()
        .filter_map(|d| match d {
            Ok(Delta::ToolArgs { idx, fragment }) => Some((idx, fragment)),
            _ => None,
        })
        .collect();
    assert_eq!(
        args,
        vec![
            (0, "A".into()),
            (1, "B".into()),
            (0, "1".into()),
            (1, "2".into())
        ]
    );
    Ok(())
}

#[tokio::test]
async fn chat_id_less_calls_at_one_index_stay_separate() -> Test {
    let data = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"a\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"b\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let out = ok(out)?;
    let starts: Vec<_> = out
        .iter()
        .filter_map(|d| match d {
            Delta::ToolStart { idx, id, name } => Some((*idx, id.clone(), name.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 2, "{out:?}");
    assert_eq!((starts[0].0, starts[0].2.as_str()), (0, "read"));
    assert_eq!((starts[1].0, starts[1].2.as_str()), (1, "read"));
    assert_ne!(starts[0].1, starts[1].1);
    let args = |want: u32| -> Result<Value, serde_json::Error> {
        let s: String = out
            .iter()
            .filter_map(|d| match d {
                Delta::ToolArgs { idx, fragment } if *idx == want => Some(fragment.as_str()),
                _ => None,
            })
            .collect();
        serde_json::from_str(&s)
    };
    assert_eq!(args(0)?, json!({"path": "a"}));
    assert_eq!(args(1)?, json!({"path": "b"}));
    let ends: Vec<_> = out
        .iter()
        .filter_map(|d| match d {
            Delta::ToolEnd { idx } => Some(*idx),
            _ => None,
        })
        .collect();
    assert_eq!(ends, vec![0, 1]);
    Ok(())
}

#[tokio::test]
async fn chat_done_without_a_finish_reason_is_a_truncated_stream() -> Test {
    let data = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"write\",\"arguments\":\"{\\\"path\\\":\\\"x\"}}]}}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    assert!(
        out.iter()
            .any(|d| matches!(d, Err(e @ Error::Truncated) if e.retryable())),
        "{out:?}"
    );
    assert!(
        !out.iter()
            .any(|d| matches!(d, Ok(Delta::ToolEnd { .. } | Delta::Finish(_)))),
        "{out:?}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_tool_call_extra_content_comes_back_verbatim_on_the_next_request() -> Test {
    let extra = json!({ "google": { "thought_signature": "c2lnLTE=" } });
    let call = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c0","type":"function","extra_content":extra,"function":{"name":"read","arguments":"{\"path\":\"b\"}"}}]}}]});
    let data = format!(
        "data: {call}\n\ndata: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"tool_calls\"}}]}}\n\ndata: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.into_bytes()], &request()).await?;
    let got = ok(out)?.into_iter().find_map(|d| match d {
        Delta::ToolExtra { idx, extra } => Some((idx, extra)),
        _ => None,
    });
    assert_eq!(got, Some((0, extra.clone())));

    let mut req = request();
    for part in req.messages.iter_mut().flat_map(|m| &mut m.parts) {
        if let Part::ToolCall { extra: e, .. } = part {
            *e = Some(extra.clone());
        }
    }
    let body = sent(Wire::OpenaiChat, &req).await?;
    let calls: Vec<_> = body["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
        .collect();
    assert_eq!(calls.len(), 1, "{body}");
    assert_eq!(calls[0]["extra_content"], extra, "{body}");
    let body = sent(Wire::OpenaiResponses, &req).await?;
    assert!(
        !body.to_string().contains("thought_signature"),
        "OpenaiResponses: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_tool_calls_sharing_an_index_stay_apart() -> Test {
    let data = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"read\",\"arguments\":\"A\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"b\",\"function\":{\"name\":\"glob\",\"arguments\":\"B\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let tools: Vec<_> = ok(out)?
        .into_iter()
        .filter_map(|d| match d {
            Delta::ToolStart { idx, id, .. } => Some((idx, id)),
            Delta::ToolArgs { idx, fragment } => Some((idx, fragment)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tools,
        vec![
            (0, "a".into()),
            (0, "A".into()),
            (1, "b".into()),
            (1, "B".into())
        ]
    );
    Ok(())
}

#[tokio::test]
async fn usage_in_the_chunk_of_an_error_frame_is_still_yielded() -> Test {
    let body = "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\n\ndata: {\"error\":{\"message\":\"boom\",\"code\":\"server_error\"}}\n\n";
    let (out, _) = replay(Wire::OpenaiChat, vec![body.as_bytes().to_vec()], &request()).await?;
    assert!(
        matches!(
            out.as_slice(),
            [
                Ok(Delta::Usage(Usage {
                    input: 7,
                    output: 3,
                    ..
                })),
                Err(_)
            ]
        ),
        "{out:?}"
    );
    Ok(())
}

#[tokio::test]
async fn openai_cache_writes_are_reported_apart_from_uncached_input() -> Test {
    for (wire, data) in [
        (
            Wire::OpenaiChat,
            concat!(
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":5,",
                "\"prompt_tokens_details\":{\"cached_tokens\":40,\"cache_write_tokens\":30}}}\n\n",
                "data: [DONE]\n\n"
            ),
        ),
        (
            Wire::OpenaiChat,
            concat!(
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":5,",
                "\"prompt_tokens_details\":{\"cached_tokens\":40},\"cache_creation_input_tokens\":30}}\n\n",
                "data: [DONE]\n\n"
            ),
        ),
        (
            Wire::OpenaiResponses,
            concat!(
                "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":100,",
                "\"output_tokens\":5,\"input_tokens_details\":{\"cached_tokens\":40,\"cache_write_tokens\":30}}}}\n\n"
            ),
        ),
    ] {
        let (out, _) = replay(wire, vec![data.as_bytes().to_vec()], &request()).await?;
        let usage = ok(out)?.into_iter().find_map(|d| match d {
            Delta::Usage(u) => Some(u),
            _ => None,
        });
        assert_eq!(
            usage,
            Some(Usage {
                input: 30,
                output: 5,
                cache_read: 40,
                cache_write: 30,
                reasoning: 0,
                charge: None,
            }),
            "{wire:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_model_can_take_the_other_openai_wire_than_its_provider() -> Test {
    let model = |id: &str, wire| plasma_provider::Model {
        id: id.into(),
        wire,
        ..Default::default()
    };
    let (url, server) = serve(
        SSE_HEAD,
        fixture("openai_responses_reasoning.sse")?,
        Duration::ZERO,
    )
    .await?;
    let mut provider = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    provider.models = vec![
        model("gpt-6", Some(Wire::OpenaiResponses)),
        model("glm", None),
    ];
    assert_eq!(provider.wire_of("gpt-6"), Wire::OpenaiResponses);
    assert_eq!(provider.wire_of("glm"), Wire::OpenaiChat);
    let req = ModelRequest {
        model: "gpt-6".into(),
        effort: Some(Effort::HIGH),
        budget: None,
        clear: None,
        cache_key: None,
        ..request()
    };
    let key = Key::new("sk-test");
    let out: Vec<_> = stream(&http_client()?, &provider, Some(&key), &req, IDLE)
        .await?
        .collect()
        .await;
    let raw = server.await??;
    assert!(raw.starts_with("POST /v1/responses "), "{raw}");
    assert!(raw.contains(r#""summary":"auto""#), "{raw}");
    assert_eq!(
        texts(&out).0,
        "**Weighing the retry policy**\n\nBackoff doubles each attempt."
    );
    Ok(())
}

fn status(code: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {code}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn sse(name: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut out = SSE_HEAD.as_bytes().to_vec();
    out.extend(fixture(name)?.concat());
    Ok(out)
}

async fn answer(
    sock: &mut tokio::net::TcpStream,
    replies: &[(&str, Vec<u8>)],
) -> std::io::Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = sock.read(&mut tmp).await?;
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        if let Some(end) = text.find("\r\n\r\n") {
            let len = text[..end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")?
                        .trim()
                        .parse()
                        .ok()
                })
                .unwrap_or(0usize);
            if buf.len() >= end + 4 + len {
                break;
            }
        }
        if n == 0 {
            break;
        }
    }
    let raw = String::from_utf8_lossy(&buf).to_string();
    let line = raw.lines().next().unwrap_or_default().to_owned();
    let reply = replies
        .iter()
        .find(|(path, _)| line.contains(path))
        .map_or_else(|| status("404 Not Found", "no route"), |(_, r)| r.clone());
    sock.write_all(&reply).await?;
    sock.shutdown().await?;
    Ok(raw)
}

type Seen = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

async fn gateway(
    responses: Vec<u8>,
    chat: Vec<u8>,
) -> Result<(String, Seen), Box<dyn std::error::Error>> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let seen = Seen::default();
    let log = std::sync::Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let replies = [
                ("/responses", responses.clone()),
                ("/chat/completions", chat.clone()),
            ];
            if let Ok(raw) = answer(&mut sock, &replies).await
                && let Ok(mut log) = log.lock()
            {
                log.push(raw);
            }
        }
    });
    Ok((url, seen))
}

fn paths(seen: &Seen) -> Vec<String> {
    seen.lock()
        .map(|l| {
            l.iter()
                .map(|r| r.split_whitespace().nth(1).unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

async fn ask(provider: &Provider, model: &str) -> Result<Vec<Result<Delta, Error>>, Error> {
    let req = ModelRequest {
        model: model.into(),
        effort: Some(Effort::HIGH),
        budget: None,
        clear: None,
        cache_key: None,
        ..request()
    };
    let key = Key::new("sk-test");
    Ok(stream(&http_client()?, provider, Some(&key), &req, IDLE)
        .await?
        .collect()
        .await)
}

#[tokio::test]
async fn a_gpt_model_on_a_chat_provider_takes_responses_and_others_stay_on_chat() -> Test {
    let (url, seen) = gateway(
        sse("openai_responses_reasoning.sse")?,
        sse("openai_chat.sse")?,
    )
    .await?;
    let mut c = provider(Wire::OpenaiChat, &url);
    c.name = "wire-default".into();
    for model in ["gpt-6", "openai/gpt-5.4", "o3-mini"] {
        assert_eq!(c.wire_of(model), Wire::OpenaiResponses, "{model}");
    }
    for model in [
        "gpt-oss-120b",
        "openai/gpt-oss-20b",
        "glm-5",
        "claude-opus-4-5",
    ] {
        assert_eq!(c.wire_of(model), Wire::OpenaiChat, "{model}");
    }
    ok(ask(&c, "gpt-6").await?)?;
    ok(ask(&c, "glm-5").await?)?;
    assert_eq!(paths(&seen), ["/v1/responses", "/v1/chat/completions"]);
    let raw = seen.lock().map_err(|e| e.to_string())?[0].clone();
    assert!(raw.contains(r#""summary":"auto""#), "{raw}");
    Ok(())
}

#[tokio::test]
async fn a_missing_responses_endpoint_falls_back_to_chat_and_is_remembered() -> Test {
    for (name, code, body) in [
        ("wire-404", "404 Not Found", "not here"),
        ("wire-405", "405 Method Not Allowed", ""),
        (
            "wire-400",
            "400 Bad Request",
            r#"{"error":"Unsupported endpoint: /v1/responses"}"#,
        ),
    ] {
        let (url, seen) = gateway(status(code, body), sse("openai_chat.sse")?).await?;
        let mut c = provider(Wire::OpenaiChat, &url);
        c.name = name.into();
        ok(ask(&c, "gpt-6").await?)?;
        assert_eq!(c.wire_of("gpt-6"), Wire::OpenaiChat, "{name}");
        ok(ask(&c, "gpt-6").await?)?;
        assert_eq!(
            paths(&seen),
            [
                "/v1/responses",
                "/v1/chat/completions",
                "/v1/chat/completions"
            ],
            "{name}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn other_responses_errors_do_not_fall_back() -> Test {
    for (name, code, body, want) in [
        ("wire-401", "401 Unauthorized", "bad key", 401),
        ("wire-429", "429 Too Many Requests", "slow down", 429),
        ("wire-500", "500 Internal Server Error", "boom", 500),
        (
            "wire-400-param",
            "400 Bad Request",
            "Unsupported parameter: reasoning.summary",
            400,
        ),
    ] {
        let (url, seen) = gateway(status(code, body), sse("openai_chat.sse")?).await?;
        let mut c = provider(Wire::OpenaiChat, &url);
        c.name = name.into();
        let Err(Error::Http { status, .. }) = ask(&c, "gpt-6").await else {
            return Err(format!("{name}: expected an HTTP error").into());
        };
        assert_eq!(status, want, "{name}");
        assert_eq!(c.wire_of("gpt-6"), Wire::OpenaiResponses, "{name}");
        assert_eq!(paths(&seen), ["/v1/responses"], "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn an_explicit_model_wire_keeps_gpt_on_chat() -> Test {
    let (url, seen) = gateway(
        sse("openai_responses_reasoning.sse")?,
        sse("openai_chat.sse")?,
    )
    .await?;
    let mut c = provider(Wire::OpenaiChat, &url);
    c.name = "wire-pinned".into();
    c.models = vec![plasma_provider::Model {
        id: "gpt-6".into(),
        wire: Some(Wire::OpenaiChat),
        ..Default::default()
    }];
    assert_eq!(c.wire_of("gpt-6"), Wire::OpenaiChat);
    ok(ask(&c, "gpt-6").await?)?;
    assert_eq!(paths(&seen), ["/v1/chat/completions"]);
    Ok(())
}

#[tokio::test]
async fn providers_that_are_not_plain_openai_chat_are_untouched() -> Test {
    let mut c = provider(Wire::OpenaiChat, "http://x/v1");
    c.reasoning.style = Style::Openrouter;
    assert_eq!(c.wire_of("openai/gpt-5.4"), Wire::OpenaiChat);
    Ok(())
}

#[tokio::test]
async fn a_provider_is_not_marked_when_chat_fails_too() -> Test {
    let (url, seen) = gateway(
        status("404 Not Found", "no such model"),
        status("404 Not Found", "no such model"),
    )
    .await?;
    let mut c = provider(Wire::OpenaiChat, &url);
    c.name = "wire-both-404".into();
    for _ in 0..2 {
        let Err(Error::Http { status, .. }) = ask(&c, "gpt-6").await else {
            return Err("expected an HTTP error".into());
        };
        assert_eq!(status, 404);
    }
    assert_eq!(c.wire_of("gpt-6"), Wire::OpenaiResponses);
    assert_eq!(
        paths(&seen),
        [
            "/v1/responses",
            "/v1/chat/completions",
            "/v1/responses",
            "/v1/chat/completions"
        ]
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_prompt_cache_breakpoints_stay_stable_and_bounded_at_four() -> Test {
    let mut step1 = request();
    step1.messages.push(Message {
        role: Role::Assistant,
        parts: vec![Part::Reasoning {
            text: "unsigned".into(),
            signature: None,
        }],
    });
    step1.messages.push(Message {
        role: Role::User,
        parts: vec![Part::Text(String::new()), Part::Text("follow up".into())],
    });
    let b1 = sent(Wire::Anthropic, &step1).await?;

    let count_cache = |v: &Value| -> usize {
        let mut n = 0;
        if let Some(tools) = v["tools"].as_array() {
            n += tools
                .iter()
                .filter(|t| t.get("cache_control").is_some())
                .count();
        }
        if let Some(sys) = v["system"].as_array() {
            n += sys
                .iter()
                .filter(|s| s.get("cache_control").is_some())
                .count();
        }
        if let Some(msgs) = v["messages"].as_array() {
            for m in msgs {
                if let Some(parts) = m["content"].as_array() {
                    n += parts
                        .iter()
                        .filter(|p| p.get("cache_control").is_some())
                        .count();
                }
            }
        }
        n
    };
    assert_eq!(
        count_cache(&b1),
        4,
        "1 tool + 1 system + 2 user breakpoints: {b1}"
    );
    assert!(
        b1["tools"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(|t| t.get("cache_control"))
            .is_some(),
        "last tool carries cache_control: {b1}"
    );
    assert!(
        b1["messages"].as_array().is_some_and(|ms| ms
            .iter()
            .all(|m| !m["content"].as_array().is_none_or(Vec::is_empty))),
        "no empty message content sent to Anthropic: {b1}"
    );

    let mut step2 = step1.clone();
    step2.messages.extend(step("think", Some("sig-1"), "c2"));
    let b2 = sent(Wire::Anthropic, &step2).await?;
    assert_eq!(
        b1["tools"], b2["tools"],
        "tool prefix must stay byte-identical"
    );
    assert_eq!(
        b1["system"], b2["system"],
        "system prefix must stay byte-identical"
    );
    let m1 = b1["messages"].as_array().ok_or("m1")?;
    let m2 = b2["messages"].as_array().ok_or("m2")?;
    assert_eq!(
        m1.last(),
        m2.get(m1.len() - 1),
        "previous step breakpoint must remain identical so KV cache hits"
    );
    assert_eq!(count_cache(&b2), 4, "breakpoint count stays capped at 4");
    Ok(())
}

#[tokio::test]
async fn anthropic_budget_tokens_never_exceeds_model_output_cap() -> Test {
    let an = provider(Wire::Anthropic, "http://localhost:1");
    for (model, cap) in [
        ("claude-opus-4-1-20250805", 32_000u64),
        ("claude-opus-4-0", 32_000),
        ("claude-sonnet-4-5", 64_000),
    ] {
        for want in [Effort::HIGH, Effort::MAX] {
            let mut req = ModelRequest {
                model: model.into(),
                ..request()
            };
            an.tune(&mut req, &want);
            let body = sent(Wire::Anthropic, &req).await?;
            let max_tokens = body["max_tokens"].as_u64().ok_or("max_tokens")?;
            let budget = body["thinking"]["budget_tokens"]
                .as_u64()
                .ok_or("budget_tokens")?;
            assert!(
                budget >= 1024 && budget < max_tokens && max_tokens <= cap,
                "{model} {want}: budget={budget} max_tokens={max_tokens} cap={cap}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn prompt_cache_key_is_sent_on_responses_and_first_party_openai_chat_only() -> Test {
    let req = ModelRequest {
        cache_key: Some("ses_cache_1".into()),
        ..request()
    };
    let resp_body = sent(Wire::OpenaiResponses, &req).await?;
    assert_eq!(resp_body["prompt_cache_key"], "ses_cache_1");

    let chat_default = sent(Wire::OpenaiChat, &req).await?;
    assert!(chat_default.get("prompt_cache_key").is_none());

    let (url, server) = serve(SSE_HEAD, fixture("openai_chat.sse")?, Duration::ZERO).await?;
    let mut p = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    p.reasoning.style = Style::Openai;
    ok(stream(&http_client()?, &p, None, &req, IDLE)
        .await?
        .collect()
        .await)?;
    let raw = server.await??;
    let body: Value = serde_json::from_str(raw.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
    assert_eq!(body["prompt_cache_key"], "ses_cache_1");
    Ok(())
}

#[tokio::test]
async fn deepseek_carries_all_current_turn_reasoning_and_drops_prior_turn() -> Test {
    let mut messages = vec![said("first turn")];
    messages.extend(step("old plan", None, "c0"));
    messages.push(said("second turn"));
    messages.extend(step("plan a", None, "c1"));
    messages.extend(step("plan b", None, "c2"));
    let req = ModelRequest {
        messages,
        ..request()
    };
    let (url, server) = serve(SSE_HEAD, fixture("openai_chat.sse")?, Duration::ZERO).await?;
    let mut p = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    p.reasoning.style = Style::Deepseek;
    ok(stream(&http_client()?, &p, None, &req, IDLE)
        .await?
        .collect()
        .await)?;
    let raw = server.await??;
    let body: Value = serde_json::from_str(raw.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
    let carried: Vec<&str> = body["messages"]
        .as_array()
        .ok_or("messages")?
        .iter()
        .filter_map(|m| m.get("reasoning_content").and_then(Value::as_str))
        .collect();
    assert_eq!(carried, ["plan a", "plan b"], "{body}");
    Ok(())
}

#[tokio::test]
async fn model_wire_override_governs_tune_and_authorize_headers() -> Test {
    let key = Key::new("sk-test");

    let (url, server) = serve(SSE_HEAD, fixture("anthropic.sse")?, Duration::ZERO).await?;
    let mut p = provider(Wire::OpenaiChat, &format!("{url}/v1"));
    p.models.push(plasma_provider::Model {
        id: "claude-sonnet-4-5".into(),
        wire: Some(Wire::Anthropic),
        ..Default::default()
    });
    let mut req = ModelRequest {
        model: "claude-sonnet-4-5".into(),
        max_tokens: None,
        ..request()
    };
    p.tune(&mut req, &Effort::HIGH);
    assert_eq!(req.effort, None);
    assert_eq!(req.budget, Some(16_384));
    ok(stream(&http_client()?, &p, Some(&key), &req, IDLE)
        .await?
        .collect()
        .await)?;
    let raw = server.await??;
    assert!(raw.starts_with("POST /v1/messages "), "{raw}");
    let lower = raw.to_ascii_lowercase();
    assert!(lower.contains("x-api-key: sk-test"), "{raw}");
    assert!(!lower.contains("authorization: bearer"), "{raw}");

    let (url, server) = serve(SSE_HEAD, fixture("openai_chat.sse")?, Duration::ZERO).await?;
    let mut p = provider(Wire::Anthropic, &format!("{url}/v1"));
    p.models.push(plasma_provider::Model {
        id: "claude-sonnet-4-5".into(),
        wire: Some(Wire::OpenaiChat),
        ..Default::default()
    });
    let mut req = ModelRequest {
        model: "claude-sonnet-4-5".into(),
        max_tokens: None,
        ..request()
    };
    p.tune(&mut req, &Effort::HIGH);
    assert_eq!(req.effort, Some(Effort::HIGH));
    assert_eq!(req.budget, None);
    ok(stream(&http_client()?, &p, Some(&key), &req, IDLE)
        .await?
        .collect()
        .await)?;
    let raw = server.await??;
    assert!(raw.starts_with("POST /v1/chat/completions "), "{raw}");
    let lower = raw.to_ascii_lowercase();
    assert!(lower.contains("authorization: bearer sk-test"), "{raw}");
    assert!(!lower.contains("x-api-key:"), "{raw}");
    Ok(())
}

#[tokio::test]
async fn chat_ignores_empty_finish_reason_and_null_error_and_reads_deepseek_cache_hits() -> Test {
    let data = concat!(
        "data: {\"error\":null,\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}}]},\"finish_reason\":\"\"}]}\n\n",
        "data: {\"error\":null,\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"a.txt\\\"}\"}}]},\"finish_reason\":\"\"}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":5,\"prompt_cache_hit_tokens\":60}}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let deltas = ok(out)?;
    assert_eq!(
        deltas,
        vec![
            Delta::ToolStart {
                idx: 0,
                id: "c1".into(),
                name: "read".into(),
            },
            Delta::ToolArgs {
                idx: 0,
                fragment: "{\"path\":".into(),
            },
            Delta::ToolArgs {
                idx: 0,
                fragment: "\"a.txt\"}".into(),
            },
            Delta::ToolEnd { idx: 0 },
            Delta::Usage(Usage {
                input: 40,
                output: 5,
                cache_read: 60,
                cache_write: 0,
                reasoning: 0,
                charge: None,
            }),
            Delta::Finish(Finish::ToolUse),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn chat_omits_empty_assistant_messages() -> Test {
    let mut req = request();
    req.messages.push(Message {
        role: Role::Assistant,
        parts: vec![Part::Text(String::new())],
    });
    req.messages.push(Message {
        role: Role::Assistant,
        parts: Vec::new(),
    });
    req.messages.push(said("follow up"));
    let body = sent(Wire::OpenaiChat, &req).await?;
    let empty_assistant = body["messages"]
        .as_array()
        .ok_or("messages")?
        .iter()
        .any(|m| {
            m["role"] == "assistant"
                && m["content"].is_null()
                && m.get("tool_calls").is_none()
                && m.get("reasoning_content").is_none()
        });
    assert!(!empty_assistant, "empty assistant message sent: {body}");
    Ok(())
}

#[tokio::test]
async fn chat_tool_call_deltas_handle_reused_ids_missing_ids_and_split_names() -> Test {
    let data = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"read\",\"arguments\":\"A1\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"b\",\"function\":{\"name\":\"glob\",\"arguments\":\"B1\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"arguments\":\"A2\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let deltas = ok(out)?;
    let starts: Vec<_> = deltas
        .iter()
        .filter_map(|d| match d {
            Delta::ToolStart { idx, id, name } => Some((*idx, id.as_str(), name.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(starts, vec![(0, "a", "read"), (1, "b", "glob")]);
    let args: Vec<_> = deltas
        .iter()
        .filter_map(|d| match d {
            Delta::ToolArgs { idx, fragment } => Some((*idx, fragment.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(args, vec![(0, "A1"), (1, "B1"), (0, "A2")]);

    let data = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"re\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"ad\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"path\\\":\\\"x\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"c2\",\"function\":{\"name\":\"get_\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"name\":\"time\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (out, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let deltas = ok(out)?;
    let synth_id = match deltas.first() {
        Some(Delta::ToolStart { idx: 0, id, name }) if name == "read" => id.clone(),
        other => return Err(format!("expected synthetic tool start, got {other:?}").into()),
    };
    assert!(synth_id.starts_with("call_"), "{synth_id}");
    assert_eq!(
        deltas,
        vec![
            Delta::ToolStart {
                idx: 0,
                id: synth_id.clone(),
                name: "read".into(),
            },
            Delta::ToolArgs {
                idx: 0,
                fragment: "{\"path\":\"x\"}".into(),
            },
            Delta::ToolEnd { idx: 0 },
            Delta::ToolStart {
                idx: 1,
                id: "c2".into(),
                name: "get_time".into(),
            },
            Delta::ToolEnd { idx: 1 },
            Delta::Finish(Finish::ToolUse),
        ]
    );
    let (out2, _) = replay(Wire::OpenaiChat, vec![data.as_bytes().to_vec()], &request()).await?;
    let deltas2 = ok(out2)?;
    let synth_id2 = match deltas2.first() {
        Some(Delta::ToolStart { idx: 0, id, .. }) => id.clone(),
        other => return Err(format!("expected second synthetic tool start, got {other:?}").into()),
    };
    assert_ne!(synth_id, synth_id2);
    Ok(())
}

#[tokio::test]
async fn responses_preserve_multiple_reasoning_items_and_handle_cancelled() -> Test {
    let data = concat!(
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"reasoning\",\"encrypted_content\":\"enc-1\"}}\n\n",
        "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"reasoning\",\"encrypted_content\":\"enc-2\"}}\n\n",
        "event: response.cancelled\ndata: {\"type\":\"response.cancelled\",\"response\":{\"status\":\"cancelled\",\"usage\":{\"input_tokens\":10,\"output_tokens\":2}}}\n\n"
    );
    let (out, _) = replay(
        Wire::OpenaiResponses,
        vec![data.as_bytes().to_vec()],
        &request(),
    )
    .await?;
    let deltas = ok(out)?;
    assert_eq!(
        deltas,
        vec![
            Delta::Signature("enc-1".into()),
            Delta::Signature("enc-2".into()),
            Delta::Usage(Usage {
                input: 10,
                output: 2,
                cache_read: 0,
                cache_write: 0,
                reasoning: 0,
                charge: None,
            }),
            Delta::Finish(Finish::Other("cancelled".into())),
        ]
    );

    let req = ModelRequest {
        messages: vec![
            said("start"),
            Message {
                role: Role::Assistant,
                parts: vec![
                    Part::Reasoning {
                        text: "first".into(),
                        signature: Some("enc-1".into()),
                    },
                    Part::Reasoning {
                        text: "second".into(),
                        signature: Some("enc-2".into()),
                    },
                    Part::ToolCall {
                        id: "c1".into(),
                        name: "read".into(),
                        input: json!({ "path": "a" }),
                        extra: None,
                    },
                ],
            },
            Message {
                role: Role::User,
                parts: vec![Part::ToolResult {
                    id: "c1".into(),
                    output: "ok".into(),
                    is_error: false,
                }],
            },
        ],
        ..request()
    };
    let body = sent(Wire::OpenaiResponses, &req).await?;
    let encs: Vec<&str> = body["input"]
        .as_array()
        .ok_or("input")?
        .iter()
        .filter(|i| i["type"] == "reasoning")
        .filter_map(|i| i["encrypted_content"].as_str())
        .collect();
    assert_eq!(encs, ["enc-1", "enc-2"], "{body}");
    Ok(())
}

#[tokio::test]
async fn midstream_insufficient_quota_is_not_retryable() -> Test {
    for frame in [
        "data: {\"error\":{\"message\":\"quota exceeded\",\"type\":\"rate_limit_error\",\"code\":\"insufficient_quota\"}}\n\n",
        "data: {\"error\":{\"message\":\"You exceeded quota (insufficient_quota)\",\"code\":429}}\n\n",
    ] {
        let (out, _) = replay(
            Wire::OpenaiChat,
            vec![frame.as_bytes().to_vec()],
            &request(),
        )
        .await?;
        assert!(
            matches!(out.as_slice(), [Err(e @ Error::Provider(_))] if !e.retryable()),
            "{out:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn stream_trims_trailing_slash_preserves_query_and_parses_retry_after_variants() -> Test {
    let (url, server) = serve(SSE_HEAD, fixture("openai_chat.sse")?, Duration::ZERO).await?;
    let p = provider(
        Wire::OpenaiChat,
        &format!("{url}/openai/v1/?api-version=2025-01-01"),
    );
    ok(stream(&http_client()?, &p, None, &request(), IDLE)
        .await?
        .collect()
        .await)?;
    let raw = server.await??;
    assert!(
        raw.starts_with("POST /openai/v1/chat/completions?api-version=2025-01-01 "),
        "{raw}"
    );

    let e = refused("HTTP/1.1 429 Too Many Requests\r\nretry-after-ms: 1250\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await?;
    assert!(
        matches!(e, Error::Http { status: 429, retry_after: Some(d), .. } if d == Duration::from_millis(1250)),
        "{e:?}"
    );
    let e = refused("HTTP/1.1 429 Too Many Requests\r\nretry-after: 1.5\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await?;
    assert!(
        matches!(e, Error::Http { status: 429, retry_after: Some(d), .. } if d == Duration::from_millis(1500)),
        "{e:?}"
    );
    Ok(())
}

#[tokio::test]
async fn no_responses_cache_is_keyed_by_base_url_and_cleared_by_forget() -> Test {
    let (url_a, _) = gateway(status("404 Not Found", "no route"), sse("openai_chat.sse")?).await?;
    let (url_b, _) = gateway(
        sse("openai_responses_reasoning.sse")?,
        sse("openai_chat.sse")?,
    )
    .await?;
    let mut pa = provider(Wire::OpenaiChat, &url_a);
    pa.name = "wire-keyed".into();
    ok(ask(&pa, "gpt-6").await?)?;
    assert_eq!(pa.wire_of("gpt-6"), Wire::OpenaiChat);

    let mut pb = provider(Wire::OpenaiChat, &url_b);
    pb.name = "wire-keyed".into();
    assert_eq!(pb.wire_of("gpt-6"), Wire::OpenaiResponses);

    let dir = std::env::temp_dir().join(format!("plasma-forget-{}", std::process::id()));
    plasma_provider::forget(&dir, &pa);
    assert_eq!(pa.wire_of("gpt-6"), Wire::OpenaiResponses);
    Ok(())
}

#[tokio::test]
async fn gemini_wire_streams_text_thinking_signatures_and_parallel_tools() -> Test {
    let req = ModelRequest {
        model: "gemini-4-neon".into(),
        ..request()
    };
    let (out, raw) = replay(Wire::Gemini, fixture("gemini_thinking.sse")?, &req).await?;
    assert!(
        raw.starts_with("POST /v1/models/gemini-4-neon:streamGenerateContent?alt=sse "),
        "{raw}"
    );
    let lower = raw.to_ascii_lowercase();
    assert!(lower.contains("x-goog-api-key: sk-test"), "{raw}");
    assert!(!lower.contains("authorization:"), "{raw}");
    assert_eq!(
        ok(out)?,
        vec![
            Delta::Reasoning("Check the file first.".into()),
            Delta::Signature("sig_reason_1".into()),
            Delta::Text("Let me read it.".into()),
            Delta::ToolStart {
                idx: 0,
                id: "call_g1".into(),
                name: "read".into(),
            },
            Delta::ToolExtra {
                idx: 0,
                extra: json!({ "google": { "thought_signature": "sig_call_1" } }),
            },
            Delta::ToolArgs {
                idx: 0,
                fragment: r#"{"path":"Cargo.toml"}"#.into(),
            },
            Delta::ToolEnd { idx: 0 },
            Delta::ToolStart {
                idx: 1,
                id: "call_g2".into(),
                name: "glob".into(),
            },
            Delta::ToolArgs {
                idx: 1,
                fragment: r#"{"pattern":"*.rs"}"#.into(),
            },
            Delta::ToolEnd { idx: 1 },
            Delta::Usage(Usage {
                input: 60,
                output: 50,
                cache_read: 40,
                cache_write: 0,
                reasoning: 30,
                charge: None,
            }),
            Delta::Finish(Finish::ToolUse),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn gemini_wire_replays_signatures_fallbacks_call_ids_and_user_turns_by_model_generation()
-> Test {
    let signed_req = ModelRequest {
        model: "gemini-4-neon".into(),
        messages: vec![
            Message {
                role: Role::User,
                parts: vec![Part::Text("hi".into())],
            },
            Message {
                role: Role::Assistant,
                parts: vec![
                    Part::Reasoning {
                        text: "plan".into(),
                        signature: Some("sig_r".into()),
                    },
                    Part::Reasoning {
                        text: String::new(),
                        signature: Some("sig_t".into()),
                    },
                    Part::Text("calling".into()),
                    Part::ToolCall {
                        id: "c1".into(),
                        name: "read".into(),
                        input: json!({ "path": "a.rs" }),
                        extra: Some(json!({ "google": { "thought_signature": "sig_c1" } })),
                    },
                    Part::ToolCall {
                        id: "c2".into(),
                        name: "glob".into(),
                        input: json!({ "pattern": "*.rs" }),
                        extra: None,
                    },
                ],
            },
            Message {
                role: Role::User,
                parts: vec![
                    Part::ToolResult {
                        id: "c1".into(),
                        output: "ok".into(),
                        is_error: false,
                    },
                    Part::ToolResult {
                        id: "c2".into(),
                        output: "boom".into(),
                        is_error: true,
                    },
                    Part::Text("continue".into()),
                ],
            },
        ],
        ..request()
    };
    let body = sent(Wire::Gemini, &signed_req).await?;
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "be brief");
    let contents = body["contents"].as_array().ok_or("contents")?;
    assert_eq!(contents.len(), 4, "{body}");
    assert_eq!(contents[1]["role"], "model");
    let model_parts = contents[1]["parts"].as_array().ok_or("model parts")?;
    assert_eq!(model_parts[0]["thought"], true);
    assert_eq!(model_parts[0]["thoughtSignature"], "sig_r");
    assert_eq!(model_parts[1]["text"], "calling");
    assert_eq!(model_parts[1]["thoughtSignature"], "sig_t");
    assert_eq!(model_parts[2]["functionCall"]["id"], "c1");
    assert_eq!(model_parts[2]["thoughtSignature"], "sig_c1");
    assert_eq!(model_parts[3]["functionCall"]["id"], "c2");
    assert!(model_parts[3].get("thoughtSignature").is_none(), "{body}");
    assert_eq!(contents[2]["role"], "user");
    assert_eq!(contents[2]["parts"][0]["functionResponse"]["id"], "c1");
    assert_eq!(contents[2]["parts"][0]["functionResponse"]["name"], "read");
    assert_eq!(
        contents[2]["parts"][0]["functionResponse"]["response"]["output"],
        "ok"
    );
    assert_eq!(contents[2]["parts"][1]["functionResponse"]["id"], "c2");
    assert_eq!(contents[2]["parts"][1]["functionResponse"]["name"], "glob");
    assert_eq!(
        contents[2]["parts"][1]["functionResponse"]["response"]["error"],
        "boom"
    );
    assert_eq!(contents[3]["role"], "user");
    assert_eq!(contents[3]["parts"][0]["text"], "continue");

    let unsigned_req = ModelRequest {
        model: "gemini-4-neon".into(),
        messages: vec![
            Message {
                role: Role::User,
                parts: vec![Part::Text("hi".into())],
            },
            Message {
                role: Role::Assistant,
                parts: vec![
                    Part::ToolCall {
                        id: "c1".into(),
                        name: "read".into(),
                        input: json!({ "path": "a.rs" }),
                        extra: None,
                    },
                    Part::ToolCall {
                        id: "c2".into(),
                        name: "glob".into(),
                        input: json!({ "pattern": "*.rs" }),
                        extra: None,
                    },
                ],
            },
            Message {
                role: Role::User,
                parts: vec![
                    Part::ToolResult {
                        id: "c1".into(),
                        output: "a".into(),
                        is_error: false,
                    },
                    Part::ToolResult {
                        id: "c2".into(),
                        output: "b".into(),
                        is_error: false,
                    },
                ],
            },
        ],
        ..request()
    };
    let body = sent(Wire::Gemini, &unsigned_req).await?;
    assert_eq!(
        body["contents"][1]["parts"][0]["thoughtSignature"],
        "skip_thought_signature_validator"
    );
    assert!(
        body["contents"][1]["parts"][1]
            .get("thoughtSignature")
            .is_none()
    );

    let legacy_req = ModelRequest {
        model: "gemini-2.5-pro".into(),
        ..unsigned_req
    };
    let body = sent(Wire::Gemini, &legacy_req).await?;
    assert!(
        body["contents"][1]["parts"][0]["functionCall"]
            .get("id")
            .is_none()
    );
    assert!(
        body["contents"][1]["parts"][0]
            .get("thoughtSignature")
            .is_none()
    );
    assert!(
        body["contents"][2]["parts"][0]["functionResponse"]
            .get("id")
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn gemini_wire_normalizes_json_schemas_for_parameters_json_schema() -> Test {
    let req = ModelRequest {
        model: "gemini-3.8-flash".into(),
        tools: vec![Tool {
            name: "complex".into(),
            description: "Complex schema".into(),
            schema: json!({
                "type": "object",
                "$defs": {
                    "Node": {
                        "type": "object",
                        "properties": {
                            "must": { "$ref": "#/$defs/Node" },
                            "opt": { "$ref": "#/$defs/Node" },
                            "list": { "type": "array", "items": { "$ref": "#/$defs/Node" } }
                        },
                        "required": ["must", "undeclared"]
                    }
                },
                "properties": {
                    "count": { "type": "integer", "minimum": 1, "exclusiveMinimum": true },
                    "tuple": { "type": "array", "items": [{ "type": "string" }], "additionalItems": { "type": "number" } },
                    "pat": { "type": "string", "pattern": "^(?!bad)[a-z]+$" }
                },
                "required": ["count", "ghost"]
            }),
        }],
        ..request()
    };
    let body = sent(Wire::Gemini, &req).await?;
    let schema = &body["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"];
    assert_eq!(schema["required"], json!(["count"]), "{schema}");
    assert_eq!(schema["properties"]["count"]["exclusiveMinimum"], 1);
    assert!(schema["properties"]["count"].get("minimum").is_none());
    assert_eq!(
        schema["properties"]["tuple"]["prefixItems"],
        json!([{ "type": "string" }])
    );
    assert_eq!(
        schema["properties"]["tuple"]["items"],
        json!({ "type": "number" })
    );
    assert!(schema["properties"]["pat"].get("pattern").is_none());
    assert_eq!(schema["$defs"]["Node"]["required"], json!(["must"]));
    assert_eq!(schema["$defs"]["Node"]["properties"]["must"], json!({}));
    assert_eq!(
        schema["$defs"]["Node"]["properties"]["opt"]["$ref"],
        "#/$defs/Node"
    );
    assert_eq!(
        schema["$defs"]["Node"]["properties"]["list"]["items"]["$ref"],
        "#/$defs/Node"
    );
    Ok(())
}

#[tokio::test]
async fn gemini_wire_handles_errors_truncation_missing_usage_and_query_params() -> Test {
    let missing = "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"ok\"}]},\"finishReason\":\"STOP\"}]}\n\n";
    let (out, _) = replay(Wire::Gemini, vec![missing.as_bytes().to_vec()], &request()).await?;
    let deltas = ok(out)?;
    assert_eq!(
        deltas,
        vec![Delta::Text("ok".into()), Delta::Finish(Finish::Stop)]
    );

    let zero = "data: {\"candidates\":[{\"finishReason\":\"MAX_TOKENS\"}],\"usageMetadata\":{\"promptTokenCount\":0,\"candidatesTokenCount\":0}}\n\n";
    let (out, _) = replay(Wire::Gemini, vec![zero.as_bytes().to_vec()], &request()).await?;
    let deltas = ok(out)?;
    assert_eq!(
        deltas,
        vec![
            Delta::Usage(Usage::default()),
            Delta::Finish(Finish::Length)
        ]
    );

    let truncated = "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"half\"}]}}]}\n\n";
    let (out, _) = replay(
        Wire::Gemini,
        vec![truncated.as_bytes().to_vec()],
        &request(),
    )
    .await?;
    assert!(matches!(out.last(), Some(Err(Error::Truncated))), "{out:?}");

    let malformed = "data: {\"candidates\":[{\"finishReason\":\"MALFORMED_FUNCTION_CALL\"}]}\n\n";
    let (out, _) = replay(
        Wire::Gemini,
        vec![malformed.as_bytes().to_vec()],
        &request(),
    )
    .await?;
    assert!(
        matches!(out.as_slice(), [Err(e @ Error::Provider(_))] if !e.retryable()),
        "{out:?}"
    );

    let overloaded =
        "data: {\"error\":{\"code\":503,\"message\":\"busy\",\"status\":\"UNAVAILABLE\"}}\n\n";
    let (out, _) = replay(
        Wire::Gemini,
        vec![overloaded.as_bytes().to_vec()],
        &request(),
    )
    .await?;
    assert!(
        matches!(out.as_slice(), [Err(e @ Error::Overloaded(_))] if e.retryable()),
        "{out:?}"
    );

    let bad_arg = "data: {\"error\":{\"code\":400,\"message\":\"bad schema\",\"status\":\"INVALID_ARGUMENT\"}}\n\n";
    let (out, _) = replay(Wire::Gemini, vec![bad_arg.as_bytes().to_vec()], &request()).await?;
    assert!(
        matches!(out.as_slice(), [Err(e @ Error::Provider(_))] if !e.retryable()),
        "{out:?}"
    );

    let blocked = "data: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}\n\n";
    let (out, _) = replay(Wire::Gemini, vec![blocked.as_bytes().to_vec()], &request()).await?;
    assert_eq!(
        ok(out)?,
        vec![Delta::Finish(Finish::Other("SAFETY".into()))]
    );

    let (url, server) = serve(SSE_HEAD, fixture("gemini.sse")?, Duration::ZERO).await?;
    let p = provider(Wire::Gemini, &format!("{url}/v1beta/?region=global"));
    let req = ModelRequest {
        model: "models/gemini-3.8-flash".into(),
        ..request()
    };
    let deltas = ok(
        stream(&http_client()?, &p, Some(&Key::new("g-key")), &req, IDLE)
            .await?
            .collect()
            .await,
    )?;
    assert_eq!(deltas.last(), Some(&Delta::Finish(Finish::ToolUse)));
    let raw = server.await??;
    assert!(
        raw.starts_with(
            "POST /v1beta/models/gemini-3.8-flash:streamGenerateContent?region=global&alt=sse "
        ),
        "{raw}"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_context_window_exceeded_is_an_overflow_not_a_length_finish() -> Test {
    let body = |reason: &str| {
        format!(
            "event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"{reason}\"}}}}\n\nevent: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
        )
    };
    let (out, _) = replay(
        Wire::Anthropic,
        vec![body("model_context_window_exceeded").into_bytes()],
        &request(),
    )
    .await?;
    let last = ok(out)?.pop();
    assert_eq!(
        last,
        Some(Delta::Finish(Finish::Other(
            "model_context_window_exceeded".into()
        )))
    );
    assert!(matches!(last, Some(Delta::Finish(f)) if f.overflowed() && !f.refused()));

    let (out, _) = replay(
        Wire::Anthropic,
        vec![body("max_tokens").into_bytes()],
        &request(),
    )
    .await?;
    let last = ok(out)?.pop();
    assert_eq!(last, Some(Delta::Finish(Finish::Length)));
    assert!(matches!(last, Some(Delta::Finish(f)) if !f.overflowed()));
    Ok(())
}
