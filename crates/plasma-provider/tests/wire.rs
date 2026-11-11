use std::time::Duration;

use futures_util::StreamExt;
use plasma_provider::{
    Auth, Cell, Clear, Delta, Effort, Error, Finish, Key, Message, Model, ModelRequest, Part,
    Reasoning, Role, Tool, Usage, Wire, http_client, stream,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

type Test = Result<(), Box<dyn std::error::Error>>;

const IDLE: Duration = Duration::from_secs(5);

/// One-shot HTTP/1.1 server: captures the request, then writes `head` and each
/// chunk, sleeping `gap` between chunks, and closes.
async fn serve(
    head: &str,
    chunks: Vec<Vec<u8>>,
    gap: Duration,
) -> std::io::Result<(String, JoinHandle<std::io::Result<String>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let head = head.to_owned();
    let task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await?;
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
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().to_owned())
                    })
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                if buf.len() >= end + 4 + len || n == 0 {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        sock.write_all(head.as_bytes()).await?;
        for c in chunks {
            sock.write_all(&c).await?;
            sock.flush().await?;
            tokio::time::sleep(gap).await;
        }
        sock.shutdown().await?;
        Ok(String::from_utf8_lossy(&buf).to_string())
    });
    Ok((url, task))
}

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

fn fixture(name: &str) -> std::io::Result<Vec<Vec<u8>>> {
    let bytes = std::fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    Ok(bytes.chunks(13).map(<[u8]>::to_vec).collect())
}

fn cell(wire: Wire, base_url: &str) -> Cell {
    Cell {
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
        fast: false,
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
    }
}

async fn run(
    wire: Wire,
    name: &str,
) -> Result<(Vec<Result<Delta, Error>>, String), Box<dyn std::error::Error>> {
    let (url, server) = serve(SSE_HEAD, fixture(name)?, Duration::ZERO).await?;
    let http = http_client()?;
    let key = Key::new("sk-test");
    let s = stream(&http, &cell(wire, &url), Some(&key), &request(), IDLE).await?;
    let out = s.collect().await;
    Ok((out, server.await??))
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
        }),
        Delta::Finish(Finish::ToolUse),
    ]
}

fn ok(out: Vec<Result<Delta, Error>>) -> Result<Vec<Delta>, Error> {
    out.into_iter().collect()
}

#[tokio::test]
async fn every_wire_yields_the_same_deltas() -> Test {
    let (a, _) = run(Wire::Anthropic, "anthropic.sse").await?;
    let (c, _) = run(Wire::OpenaiChat, "openai_chat.sse").await?;
    let (r, _) = run(Wire::OpenaiResponses, "openai_responses.sse").await?;
    let started = Delta::Usage(Usage {
        input: 10,
        output: 1,
        cache_read: 2,
        cache_write: 0,
        reasoning: 0,
    });
    assert_eq!(
        ok(a)?,
        std::iter::once(started)
            .chain(expected())
            .collect::<Vec<_>>()
    );
    assert_eq!(ok(c)?, expected());
    assert_eq!(ok(r)?, expected());
    Ok(())
}

