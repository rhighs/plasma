mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{
    Res, call, config, events, gateway, gateway_with, post, post_timed, read_request, upstream,
    upstream_paced, upstream_status,
};
use plasma_gateway::{Api, Config, serve, serve_on};
use plasma_provider::{Auth, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const SIMPLE_SSE: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":1}}\n\n",
    "data: [DONE]\n\n",
);

#[tokio::test]
async fn concurrent_streams_and_non_streams_do_not_interfere() -> Res {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let body = read_request(&mut s).await.unwrap_or(Value::Null);
                let tag = body["messages"]
                    .as_array()
                    .and_then(|m| m.last())
                    .and_then(|m| m["content"].as_str())
                    .unwrap_or("none")
                    .to_owned();
                let sse = format!(
                    "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":{:?}}}}}]}}\n\n\
                     data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n\
                     data: [DONE]\n\n",
                    tag
                );
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    sse.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(sse.as_bytes()).await;
                let _ = s.shutdown().await;
            });
        }
    });

    let gw_chat = gateway(Api::OpenaiChat, &base, None).await?;
    let gw_anth = gateway(Api::Anthropic, &base, None).await?;
    let gw_resp = gateway(Api::OpenaiResponses, &base, None).await?;

    let mut handles = Vec::new();
    for i in 0..24 {
        let tag = format!("req-{i}");
        let url = match i % 3 {
            0 => format!("{gw_chat}/v1/chat/completions"),
            1 => format!("{gw_anth}/v1/messages"),
            _ => format!("{gw_resp}/v1/responses"),
        };
        let stream = i % 2 == 0;
        let payload = match i % 3 {
            0 => {
                json!({ "model": "mock/m", "stream": stream, "messages": [{ "role": "user", "content": tag }] })
            }
            1 => {
                json!({ "model": "mock/m", "max_tokens": 16, "stream": stream, "messages": [{ "role": "user", "content": tag }] })
            }
            _ => json!({ "model": "mock/m", "stream": stream, "input": tag }),
        };
        handles.push(tokio::spawn(async move {
            let res = post(&url, payload).await.map_err(|e| e.to_string())?;
            Ok::<_, String>((tag, res.0, res.1))
        }));
    }
    for h in handles {
        let (tag, status, body) = h.await??;
        assert_eq!(status, 200, "{tag}: {body}");
        assert!(body.contains(&tag), "expected {tag} in {body}");
    }
    Ok(())
}

#[tokio::test]
async fn client_disconnect_cancels_upstream_stream_and_non_stream() -> Res {
    for is_stream in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let closed = Arc::new(AtomicBool::new(false));
        let done = Arc::new(Notify::new());
        let closed_srv = Arc::clone(&closed);
        let done_srv = Arc::clone(&done);
        tokio::spawn(async move {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let _ = read_request(&mut s).await;
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
            let _ = s.write_all(head.as_bytes()).await;
            let first = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n";
            let chunk = format!("{:x}\r\n{first}\r\n", first.len());
            let _ = s.write_all(chunk.as_bytes()).await;
            let mut buf = [0u8; 64];
            let _ = s.read(&mut buf).await;
            closed_srv.store(true, Ordering::Release);
            done_srv.notify_waiters();
        });

        let gw = gateway(Api::OpenaiChat, &base, None).await?;
        let addr = gw.trim_start_matches("http://");
        let mut client = TcpStream::connect(addr).await?;
        let payload = json!({
            "model": "mock/m",
            "stream": is_stream,
            "messages": [{ "role": "user", "content": "hi" }],
        })
        .to_string();
        let req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nhost: {addr}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{payload}",
            payload.len()
        );
        client.write_all(req.as_bytes()).await?;
        if is_stream {
            let mut buf = [0u8; 512];
            let n = tokio::time::timeout(Duration::from_secs(3), client.read(&mut buf)).await??;
            assert!(n > 0);
        } else {
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        drop(client);
        let _ = tokio::time::timeout(Duration::from_secs(3), done.notified()).await;
        assert!(
            closed.load(Ordering::Acquire),
            "upstream did not observe disconnect (stream={is_stream})"
        );
    }
    Ok(())
}

