mod common;

use common::{Res, call, config, gateway, post, upstream};
use plasma_gateway::{Api, serve};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const TEXT: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\" world\"}}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n",
    "data: [DONE]\n\n",
);

const TOOL: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"weather\",\"arguments\":\"\"}}]}}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"city\\\":\"}}]}}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Rome\\\"}\"}}]}}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: [DONE]\n\n",
);

#[tokio::test]
async fn chat_text_non_stream_and_stream() -> Res {
    let up = upstream(TEXT).await?;
    let gw = gateway(Api::OpenaiChat, &up.base, None).await?;
    let url = format!("{gw}/v1/chat/completions");
    let messages = json!([{ "role": "user", "content": "hi" }]);

    let (status, body) = post(&url, json!({ "model": "mock/m", "messages": messages })).await?;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["choices"][0]["message"]["content"], "Hello world");
    assert_eq!(v["choices"][0]["finish_reason"], "stop");
    assert_eq!(v["usage"]["prompt_tokens"], 5);
    assert_eq!(v["usage"]["completion_tokens"], 2);

    let (status, body) = post(
        &url,
        json!({ "model": "mock/m", "messages": messages, "stream": true, "stream_options": { "include_usage": true } }),
    )
    .await?;
    assert_eq!(status, 200);
    assert!(body.contains("\"content\":\"Hello\""), "{body}");
    assert!(body.contains("\"finish_reason\":\"stop\""), "{body}");
    assert!(body.contains("\"prompt_tokens\":5"), "{body}");
    assert!(body.trim_end().ends_with("data: [DONE]"), "{body}");
    Ok(())
}