#[tokio::test]
async fn anthropic_request_shape() -> Test {
    let (_, req) = run(Wire::Anthropic, "anthropic.sse").await?;
    assert!(req.starts_with("POST /v1/messages "));
    let lower = req.to_ascii_lowercase();
    assert!(lower.contains("x-api-key: sk-test"));
    assert!(lower.contains("anthropic-version: 2023-06-01"));
    assert!(lower.contains("x-extra: 1"));
    let body: serde_json::Value =
        serde_json::from_str(req.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
    let eph = json!({ "type": "ephemeral" });
    assert_eq!(
        body["system"],
        json!([{ "type": "text", "text": "be brief", "cache_control": eph }])
    );
    assert!(body["tools"][0]["input_schema"].is_object());
    let msgs = &body["messages"];
    assert_eq!(
        msgs[2]["content"][0],
        json!({ "type": "tool_result", "tool_use_id": "c0", "content": "data" })
    );
    assert_eq!(msgs[2]["content"][1]["cache_control"], eph);
    assert_eq!(msgs[0]["content"][0]["cache_control"], eph);
    assert!(msgs[1]["content"][1].get("cache_control").is_none());
    Ok(())
}

#[tokio::test]
async fn anthropic_clearing_is_a_context_management_edit() -> Test {
    let (url, server) = serve(SSE_HEAD, fixture("anthropic.sse")?, Duration::ZERO).await?;
    let req = ModelRequest {
        clear: Some(Clear {
            keep: 12,
            batch: 8,
            exclude: vec!["agent".into()],
        }),
        effort: Some(Effort::LOW),
        ..request()
    };
    let s = stream(
        &http_client()?,
        &cell(Wire::Anthropic, &url),
        None,
        &req,
        IDLE,
    )
    .await?;
    let _: Vec<_> = s.collect().await;
    let raw = server.await??;
    assert!(
        raw.to_ascii_lowercase()
            .contains("anthropic-beta: context-management-2025-06-27")
    );
    let body: serde_json::Value =
        serde_json::from_str(raw.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
    assert_eq!(
        body["context_management"],
        json!({ "edits": [
            { "type": "clear_thinking_20251015", "keep": "all" },
            {
                "type": "clear_tool_uses_20250919",
                "trigger": { "type": "tool_uses", "value": 20 },
                "keep": { "type": "tool_uses", "value": 12 },
                "exclude_tools": ["agent"],
            },
        ] })
    );
    let (_, plain) = run(Wire::Anthropic, "anthropic.sse").await?;
    assert!(!plain.contains("context_management") && !plain.contains("anthropic-beta"));
    Ok(())
}

#[tokio::test]
async fn chat_request_shape() -> Test {
    let (_, req) = run(Wire::OpenaiChat, "openai_chat.sse").await?;
    assert!(req.starts_with("POST /v1/chat/completions "));
    assert!(
        req.to_ascii_lowercase()
            .contains("authorization: bearer sk-test")
    );
    let body: serde_json::Value =
        serde_json::from_str(req.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
    assert!(
        body["messages"]
            .as_array()
            .ok_or("no messages")?
            .contains(&json!({"content": "data", "role": "tool", "tool_call_id": "c0"})),
        "{body}"
    );
    assert!(req.contains("\"arguments\":\"{\\\"path\\\":\\\"b\\\"}\""));
    assert!(req.contains("\"include_usage\":true"));
    Ok(())
}

#[tokio::test]
async fn responses_request_shape() -> Test {
    let (_, req) = run(Wire::OpenaiResponses, "openai_responses.sse").await?;
    assert!(req.starts_with("POST /v1/responses "));
    assert!(req.contains("\"type\":\"function_call_output\""));
    assert!(req.contains("\"instructions\":\"be brief\""));
    assert!(req.contains("\"store\":false"));
    Ok(())
}

/// The body `cell` sends for `model` after `tune` at `effort`.
async fn tuned(c: &Cell, model: &str, effort: Effort) -> Result<Value, Box<dyn std::error::Error>> {
    let fx = match c.wire {
        Wire::Anthropic => "anthropic.sse",
        Wire::OpenaiChat => "openai_chat.sse",
        Wire::OpenaiResponses => "openai_responses.sse",
    };
    let (url, server) = serve(SSE_HEAD, fixture(fx)?, Duration::ZERO).await?;
    let mut c = c.clone();
    c.base_url = url;
    let mut req = request();
    req.model = model.into();
    c.tune(&mut req, &effort);
    let s = stream(&http_client()?, &c, Some(&Key::new("k")), &req, IDLE).await?;
    let _: Vec<_> = s.collect().await;
    let raw = server.await??;
    Ok(serde_json::from_str(
        raw.split("\r\n\r\n").nth(1).ok_or("no body")?,
    )?)
}

#[tokio::test]
async fn tune_sends_each_models_output_cap_and_reasoning() -> Test {
    let a = cell(Wire::Anthropic, "");
    let b = tuned(&a, "claude-opus-5-5", Effort::HIGH).await?;
    assert_eq!(b["max_tokens"], 128_000);
    assert_eq!(
        b["thinking"],
        json!({ "type": "adaptive", "display": "summarized" })
    );
    assert_eq!(b["output_config"], json!({ "effort": "high" }));
    let b = tuned(&a, "claude-sonnet-4-6", Effort::MAX).await?;
    assert_eq!(b["output_config"], json!({ "effort": "max" }));
    let b = tuned(&a, "claude-opus-4-5-20251101", Effort::MAX).await?;
    assert_eq!(b["max_tokens"], 64_000);
    assert_eq!(
        b["thinking"],
        json!({ "type": "enabled", "budget_tokens": 16_384 })
    );
    assert_eq!(b["output_config"], json!({ "effort": "high" }));
    let b = tuned(&a, "claude-haiku-4-5", Effort::MEDIUM).await?;
    assert_eq!(
        b["thinking"],
        json!({ "type": "enabled", "budget_tokens": 4096 })
    );
    assert!(b.get("output_config").is_none(), "{b}");
    let b = tuned(&a, "some-proxy-model", Effort::HIGH).await?;
    assert_eq!(b["max_tokens"], 32_000);
    assert!(b.get("thinking").is_none() && b.get("output_config").is_none());

    let r = cell(Wire::OpenaiResponses, "");
    let b = tuned(&r, "gpt-5.2", Effort::MAX).await?;
    assert_eq!(b["max_output_tokens"], 128_000);
    assert_eq!(
        b["reasoning"],
        json!({ "effort": "high", "summary": "auto" })
    );
    let b = tuned(&r, "gpt-6.1-sol", Effort::MAX).await?;
    assert_eq!(b["reasoning"]["effort"], "max");
    let b = tuned(&r, "gpt-4.1", Effort::HIGH).await?;
    assert!(b.get("reasoning").is_none() && b.get("max_output_tokens").is_none());

    let mut c = cell(Wire::OpenaiChat, "");
    let b = tuned(&c, "llama", Effort::HIGH).await?;
    assert!(
        b.get("max_tokens").is_none() && b.get("reasoning_effort").is_none(),
        "{b}"
    );
    c.models.push(Model {
        id: "qwq".into(),
        price: None,
        max_output: Some(16_384),
        context: Some(131_072),
        effort: Some(Effort::MEDIUM),
        ..Model::default()
    });
    let b = tuned(&c, "qwq", Effort::HIGH).await?;
    assert_eq!(b["max_tokens"], 16_384);
    assert_eq!(b["reasoning_effort"], "medium");
    assert_eq!(c.spec("qwq").context, Some(131_072));
    assert_eq!(a.spec("claude-opus-5-5").context, Some(1_000_000));
    Ok(())
}

#[tokio::test]
async fn custom_auth_header() -> Test {
    let (url, server) = serve(SSE_HEAD, fixture("openai_chat.sse")?, Duration::ZERO).await?;
    let mut c = cell(Wire::OpenaiChat, &url);
    c.auth = Auth::Key {
        env: "X".into(),
        header: Some("api-key".into()),
    };
    let s = stream(&http_client()?, &c, Some(&Key::new("k1")), &request(), IDLE).await?;
    let _: Vec<_> = s.collect().await;
    let req = server.await??.to_ascii_lowercase();
    assert!(req.contains("api-key: k1"));
    assert!(!req.contains("authorization:"));
    Ok(())
}

#[tokio::test]
async fn idle_stream_times_out() -> Test {
    let first = b"event: ping\ndata: {\"type\":\"ping\"}\n\n".to_vec();
    let (url, _server) = serve(
        SSE_HEAD,
        vec![first, b"\n".to_vec()],
        Duration::from_secs(3),
    )
    .await?;
    let idle = Duration::from_millis(200);
    let s = stream(
        &http_client()?,
        &cell(Wire::Anthropic, &url),
        None,
        &request(),
        idle,
    )
    .await?;
    let out: Vec<_> = s.collect().await;
    assert!(
        matches!(out.as_slice(), [Err(Error::Timeout(d))] if *d == idle),
        "{out:?}"
    );
    Ok(())
}

#[tokio::test]
async fn http_error_is_typed() -> Test {
    let body = "{\"error\":{\"message\":\"bad key\"}}";
    let head = format!(
        "HTTP/1.1 401 Unauthorized\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let (url, _server) = serve(&head, Vec::new(), Duration::ZERO).await?;
    let res = stream(
        &http_client()?,
        &cell(Wire::OpenaiChat, &url),
        None,
        &request(),
        IDLE,
    )
    .await;
    match res {
        Err(e @ Error::Http { .. }) => {
            assert!(!e.retryable());
            let Error::Http { status, body, .. } = e else {
                return Err("not http".into());
            };
            assert_eq!(status, 401);
            assert!(body.contains("bad key"));
        }
        Err(e) => return Err(format!("wrong error: {e}").into()),
        Ok(_) => return Err("expected an HTTP error".into()),
    }
    Ok(())
}

#[tokio::test]
async fn truncated_stream_is_an_error() -> Test {
    let mut chunks = fixture("anthropic.sse")?.concat();
    let cut = String::from_utf8_lossy(&chunks)
        .find("event: message_delta")
        .ok_or("fixture")?;
    chunks.truncate(cut);
    let (url, _server) = serve(SSE_HEAD, vec![chunks], Duration::ZERO).await?;
    let s = stream(
        &http_client()?,
        &cell(Wire::Anthropic, &url),
        None,
        &request(),
        IDLE,
    )
    .await?;
    let out: Vec<_> = s.collect().await;
    assert!(matches!(out.last(), Some(Err(Error::Truncated))), "{out:?}");
    Ok(())
}

#[tokio::test]
async fn provider_error_event() -> Test {
    let sse = b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n".to_vec();
    let (url, _server) = serve(SSE_HEAD, vec![sse], Duration::ZERO).await?;
    let s = stream(
        &http_client()?,
        &cell(Wire::Anthropic, &url),
        None,
        &request(),
        IDLE,
    )
    .await?;
    let out: Vec<_> = s.collect().await;
    assert!(
        matches!(out.as_slice(), [Err(e @ Error::Overloaded(m))] if m == "Overloaded" && e.retryable()),
        "{out:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_gateway_error_frame_names_its_type_and_a_rate_limit_retries() -> Test {
    let frame = |kind: &str, code: &str| {
        format!("data: {{\"error\": {{\"message\": \"Error processing stream start\", \"type\": \"{kind}\", \"param\": null, \"code\": \"{code}\"}}}}\n\ndata: [DONE]\n\n").into_bytes()
    };
    for (kind, code, retry) in [
        ("rate_limit_error", "429", true),
        ("invalid_request_error", "400", false),
    ] {
        let (url, _server) = serve(SSE_HEAD, vec![frame(kind, code)], Duration::ZERO).await?;
        let s = stream(
            &http_client()?,
            &cell(Wire::OpenaiChat, &url),
            None,
            &request(),
            IDLE,
        )
        .await?;
        let out: Vec<_> = s.collect().await;
        let want = format!("Error processing stream start ({kind} {code})");
        assert!(
            matches!(out.as_slice(), [Err(e)] if e.retryable() == retry && e.to_string().ends_with(&want)),
            "{out:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_rate_limit_is_retryable_after_its_delay() -> Test {
    let head = "HTTP/1.1 429 Too Many Requests\r\nretry-after: 7\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    let (url, _server) = serve(head, Vec::new(), Duration::ZERO).await?;
    let res = stream(
        &http_client()?,
        &cell(Wire::Anthropic, &url),
        None,
        &request(),
        IDLE,
    )
    .await;
    match res {
        Err(e @ Error::Http { .. }) => {
            assert!(e.retryable());
            assert!(
                matches!(e, Error::Http { status: 429, retry_after: Some(d), .. } if d == Duration::from_secs(7))
            );
        }
        Err(e) => return Err(format!("wrong error: {e}").into()),
        Ok(_) => return Err("expected an HTTP error".into()),
    }
    Ok(())
}

fn reasoning_text(out: &[Result<Delta, Error>]) -> String {
    out.iter()
        .filter_map(|d| match d {
            Ok(Delta::Reasoning(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn responses_reasoning_summaries_stream_as_reasoning_with_parts_apart() -> Test {
    let (out, _) = run(Wire::OpenaiResponses, "openai_responses_reasoning.sse").await?;
    assert_eq!(
        reasoning_text(&out),
        "**Weighing the retry policy**\n\nBackoff doubles each attempt."
    );
    let text: String = out
        .iter()
        .filter_map(|d| match d {
            Ok(Delta::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Use exponential backoff.");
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
async fn reasoning_is_requested_only_when_an_effort_is_set() -> Test {
    for (wire, file, on, off) in [
        (
            Wire::OpenaiResponses,
            "openai_responses.sse",
            json!({ "effort": "high", "summary": "auto" }),
            "reasoning",
        ),
        (
            Wire::OpenaiChat,
            "openai_chat.sse",
            json!("high"),
            "reasoning_effort",
        ),
    ] {
        for effort in [Some(Effort::HIGH), None] {
            let (url, server) = serve(SSE_HEAD, fixture(file)?, Duration::ZERO).await?;
            let sent = effort.is_some();
            let req = ModelRequest {
                effort,
                ..request()
            };
            let s = stream(&http_client()?, &cell(wire, &url), None, &req, IDLE).await?;
            let _: Vec<_> = s.collect().await;
            let raw = server.await??;
            let body: Value = serde_json::from_str(raw.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
            if sent {
                let got = body
                    .get("reasoning")
                    .or_else(|| body.get("reasoning_effort"));
                assert_eq!(got, Some(&on), "{wire:?}: {body}");
            } else {
                assert!(
                    body.get(off).is_none(),
                    "{wire:?} sent {off} with no effort"
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn the_priority_tier_is_sent_only_when_fast_and_only_on_openai_wires() -> Test {
    for (wire, file, model, fast, sent) in [
        (
            Wire::OpenaiResponses,
            "openai_responses.sse",
            "gpt-6-astra",
            true,
            true,
        ),
        (
            Wire::OpenaiResponses,
            "openai_responses.sse",
            "gpt-6-astra",
            false,
            false,
        ),
        (
            Wire::OpenaiChat,
            "openai_chat.sse",
            "gpt-6-astra",
            true,
            true,
        ),
        (
            Wire::Anthropic,
            "anthropic.sse",
            "claude-opus-5-5",
            false,
            false,
        ),
    ] {
        let (url, server) = serve(SSE_HEAD, fixture(file)?, Duration::ZERO).await?;
        let req = ModelRequest {
            fast,
            model: model.into(),
            ..request()
        };
        let s = stream(&http_client()?, &cell(wire, &url), None, &req, IDLE).await?;
        let _: Vec<_> = s.collect().await;
        let raw = server.await??;
        let body: Value = serde_json::from_str(raw.split("\r\n\r\n").nth(1).ok_or("no body")?)?;
        let want = sent.then(|| json!("priority"));
        assert_eq!(body.get("service_tier"), want.as_ref(), "{wire:?}: {body}");
    }
    Ok(())
}

#[test]
fn only_openai_wires_and_gpt_chat_models_take_the_priority_tier() {
    let chat = cell(Wire::OpenaiChat, "http://localhost:1");
    assert!(chat.takes_fast("gpt-6-luna"));
    assert!(chat.takes_fast("openai/gpt-5.6-terra"));
    assert!(!chat.takes_fast("glm-5.3"));
    assert!(!chat.takes_fast("claude-opus-5-5"));
    assert!(cell(Wire::OpenaiResponses, "http://localhost:1").takes_fast("anything"));
    assert!(!cell(Wire::Anthropic, "http://localhost:1").takes_fast("claude-opus-5-5"));
}

#[test]
fn a_chat_gateway_takes_the_built_in_levels_of_known_families_capped_at_high() {
    let gateway = cell(Wire::OpenaiChat, "http://localhost:1");
    for (model, want) in [
        ("claude-sonnet-5-5", Some(Effort::HIGH)),
        ("anthropic/claude-opus-4-5", Some(Effort::HIGH)),
        ("gpt-6-luna", Some(Effort::HIGH)),
        ("openai/gpt-5.6-terra", Some(Effort::HIGH)),
        ("gpt-oss-120b", Some(Effort::HIGH)),
        ("deepseek-v4.1-flash", Some(Effort::MAX)),
        ("llama-3.3-70b", None),
    ] {
        let mut req = ModelRequest {
            model: model.into(),
            ..request()
        };
        gateway.tune(&mut req, &Effort::MAX);
        assert_eq!(req.effort, want, "{model}");
        assert_eq!(req.max_tokens, None, "{model} keeps no output cap");
        assert_eq!(req.budget, None, "{model} sends no thinking budget");
    }
    let mut low = ModelRequest {
        model: "claude-sonnet-5-5".into(),
        ..request()
    };
    gateway.tune(&mut low, &Effort::LOW);
    assert_eq!(
        low.effort,
        Some(Effort::LOW),
        "the session effort still lowers it"
    );

    let declared = Cell {
        models: vec![Model {
            id: "claude-sonnet-5-5".into(),
            effort: Some(Effort::MAX),
            ..Model::default()
        }],
        ..gateway.clone()
    };
    let mut req = ModelRequest {
        model: "claude-sonnet-5-5".into(),
        ..request()
    };
    declared.tune(&mut req, &Effort::MAX);
    assert_eq!(
        req.effort,
        Some(Effort::MAX),
        "a declared model wins over the family cap"
    );
}

fn plain_text(out: &[Result<Delta, Error>]) -> String {
    out.iter()
        .filter_map(|d| match d {
            Ok(Delta::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn chat_inline_think_tags_split_across_frames_become_reasoning() -> Test {
    let (out, _) = run(Wire::OpenaiChat, "openai_chat_think.sse").await?;
    assert_eq!(reasoning_text(&out), "Check 17*23.");
    assert_eq!(plain_text(&out), "It is 391.");
    Ok(())
}

#[tokio::test]
async fn chat_reasoning_details_stream_and_end_inline_think_parsing() -> Test {
    let (out, _) = run(Wire::OpenaiChat, "openai_chat_details.sse").await?;
    assert_eq!(reasoning_text(&out), "Look closer.");
    assert_eq!(plain_text(&out), "<think>kept");
    Ok(())
}

async fn chat_body(messages: Vec<Message>) -> Result<Value, Box<dyn std::error::Error>> {
    wire_body(Wire::OpenaiChat, "openai_chat.sse", messages, None).await
}

async fn wire_body(
    wire: Wire,
    sse: &str,
    messages: Vec<Message>,
    effort: Option<Effort>,
) -> Result<Value, Box<dyn std::error::Error>> {
    let (url, server) = serve(SSE_HEAD, fixture(sse)?, Duration::ZERO).await?;
    let req = ModelRequest {
        messages,
        effort,
        ..request()
    };
    let s = stream(
        &http_client()?,
        &cell(wire, &url),
        Some(&Key::new("sk-test")),
        &req,
        IDLE,
    )
    .await?;
    let _: Vec<_> = s.collect().await;
    let raw = server.await??;
    Ok(serde_json::from_str(
        raw.split("\r\n\r\n").nth(1).ok_or("no body")?,
    )?)
}

fn step(thought: &str, id: &str) -> [Message; 2] {
    [
        Message {
            role: Role::Assistant,
            parts: vec![
                Part::Reasoning {
                    text: thought.into(),
                    signature: None,
                },
                Part::ToolCall {
                    id: id.into(),
                    name: "read".into(),
                    input: json!({ "path": "b" }),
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
async fn the_latest_steps_reasoning_goes_back_to_a_chat_model() -> Test {
    let user = Message {
        role: Role::User,
        parts: vec![Part::Text("do it".into())],
    };
    let mut msgs = vec![user.clone()];
    msgs.extend(step("plan one", "c0"));
    msgs.extend(step("plan two", "c1"));
    let body = chat_body(msgs.clone()).await?;
    let carried: Vec<_> = body["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .filter_map(|m| m.get("reasoning_content"))
        .collect();
    assert_eq!(carried, [&json!("plan two")], "{body}");

    msgs.push(Message {
        role: Role::User,
        parts: vec![Part::Text("now something else".into())],
    });
    let body = chat_body(msgs).await?;
    assert!(
        !body.to_string().contains("reasoning_content"),
        "a new prompt starts without it: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn responses_get_back_this_turns_encrypted_reasoning() -> Test {
    let said = |t: &str| Message {
        role: Role::User,
        parts: vec![Part::Text(t.into())],
    };
    let thought = |enc: &str, id: &str| {
        let [mut a, r] = step("summary", id);
        if let Part::Reasoning { signature, .. } = &mut a.parts[0] {
            *signature = Some(enc.into());
        }
        [a, r]
    };
    let mut msgs = vec![said("first")];
    msgs.extend(thought("enc-old", "c0"));
    msgs.push(said("second"));
    msgs.extend(thought("enc-new", "c1"));
    let body = wire_body(
        Wire::OpenaiResponses,
        "openai_responses.sse",
        msgs,
        Some(Effort::LOW),
    )
    .await?;
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    let items: Vec<_> = body["input"]
        .as_array()
        .ok_or("no input")?
        .iter()
        .filter(|i| i["type"] == "reasoning")
        .collect();
    assert_eq!(items.len(), 1, "{body}");
    assert_eq!(items[0]["encrypted_content"], "enc-new");
    assert_eq!(items[0]["summary"][0]["text"], "summary");
    Ok(())
}
