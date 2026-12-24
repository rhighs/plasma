mod common;

use common::{Res, Upstream, call, config, events, gateway, gateway_on, post, upstream};
use plasma_gateway::{Api, serve};
use plasma_provider::Wire;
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

fn sse(frames: &[Value]) -> String {
    frames.iter().map(|v| format!("data: {v}\n\n")).collect()
}

fn claude_block(index: u64, start: Value, deltas: &[Value]) -> Vec<Value> {
    let mut out =
        vec![json!({ "type": "content_block_start", "index": index, "content_block": start })];
    out.extend(
        deltas
            .iter()
            .map(|d| json!({ "type": "content_block_delta", "index": index, "delta": d })),
    );
    out.push(json!({ "type": "content_block_stop", "index": index }));
    out
}

fn claude_thinking(index: u64, text: &str, signature: &str) -> Vec<Value> {
    claude_block(
        index,
        json!({ "type": "thinking", "thinking": "", "signature": "" }),
        &[
            json!({ "type": "thinking_delta", "thinking": text }),
            json!({ "type": "signature_delta", "signature": signature }),
        ],
    )
}

fn claude_tool_turn() -> String {
    let mut frames = vec![
        json!({ "type": "message_start", "message": { "usage": { "input_tokens": 5, "output_tokens": 0 } } }),
    ];
    frames.extend(claude_thinking(0, "first", "sig-1"));
    frames.extend(claude_block(
        1,
        json!({ "type": "text", "text": "" }),
        &[json!({ "type": "text_delta", "text": "Looking." })],
    ));
    frames.extend(claude_thinking(2, "second", "sig-2"));
    frames.extend(claude_thinking(3, "third", "sig-3"));
    frames.extend(claude_block(
        4,
        json!({ "type": "redacted_thinking", "data": "hidden" }),
        &[],
    ));
    frames.extend(claude_block(
        5,
        json!({ "type": "tool_use", "id": "t1", "name": "f", "input": {} }),
        &[json!({ "type": "input_json_delta", "partial_json": "{\"x\":1}" })],
    ));
    frames.push(json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 9 } }));
    frames.push(json!({ "type": "message_stop" }));
    sse(&frames)
}

fn claude_tool_content() -> Value {
    json!([
        { "type": "thinking", "thinking": "first", "signature": "sig-1" },
        { "type": "text", "text": "Looking." },
        { "type": "thinking", "thinking": "second", "signature": "sig-2" },
        { "type": "thinking", "thinking": "third", "signature": "sig-3" },
        { "type": "redacted_thinking", "data": "hidden" },
        { "type": "tool_use", "id": "t1", "name": "f", "input": { "x": 1 } },
    ])
}

fn anthropic_content(body: &str) -> Res<Value> {
    let mut blocks: Vec<Value> = Vec::new();
    let mut args = String::new();
    for (name, v) in events(body) {
        match name.as_str() {
            "content_block_start" => blocks.push(v["content_block"].clone()),
            "content_block_delta" => {
                let last = blocks.last_mut().ok_or("delta before a block")?;
                let field = match v["delta"]["type"].as_str() {
                    Some("text_delta") => "text",
                    Some("thinking_delta") => "thinking",
                    Some("signature_delta") => "signature",
                    _ => {
                        args.push_str(v["delta"]["partial_json"].as_str().unwrap_or(""));
                        continue;
                    }
                };
                let joined = format!(
                    "{}{}",
                    last[field].as_str().unwrap_or(""),
                    v["delta"][field].as_str().unwrap_or("")
                );
                last[field] = json!(joined);
            }
            "content_block_stop" if !args.is_empty() => {
                let last = blocks.last_mut().ok_or("stop before a block")?;
                last["input"] = serde_json::from_str(&std::mem::take(&mut args))?;
            }
            _ => {}
        }
    }
    Ok(Value::Array(blocks))
}

fn responses_tool_turn() -> String {
    sse(&[
        json!({ "type": "response.reasoning_summary_text.delta", "output_index": 0, "summary_index": 0, "delta": "plan" }),
        json!({ "type": "response.output_item.done", "output_index": 0, "item": { "type": "reasoning", "encrypted_content": "enc-1" } }),
        json!({ "type": "response.output_item.done", "output_index": 1, "item": { "type": "reasoning", "encrypted_content": "enc-2" } }),
        json!({ "type": "response.output_item.added", "output_index": 2, "item": { "type": "function_call", "call_id": "c1", "name": "f" } }),
        json!({ "type": "response.output_item.done", "output_index": 2, "item": { "type": "function_call", "call_id": "c1", "name": "f", "arguments": "{\"x\":1}" } }),
        json!({ "type": "response.completed", "response": { "usage": { "input_tokens": 5, "output_tokens": 2 } } }),
    ])
}

fn last_sent(up: &Upstream) -> Res<Value> {
    let g = up.bodies.lock().map_err(|e| e.to_string())?;
    Ok(g.last().cloned().unwrap_or(Value::Null))
}