#[tokio::test]
async fn shutdown_cancels_in_flight_non_stream_and_exits_promptly() -> Res {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let started = Arc::new(Notify::new());
    let started_srv = Arc::clone(&started);
    tokio::spawn(async move {
        let Ok((mut s, _)) = listener.accept().await else {
            return;
        };
        let _ = read_request(&mut s).await;
        started_srv.notify_waiters();
        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
        let _ = s.write_all(head.as_bytes()).await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });

    let (gw, cancel, handle) = gateway_with(config(Api::OpenaiChat, &base, None)).await?;
    let client_task = tokio::spawn(async move {
        post(
            &format!("{gw}/v1/chat/completions"),
            json!({ "model": "mock/m", "messages": [{ "role": "user", "content": "hi" }] }),
        )
        .await
        .ok()
    });
    tokio::time::timeout(Duration::from_secs(3), started.notified()).await?;
    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(3), handle).await???;
    let _ = tokio::time::timeout(Duration::from_secs(2), client_task).await;
    Ok(())
}

#[tokio::test]
async fn loopback_csrf_dns_rebinding_and_content_type_guards() -> Res {
    let up = upstream(SIMPLE_SSE).await?;
    let gw = gateway(Api::OpenaiChat, &up.base, None).await?;
    let url = format!("{gw}/v1/chat/completions");
    let body = json!({ "model": "mock/m", "messages": [{ "role": "user", "content": "hi" }] });

    let (status, _) = call(
        "POST",
        &url,
        Some(body.clone()),
        &[("origin", "https://evil.example")],
    )
    .await?;
    assert_eq!(status, 403);

    let (status, _) = call(
        "GET",
        &format!("{gw}/v1/models"),
        None,
        &[("host", "evil.example:8787")],
    )
    .await?;
    assert_eq!(status, 403);

    let (status, _) = call(
        "POST",
        &url,
        Some(body.clone()),
        &[("content-type", "text/plain")],
    )
    .await?;
    assert_eq!(status, 415);

    let (status, _) = call(
        "POST",
        &url,
        Some(body.clone()),
        &[("content-type", "application/json; charset=utf-8")],
    )
    .await?;
    assert_eq!(status, 200);

    let gw_keyed = gateway(Api::OpenaiChat, &up.base, Some("tok")).await?;
    let (status, _) = call(
        "POST",
        &format!("{gw_keyed}/v1/chat/completions"),
        Some(body),
        &[
            ("authorization", "Bearer tok"),
            ("origin", "https://app.example"),
        ],
    )
    .await?;
    assert_eq!(status, 200);
    Ok(())
}