#[tokio::test]
async fn chat_tool_calls_pass_through_both_ways() -> Res {
    let up = upstream(TOOL).await?;
    let gw = gateway(Api::OpenaiChat, &up.base, None).await?;
    let url = format!("{gw}/v1/chat/completions");
    let request = json!({
        "model": "mock/m",
        "messages": [
            { "role": "user", "content": "weather?" },
            { "role": "assistant", "content": null, "tool_calls": [{ "id": "c0", "type": "function", "function": { "name": "weather", "arguments": "{\"city\":\"Oslo\"}" } }] },
            { "role": "tool", "tool_call_id": "c0", "content": "cold" },
        ],
        "tools": [{ "type": "function", "function": { "name": "weather", "description": "d", "parameters": { "type": "object", "properties": {} } } }],
    });
    let (status, body) = post(&url, request.clone()).await?;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    let call = &v["choices"][0]["message"]["tool_calls"][0];
    assert_eq!(call["id"], "call_1");
    assert_eq!(call["function"]["name"], "weather");
    assert_eq!(call["function"]["arguments"], "{\"city\":\"Rome\"}");
    assert_eq!(v["choices"][0]["finish_reason"], "tool_calls");

    let sent = up.bodies.lock().map_err(|e| e.to_string())?[0].clone();
    let roles: Vec<&str> = sent["messages"]
        .as_array()
        .map(|m| m.iter().filter_map(|x| x["role"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(roles, ["user", "assistant", "tool"]);
    assert_eq!(sent["tools"][0]["function"]["name"], "weather");

    let mut streamed = request;
    streamed["stream"] = json!(true);
    let (_, body) = post(&url, streamed).await?;
    assert!(body.contains("\"name\":\"weather\""), "{body}");
    assert!(body.contains("\"finish_reason\":\"tool_calls\""), "{body}");
    Ok(())
}

#[tokio::test]
async fn anthropic_messages_round_trip() -> Res {
    let up = upstream(TEXT).await?;
    let gw = gateway(Api::Anthropic, &up.base, None).await?;
    let url = format!("{gw}/v1/messages");
    let request = json!({
        "model": "mock/m",
        "max_tokens": 100,
        "system": "be brief",
        "messages": [
            { "role": "user", "content": "weather?" },
            { "role": "assistant", "content": [{ "type": "tool_use", "id": "t0", "name": "weather", "input": { "city": "Oslo" } }] },
            { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t0", "content": "cold" }] },
        ],
    });
    let (status, body) = post(&url, request.clone()).await?;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["type"], "message");
    assert_eq!(v["content"][0]["text"], "Hello world");
    assert_eq!(v["stop_reason"], "end_turn");
    assert_eq!(v["usage"]["input_tokens"], 5);

    let sent = up.bodies.lock().map_err(|e| e.to_string())?[0].clone();
    let roles: Vec<&str> = sent["messages"]
        .as_array()
        .map(|m| m.iter().filter_map(|x| x["role"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(roles, ["system", "user", "assistant", "tool"]);

    let mut streamed = request;
    streamed["stream"] = json!(true);
    let (_, body) = post(&url, streamed).await?;
    let events: Vec<&str> = body
        .lines()
        .filter_map(|l| l.strip_prefix("event: "))
        .collect();
    assert_eq!(
        events,
        [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop",
        ],
        "{body}"
    );
    assert!(body.contains("\"stop_reason\":\"end_turn\""), "{body}");
    Ok(())
}

#[tokio::test]
async fn anthropic_tool_use_stream() -> Res {
    let up = upstream(TOOL).await?;
    let gw = gateway(Api::Anthropic, &up.base, None).await?;
    let (_, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 100, "stream": true, "messages": [{ "role": "user", "content": "w" }], "tools": [{ "name": "weather", "input_schema": { "type": "object" } }] }),
    )
    .await?;
    assert!(body.contains("\"type\":\"tool_use\""), "{body}");
    assert!(body.contains("\"type\":\"input_json_delta\""), "{body}");
    assert!(body.contains("\"stop_reason\":\"tool_use\""), "{body}");
    Ok(())
}

#[tokio::test]
async fn responses_round_trip_and_rejects_stored_state() -> Res {
    let up = upstream(TEXT).await?;
    let gw = gateway(Api::OpenaiResponses, &up.base, None).await?;
    let url = format!("{gw}/v1/responses");

    let (status, body) = post(
        &url,
        json!({ "model": "mock/m", "instructions": "be brief", "input": "hi" }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["object"], "response");
    assert_eq!(v["status"], "completed");
    assert_eq!(v["output"][0]["content"][0]["text"], "Hello world");
    assert_eq!(v["usage"]["input_tokens"], 5);

    let (_, body) = post(
        &url,
        json!({ "model": "mock/m", "input": "hi", "stream": true }),
    )
    .await?;
    let events: Vec<&str> = body
        .lines()
        .filter_map(|l| l.strip_prefix("event: "))
        .collect();
    assert_eq!(events.first(), Some(&"response.created"), "{body}");
    assert_eq!(events.get(1), Some(&"response.in_progress"), "{body}");
    assert_eq!(events.last(), Some(&"response.completed"), "{body}");
    assert!(events.contains(&"response.output_text.delta"), "{body}");

    let (status, body) = post(
        &url,
        json!({ "model": "mock/m", "input": "hi", "previous_response_id": "resp_1" }),
    )
    .await?;
    assert_eq!(status, 400, "{body}");
    Ok(())
}

#[tokio::test]
async fn responses_function_call_stream() -> Res {
    let up = upstream(TOOL).await?;
    let gw = gateway(Api::OpenaiResponses, &up.base, None).await?;
    let (_, body) = post(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "input": [{ "role": "user", "content": "w" }], "stream": true, "tools": [{ "type": "function", "name": "weather", "parameters": { "type": "object" } }] }),
    )
    .await?;
    assert!(
        body.contains("response.function_call_arguments.delta"),
        "{body}"
    );
    assert!(
        body.contains("\"arguments\":\"{\\\"city\\\":\\\"Rome\\\"}\""),
        "{body}"
    );
    assert!(body.contains("\"call_id\":\"call_1\""), "{body}");
    Ok(())
}

#[tokio::test]
async fn auth_key_is_enforced_with_dialect_errors() -> Res {
    let up = upstream(TEXT).await?;
    let gw = gateway(Api::Anthropic, &up.base, Some("s3cret")).await?;
    let url = format!("{gw}/v1/models");

    let (status, body) = call("GET", &url, None, &[]).await?;
    assert_eq!(status, 401);
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["type"], "error");
    assert_eq!(v["error"]["type"], "authentication_error");

    let (status, _) = call("GET", &url, None, &[("authorization", "Bearer nope")]).await?;
    assert_eq!(status, 401);
    let (status, _) = call("GET", &url, None, &[("authorization", "Bearer s3cret")]).await?;
    assert_eq!(status, 200);
    let (status, _) = call("GET", &url, None, &[("authorization", "bearer s3cret")]).await?;
    assert_eq!(status, 200);
    let (status, _) = call("GET", &url, None, &[("x-api-key", "s3cret")]).await?;
    assert_eq!(status, 200);
    Ok(())
}

#[tokio::test]
async fn unknown_model_and_route_are_dialect_errors() -> Res {
    let up = upstream(TEXT).await?;
    let gw = gateway(Api::OpenaiChat, &up.base, None).await?;
    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "nope/x", "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await?;
    assert_eq!(status, 404, "{body}");
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["error"]["type"], "invalid_request_error");

    let (status, _) = post(&format!("{gw}/v1/messages"), json!({})).await?;
    assert_eq!(status, 404);
    assert!(up.bodies.lock().map_err(|e| e.to_string())?.is_empty());
    Ok(())
}

#[tokio::test]
async fn refuses_to_listen_beyond_loopback_without_a_key() {
    let mut cfg = config(Api::OpenaiChat, "http://127.0.0.1:1", None);
    cfg.host = [0, 0, 0, 0].into();
    let err = serve(cfg, CancellationToken::new()).await.err();
    assert!(err.is_some_and(|e| e.contains("--key")));
}