#[tokio::test]
async fn anthropic_system_entries_stay_in_place_as_user_text() -> Res {
    let up = upstream(claude_tool_turn()).await?;
    let gw = gateway_on(Api::Anthropic, Wire::Anthropic, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/messages"),
        json!({
            "model": "mock/m",
            "max_tokens": 100,
            "system": "be brief",
            "messages": [
                { "role": "user", "content": "one" },
                { "role": "system", "content": [{ "type": "text", "text": "note", "cache_control": { "type": "ephemeral" } }] },
                { "role": "assistant", "content": "two" },
                { "role": "system", "content": "" },
                { "role": "system", "content": [] },
                { "role": "user", "content": "three" },
            ],
        }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let sent = last_sent(&up)?;
    assert_eq!(sent["system"][0]["text"], "be brief", "{sent}");
    let texts: Vec<(&str, Vec<&str>)> = sent["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let blocks = m["content"].as_array().into_iter().flatten();
            (
                m["role"].as_str().unwrap_or(""),
                blocks.filter_map(|b| b["text"].as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        texts,
        [
            ("user", vec!["one", "note"]),
            ("assistant", vec!["two"]),
            ("user", vec!["three"]),
        ],
        "{sent}"
    );
    Ok(())
}

#[tokio::test]
async fn claude_tool_loop_replays_its_reasoning_only_to_claude() -> Res {
    for stream in [false, true] {
        let up = upstream(claude_tool_turn()).await?;
        let gw = gateway_on(Api::Anthropic, Wire::Anthropic, &up.base).await?;
        let mut req = json!({
            "model": "mock/m",
            "max_tokens": 100,
            "stream": stream,
            "messages": [{ "role": "user", "content": "go" }],
        });
        let (_, body) = post(&format!("{gw}/v1/messages"), req.clone()).await?;
        let content = if stream {
            anthropic_content(&body)?
        } else {
            serde_json::from_str::<Value>(&body)?["content"].clone()
        };
        assert_eq!(content, claude_tool_content(), "{body}");

        req["messages"] = json!([
            { "role": "user", "content": "go" },
            { "role": "assistant", "content": content },
            { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "ok" }] },
        ]);
        let (status, body) = post(&format!("{gw}/v1/messages"), req.clone()).await?;
        assert_eq!(status, 200, "{body}");
        let sent = last_sent(&up)?;
        assert_eq!(
            sent["messages"][1]["content"],
            claude_tool_content(),
            "{sent}"
        );

        let up = upstream(TEXT).await?;
        let gw = gateway_on(Api::Anthropic, Wire::OpenaiChat, &up.base).await?;
        let (status, body) = post(&format!("{gw}/v1/messages"), req).await?;
        assert_eq!(status, 200, "{body}");
        let sent = last_sent(&up)?;
        assert_eq!(sent["messages"][1]["content"], "Looking.", "{sent}");
        assert_eq!(sent["messages"][1]["tool_calls"][0]["id"], "t1", "{sent}");
        let raw = sent.to_string();
        for secret in ["thinking", "reasoning", "first", "sig-", "hidden"] {
            assert!(
                !raw.contains(secret),
                "{secret} reached a chat upstream: {raw}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn responses_round_trip_keeps_encrypted_reasoning() -> Res {
    for stream in [false, true] {
        let up = upstream(responses_tool_turn()).await?;
        let gw = gateway_on(Api::OpenaiResponses, Wire::OpenaiResponses, &up.base).await?;
        let url = format!("{gw}/v1/responses");
        let (_, body) = post(
            &url,
            json!({ "model": "mock/m", "input": "go", "stream": stream }),
        )
        .await?;
        let output = if stream {
            let evs = events(&body);
            let names: Vec<&str> = evs.iter().map(|(e, _)| e.as_str()).collect();
            assert_eq!(
                names[2..10],
                [
                    "response.output_item.added",
                    "response.reasoning_summary_part.added",
                    "response.reasoning_summary_text.delta",
                    "response.reasoning_summary_text.done",
                    "response.reasoning_summary_part.done",
                    "response.output_item.done",
                    "response.output_item.added",
                    "response.output_item.done",
                ],
                "{body}"
            );
            let done: Vec<Value> = evs
                .iter()
                .filter(|(e, _)| e == "response.output_item.done")
                .map(|(_, v)| v["item"].clone())
                .collect();
            let last = evs.last().ok_or("no events")?;
            assert_eq!(last.1["response"]["output"], json!(done), "{body}");
            done
        } else {
            let v: Value = serde_json::from_str(&body)?;
            v["output"].as_array().cloned().unwrap_or_default()
        };
        assert!(
            output[0]["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("rs_")),
            "{body}"
        );

        let mut input = vec![json!({ "role": "user", "content": "go" })];
        input.extend(output);
        input.push(json!({ "type": "function_call_output", "call_id": "c1", "output": "ok" }));
        let (status, body) = post(&url, json!({ "model": "mock/m", "input": input })).await?;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            last_sent(&up)?["input"],
            json!([
                { "role": "user", "content": "go" },
                { "type": "reasoning", "summary": [{ "type": "summary_text", "text": "plan" }], "encrypted_content": "enc-1" },
                { "type": "reasoning", "summary": [], "encrypted_content": "enc-2" },
                { "type": "function_call", "call_id": "c1", "name": "f", "arguments": "{\"x\":1}" },
                { "type": "function_call_output", "call_id": "c1", "output": "ok" },
            ])
        );
    }
    Ok(())
}

#[tokio::test]
async fn foreign_signatures_are_not_returned() -> Res {
    let claude = upstream(claude_tool_turn()).await?;
    let openai = upstream(responses_tool_turn()).await?;
    let behind_responses = gateway_on(Api::OpenaiResponses, Wire::Anthropic, &claude.base).await?;
    let behind_anthropic = gateway_on(Api::Anthropic, Wire::OpenaiResponses, &openai.base).await?;
    for stream in [false, true] {
        let (_, body) = post(
            &format!("{behind_responses}/v1/responses"),
            json!({ "model": "mock/m", "input": "go", "stream": stream }),
        )
        .await?;
        assert!(
            body.contains("first") && body.contains("Looking."),
            "{body}"
        );
        assert!(!body.contains("sig-") && !body.contains("hidden"), "{body}");

        let (_, body) = post(
            &format!("{behind_anthropic}/v1/messages"),
            json!({ "model": "mock/m", "max_tokens": 100, "stream": stream, "messages": [{ "role": "user", "content": "go" }] }),
        )
        .await?;
        assert!(body.contains("plan") && body.contains("tool_use"), "{body}");
        assert!(!body.contains("enc-"), "{body}");
    }
    Ok(())
}

#[tokio::test]
async fn inline_user_images_reach_the_upstream_in_every_api() -> Res {
    let data_url = "data:image/png;base64,AAAA";
    let cases = [
        (
            Api::OpenaiChat,
            "chat/completions",
            "messages",
            json!([{ "type": "text", "text": "look" }, { "type": "image_url", "image_url": { "url": data_url } }]),
        ),
        (
            Api::Anthropic,
            "messages",
            "messages",
            json!([{ "type": "text", "text": "look" }, { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } }]),
        ),
        (
            Api::OpenaiResponses,
            "responses",
            "input",
            json!([{ "type": "input_text", "text": "look" }, { "type": "input_image", "image_url": data_url }]),
        ),
    ];
    let up = upstream(TEXT).await?;
    for (api, path, field, content) in cases {
        let gw = gateway(api, &up.base, None).await?;
        let mut req = json!({ "model": "mock/m", "max_tokens": 100 });
        req[field] = json!([{ "role": "user", "content": content }]);
        let (status, body) = post(&format!("{gw}/v1/{path}"), req).await?;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            last_sent(&up)?["messages"],
            json!([{ "role": "user", "content": [
                { "type": "text", "text": "look" },
                { "type": "image_url", "image_url": { "url": data_url } },
            ] }]),
            "{path}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn inline_tool_result_images_reach_the_upstream() -> Res {
    let image = json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } });
    let up = upstream(claude_tool_turn()).await?;
    let gw = gateway_on(Api::Anthropic, Wire::Anthropic, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 100, "messages": [
            { "role": "user", "content": "shoot" },
            { "role": "assistant", "content": [
                { "type": "tool_use", "id": "t0", "name": "shot", "input": {} },
                { "type": "tool_use", "id": "t1", "name": "shot", "input": {} },
            ] },
            { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": "t0", "content": [{ "type": "text", "text": "done" }, image] },
                { "type": "tool_result", "tool_use_id": "t1", "content": "none" },
            ] },
        ] }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let sent = last_sent(&up)?;
    let results = &sent["messages"][2]["content"];
    assert_eq!(
        results[0],
        json!({ "type": "tool_result", "tool_use_id": "t0", "content": [{ "type": "text", "text": "done" }, image] }),
        "{sent}"
    );
    assert_eq!(results[1]["content"], "none", "{sent}");

    let output = json!([
        { "type": "input_text", "text": "done" },
        { "type": "input_image", "image_url": "data:image/png;base64,AAAA" },
    ]);
    let up = upstream(responses_tool_turn()).await?;
    let gw = gateway_on(Api::OpenaiResponses, Wire::OpenaiResponses, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "input": [
            { "role": "user", "content": "shoot" },
            { "type": "function_call", "call_id": "c0", "name": "shot", "arguments": "{}" },
            { "type": "function_call_output", "call_id": "c0", "output": output },
        ] }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let sent = last_sent(&up)?;
    assert_eq!(sent["input"][2]["output"], output, "{sent}");
    Ok(())
}