#[tokio::test]
async fn routing_methods_and_key_validation_edge_cases() -> Res {
    let up = upstream(SIMPLE_SSE).await?;
    let gw = gateway(Api::OpenaiChat, &up.base, None).await?;

    let (status, body) = call("GET", &format!("{gw}/"), None, &[]).await?;
    assert_eq!(status, 404);
    assert!(body.contains("no route for GET /"), "{body}");

    let (status, _) = call("POST", &format!("{gw}/v1/models"), Some(json!({})), &[]).await?;
    assert_eq!(status, 405);

    let (status, _) = call("GET", &format!("{gw}/v1/chat/completions"), None, &[]).await?;
    assert_eq!(status, 405);

    for bad_model in ["", "mock/", "mock/..", "mock/a/../b", "mock/bad name"] {
        let (status, body) = post(
            &format!("{gw}/v1/chat/completions"),
            json!({ "model": bad_model, "messages": [{ "role": "user", "content": "hi" }] }),
        )
        .await?;
        assert_eq!(status, 400, "model={bad_model:?}: {body}");
    }

    for bad_key in ["", "   ", "bad\nkey"] {
        let mut cfg = config(Api::OpenaiChat, &up.base, Some(bad_key));
        cfg.host = [0, 0, 0, 0].into();
        assert!(serve(cfg, CancellationToken::new()).await.is_err());

        let ln = TcpListener::bind("127.0.0.1:0").await?;
        let cfg = config(Api::OpenaiChat, &up.base, Some(bad_key));
        assert!(serve_on(ln, cfg, CancellationToken::new()).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn discovery_cache_populates_models_and_bare_model_resolution() -> Res {
    let up = upstream(SIMPLE_SSE).await?;
    let tmp = tempfile::tempdir()?;
    let disc = tmp.path().join("discovery");
    std::fs::create_dir_all(&disc)?;
    let now_s = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let cache = json!({
        "base_url": up.base,
        "fetched": now_s,
        "models": {
            "solo-model": { "efforts": ["low", "high"], "default": "high", "mandatory": false, "source": "api" }
        }
    });
    std::fs::write(disc.join("disc_p1.json"), cache.to_string())?;

    let mut cfg = Config {
        api: Api::OpenaiChat,
        host: [127, 0, 0, 1].into(),
        port: 0,
        key: None,
        providers: vec![
            Provider {
                name: "disc_p1".into(),
                wire: Wire::OpenaiChat,
                base_url: up.base.clone(),
                auth: Auth::None,
                headers: Vec::new(),
                models: Vec::new(),
                reasoning: Reasoning::default(),
            },
            Provider {
                name: "disc_p2".into(),
                wire: Wire::OpenaiChat,
                base_url: up.base.clone(),
                auth: Auth::None,
                headers: Vec::new(),
                models: vec![plasma_provider::Model {
                    id: "shared-model".into(),
                    ..Default::default()
                }],
                reasoning: Reasoning::default(),
            },
            Provider {
                name: "disc_p3".into(),
                wire: Wire::OpenaiChat,
                base_url: up.base.clone(),
                auth: Auth::None,
                headers: Vec::new(),
                models: vec![plasma_provider::Model {
                    id: "shared-model".into(),
                    ..Default::default()
                }],
                reasoning: Reasoning::default(),
            },
        ],
        cred_dir: tmp.path().to_path_buf(),
        discovery_dir: Some(disc),
        default_model: None,
    };
    let (gw, cancel, _handle) = gateway_with(cfg).await?;

    let (status, body) = call("GET", &format!("{gw}/v1/models"), None, &[]).await?;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    let ids: Vec<&str> = v["data"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert!(ids.contains(&"disc_p1/solo-model"), "{ids:?}");

    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "solo-model", "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");

    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "shared-model", "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 400, "{body}");

    cancel.cancel();
    cfg = config(Api::OpenaiChat, &up.base, None);
    cfg.default_model = Some("mock/m#high".into());
    let (gw2, cancel2, _) = gateway_with(cfg).await?;
    let (status, body) = post(
        &format!("{gw2}/v1/chat/completions"),
        json!({ "reasoning_effort": "low", "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    cancel2.cancel();
    Ok(())
}

#[tokio::test]
async fn small_max_tokens_clamps_anthropic_thinking_budget() -> Res {
    let anth_sse = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":10,\"output_tokens\":0,\"cache_read_input_tokens\":4}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"plan\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_123\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"redacted_thinking\",\"data\":\"opaque_blob\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"text_delta\",\"text\":\"done\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    let up = upstream(anth_sse).await?;
    let cfg = Config {
        api: Api::Anthropic,
        host: [127, 0, 0, 1].into(),
        port: 0,
        key: None,
        providers: vec![Provider {
            name: "ant".into(),
            wire: Wire::Anthropic,
            base_url: up.base.clone(),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: Reasoning::default(),
        }],
        cred_dir: PathBuf::from("/nonexistent"),
        discovery_dir: None,
        default_model: None,
    };
    let (gw, cancel, _) = gateway_with(cfg).await?;
    let url = format!("{gw}/v1/messages");

    let (status, body) = post(
        &url,
        json!({
            "model": "ant/claude-sonnet-4-5",
            "max_tokens": 256,
            "messages": [{ "role": "user", "content": "hi" }],
        }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let sent = up.bodies.lock().map_err(|e| e.to_string())?[0].clone();
    assert_eq!(sent["max_tokens"], 256, "max_tokens inflated: {sent}");
    assert!(sent.get("thinking").is_none(), "budget not cleared: {sent}");

    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["content"][0]["type"], "thinking");
    assert_eq!(v["content"][0]["signature"], "sig_123");
    assert_eq!(v["content"][1]["type"], "redacted_thinking");
    assert_eq!(v["content"][1]["data"], "opaque_blob");
    assert_eq!(v["content"][2]["text"], "done");

    let (status, body) = post(
        &url,
        json!({
            "model": "ant/claude-sonnet-4-5",
            "max_tokens": 4096,
            "thinking": { "type": "disabled" },
            "stream": true,
            "messages": [{ "role": "user", "content": "hi" }],
        }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let sent2 = up.bodies.lock().map_err(|e| e.to_string())?[1].clone();
    assert!(
        sent2.get("thinking").is_none(),
        "disabled thinking still sent: {sent2}"
    );

    let evs = events(&body);
    let start = evs
        .iter()
        .find(|(e, _)| e == "message_start")
        .map(|(_, v)| v.clone())
        .ok_or("missing message_start")?;
    assert_eq!(start["message"]["usage"]["input_tokens"], 10, "{start}");
    assert_eq!(
        start["message"]["usage"]["cache_read_input_tokens"], 4,
        "{start}"
    );
    assert!(
        evs.iter()
            .any(|(_, v)| v["content_block"]["type"] == "redacted_thinking"),
        "{body}"
    );
    cancel.cancel();
    Ok(())
}

#[tokio::test]
async fn safety_finish_reasons_and_validation_boundaries() -> Res {
    let safety_sse = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"nope\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"content_filter\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let up = upstream(safety_sse).await?;

    let gw_chat = gateway(Api::OpenaiChat, &up.base, None).await?;
    let (status, body) = post(
        &format!("{gw_chat}/v1/chat/completions"),
        json!({
            "model": "mock/m",
            "messages": [
                { "role": "user", "content": "hi" },
                { "role": "assistant", "content": [{ "type": "refusal", "refusal": "cannot" }] },
                { "role": "user", "content": "ok" },
            ],
        }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["choices"][0]["finish_reason"], "content_filter");

    let (status, _) = post(
        &format!("{gw_chat}/v1/chat/completions"),
        json!({ "model": "mock/m", "messages": [{ "role": "user", "content": "hi" }], "functions": [] }),
    )
    .await?;
    assert_eq!(status, 400);

    let gw_anth = gateway(Api::Anthropic, &up.base, None).await?;
    let (status, body) = post(
        &format!("{gw_anth}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 16, "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["stop_reason"], "refusal");

    let (status, _) = post(
        &format!("{gw_anth}/v1/messages"),
        json!({ "model": "mock/m", "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 400);

    let (status, _) = post(
        &format!("{gw_anth}/v1/messages"),
        json!({
            "model": "mock/m",
            "max_tokens": 16,
            "messages": [{ "role": "user", "content": [{ "type": "tool_use", "id": "t1", "name": "f", "input": {} }] }],
        }),
    )
    .await?;
    assert_eq!(status, 400);

    let gw_resp = gateway(Api::OpenaiResponses, &up.base, None).await?;
    let (status, body) = post(
        &format!("{gw_resp}/v1/responses"),
        json!({ "model": "mock/m", "input": "hi", "stream": true }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let evs = events(&body);
    let last = evs.last().ok_or("no events")?;
    assert_eq!(last.0, "response.incomplete", "{body}");
    assert_eq!(
        last.1["response"]["incomplete_details"]["reason"],
        "content_filter"
    );
    assert!(
        evs.iter()
            .any(|(e, v)| e == "response.output_text.delta" && v["logprobs"] == json!([])),
        "{body}"
    );

    let (status, _) = post(
        &format!("{gw_resp}/v1/responses"),
        json!({ "model": "mock/m", "input": "hi", "conversation": "conv_1" }),
    )
    .await?;
    assert_eq!(status, 400);
    Ok(())
}

#[tokio::test]
async fn pre_stream_overload_returns_429_or_529() -> Res {
    let rate_sse = "data: {\"error\":{\"message\":\"slow down\",\"type\":\"rate_limit_error\",\"code\":\"rate_limit_exceeded\"}}\n\n";
    let up = upstream(rate_sse).await?;
    let gw = gateway(Api::OpenaiChat, &up.base, None).await?;
    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "mock/m", "stream": true, "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 429, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["error"]["type"], "rate_limit_error");

    let overload_sse = "data: {\"error\":{\"message\":\"busy\",\"type\":\"overloaded_error\"}}\n\n";
    let up2 = upstream(overload_sse).await?;
    let gw2 = gateway(Api::Anthropic, &up2.base, None).await?;
    let (status, body) = post(
        &format!("{gw2}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 16, "stream": true, "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 529, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["error"]["type"], "overloaded_error");
    Ok(())
}

const REASONING_SSE: &str =
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"thinking\"}}]}\n\n";
const TEXT_SSE: &str = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"}}]}\n\n";
const FINISH_SSE: &str = "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":1}}\n\ndata: [DONE]\n\n";
const GAP: Duration = Duration::from_secs(18);

fn joined(chunks: &[(Duration, String)]) -> String {
    chunks.iter().map(|(_, c)| c.as_str()).collect()
}

fn named(body: &str) -> Vec<(String, Value)> {
    events(body)
        .into_iter()
        .filter(|(name, data)| !name.is_empty() || !data.is_null())
        .collect()
}

#[tokio::test]
async fn responses_stream_stays_alive_through_long_reasoning() -> Res {
    let base = upstream_paced(vec![
        (Duration::ZERO, REASONING_SSE),
        (GAP, TEXT_SSE),
        (Duration::ZERO, FINISH_SSE),
    ])
    .await?;
    let gw = gateway(Api::OpenaiResponses, &base, None).await?;
    let (status, chunks) = post_timed(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "stream": true, "input": "hi" }),
    )
    .await?;
    assert_eq!(status, 200);
    let (at, first) = &chunks[0];
    assert!(*at < Duration::from_secs(5), "first bytes after {at:?}");
    assert!(first.contains("response.created"), "{first}");
    assert!(first.contains("response.in_progress"), "{first}");
    let alive = chunks
        .iter()
        .find(|(_, c)| c.starts_with(": keepalive"))
        .map(|(at, _)| *at);
    assert!(
        alive.is_some_and(|at| at < GAP),
        "no keepalive in gap: {chunks:?}"
    );
    let body = joined(&chunks);
    let evs = named(&body);
    let (name, last) = evs.last().ok_or("no events")?;
    assert_eq!(name, "response.completed", "{body}");
    assert_eq!(last["response"]["status"], "completed");
    assert_eq!(
        last["response"]["output"][1]["content"][0]["text"], "done",
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn silent_upstream_gets_keepalives_in_every_dialect() -> Res {
    let base = upstream_paced(vec![(GAP, TEXT_SSE), (Duration::ZERO, FINISH_SSE)]).await?;
    let gw_chat = format!(
        "{}/v1/chat/completions",
        gateway(Api::OpenaiChat, &base, None).await?
    );
    let gw_anth = format!(
        "{}/v1/messages",
        gateway(Api::Anthropic, &base, None).await?
    );
    let gw_resp = format!(
        "{}/v1/responses",
        gateway(Api::OpenaiResponses, &base, None).await?
    );
    let (chat, anth, resp) = tokio::join!(
        post_timed(
            &gw_chat,
            json!({ "model": "mock/m", "stream": true, "messages": [{ "role": "user", "content": "hi" }] }),
        ),
        post_timed(
            &gw_anth,
            json!({ "model": "mock/m", "max_tokens": 16, "stream": true, "messages": [{ "role": "user", "content": "hi" }] }),
        ),
        post_timed(
            &gw_resp,
            json!({ "model": "mock/m", "stream": true, "input": "hi" }),
        ),
    );
    for (dialect, res) in [("chat", chat?), ("anthropic", anth?), ("responses", resp?)] {
        let (status, chunks) = res;
        assert_eq!(status, 200, "{dialect}");
        let (at, _) = &chunks[0];
        assert!(*at < GAP, "{dialect}: first bytes after {at:?}");
        let body = joined(&chunks);
        assert!(body.contains("done"), "{dialect}: {body}");
        let evs = named(&body);
        match dialect {
            "chat" => {
                assert!(body.starts_with(": keepalive\n\n"), "{body}");
                assert!(body.ends_with("data: [DONE]\n\n"), "{body}");
            }
            "anthropic" => {
                let names: Vec<&str> = evs.iter().map(|(n, _)| n.as_str()).collect();
                assert_eq!(names[..2], ["message_start", "ping"], "{body}");
                assert_eq!(names.last(), Some(&"message_stop"), "{body}");
            }
            _ => {
                assert_eq!(evs[0].0, "response.created", "{body}");
                assert_eq!(evs[1].0, "response.in_progress", "{body}");
                assert_eq!(
                    evs.last().map(|(n, _)| n.as_str()),
                    Some("response.completed"),
                    "{body}"
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn upstream_auth_failures_map_to_bad_gateway_in_every_dialect() -> Res {
    for status in [401u16, 403] {
        let base =
            upstream_status(status, "", "{\"error\":{\"message\":\"bad upstream key\"}}").await?;
        for api in [Api::OpenaiChat, Api::Anthropic, Api::OpenaiResponses] {
            let gw = gateway(api, &base, None).await?;
            for stream in [false, true] {
                let (url, payload) = match api {
                    Api::OpenaiChat => (
                        format!("{gw}/v1/chat/completions"),
                        json!({ "model": "mock/m", "stream": stream, "messages": [{ "role": "user", "content": "hi" }] }),
                    ),
                    Api::Anthropic => (
                        format!("{gw}/v1/messages"),
                        json!({ "model": "mock/m", "max_tokens": 16, "stream": stream, "messages": [{ "role": "user", "content": "hi" }] }),
                    ),
                    Api::OpenaiResponses => (
                        format!("{gw}/v1/responses"),
                        json!({ "model": "mock/m", "stream": stream, "input": "hi" }),
                    ),
                };
                let ctx = format!("{} stream={stream} upstream={status}", api.as_str());
                let (got, body) = post(&url, payload).await?;
                assert_eq!(got, 502, "{ctx}: {body}");
                let v: Value = serde_json::from_str(&body)?;
                assert_eq!(v["error"]["type"], "api_error", "{ctx}: {body}");
                let msg = v["error"]["message"].as_str().unwrap_or("");
                assert!(
                    msg.starts_with(&format!(
                        "upstream provider rejected credentials (HTTP {status})"
                    )),
                    "{ctx}: {msg}"
                );
                assert!(msg.contains("bad upstream key"), "{ctx}: {msg}");
            }
        }
    }
    Ok(())
}

fn greeting(api: Api, gw: &str, stream: bool) -> (String, Value) {
    let messages = json!([{ "role": "user", "content": "hi" }]);
    match api {
        Api::OpenaiChat => (
            format!("{gw}/v1/chat/completions"),
            json!({ "model": "mock/m", "stream": stream, "messages": messages }),
        ),
        Api::Anthropic => (
            format!("{gw}/v1/messages"),
            json!({ "model": "mock/m", "max_tokens": 16, "stream": stream, "messages": messages }),
        ),
        Api::OpenaiResponses => (
            format!("{gw}/v1/responses"),
            json!({ "model": "mock/m", "stream": stream, "input": "hi" }),
        ),
    }
}

#[tokio::test]
async fn upstream_retry_after_reaches_the_client_in_whole_seconds() -> Res {
    let http = plasma_provider::http_client()?;
    for (header, want) in [("retry-after: 7\r\n", "7"), ("retry-after: 1.5\r\n", "2")] {
        let base = upstream_status(429, header, "{}").await?;
        for api in [Api::OpenaiChat, Api::Anthropic, Api::OpenaiResponses] {
            let gw = gateway(api, &base, None).await?;
            for stream in [false, true] {
                let (url, payload) = greeting(api, &gw, stream);
                let res = http
                    .post(url)
                    .header("content-type", "application/json")
                    .body(payload.to_string())
                    .send()
                    .await?;
                let ctx = format!("{} stream={stream} {header:?}", api.as_str());
                assert_eq!(res.status().as_u16(), 429, "{ctx}");
                let got = res.headers().get("retry-after").map(|v| v.as_bytes());
                assert_eq!(got, Some(want.as_bytes()), "{ctx}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn stop_sequence_split_across_chunks_ends_the_reply_and_the_upstream_call() -> Res {
    for (api, field, stop) in [
        (Api::OpenaiChat, "stop", json!("STOP")),
        (Api::OpenaiChat, "stop", json!(["nope", "STOP"])),
        (Api::Anthropic, "stop_sequences", json!(["nope", "STOP"])),
    ] {
        for stream in [false, true] {
            let ctx = format!("{} {field}={stop} stream={stream}", api.as_str());
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let base = format!("http://{}", listener.local_addr()?);
            let upstream_closed = tokio::spawn(async move {
                let (mut s, _) = listener.accept().await.ok()?;
                read_request(&mut s).await.ok()?;
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n";
                s.write_all(head.as_bytes()).await.ok()?;
                for text in ["Hello ", "ST", "OP after"] {
                    let v = json!({ "choices": [{ "index": 0, "delta": { "content": text } }] });
                    s.write_all(format!("data: {v}\n\n").as_bytes())
                        .await
                        .ok()?;
                }
                let _ = s.read(&mut [0u8; 64]).await;
                Some(())
            });

            let gw = gateway(api, &base, None).await?;
            let (url, mut payload) = greeting(api, &gw, stream);
            payload[field] = stop.clone();
            let (status, body) =
                tokio::time::timeout(Duration::from_secs(5), post(&url, payload)).await??;
            assert_eq!(status, 200, "{ctx}: {body}");
            let closed = tokio::time::timeout(Duration::from_secs(5), upstream_closed).await??;
            assert!(closed.is_some(), "{ctx}: upstream failed early");

            let replies = if stream {
                events(&body).into_iter().map(|(_, v)| v).collect()
            } else {
                vec![serde_json::from_str(&body)?]
            };
            let find = |paths: &[&str]| -> Vec<String> {
                replies
                    .iter()
                    .flat_map(|v: &Value| paths.iter().filter_map(|p| v.pointer(p)?.as_str()))
                    .map(str::to_owned)
                    .collect()
            };
            let text = find(&[
                "/choices/0/message/content",
                "/choices/0/delta/content",
                "/content/0/text",
                "/delta/text",
            ]);
            assert_eq!(text.concat(), "Hello ", "{ctx}: {body}");
            let reason = find(&[
                "/choices/0/finish_reason",
                "/stop_reason",
                "/delta/stop_reason",
            ]);
            let seq = find(&["/stop_sequence", "/delta/stop_sequence"]);
            if api == Api::Anthropic {
                assert_eq!(reason, ["stop_sequence"], "{ctx}: {body}");
                assert_eq!(seq, ["STOP"], "{ctx}: {body}");
            } else {
                assert_eq!(reason, ["stop"], "{ctx}: {body}");
            }
        }
    }
    Ok(())
}
