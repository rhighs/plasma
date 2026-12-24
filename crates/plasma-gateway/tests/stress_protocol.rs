mod common;

use common::{Res, Upstream, events, gateway as start_gateway, post, upstream};
use plasma_gateway::Api;
use serde_json::{Value, json};

const DONE: &str = "data: [DONE]\n\n";

async fn gateway(api: Api, base: &str) -> Res<String> {
    start_gateway(api, base, None).await
}

fn frame(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn delta(d: Value) -> String {
    frame(json!({ "choices": [{ "index": 0, "delta": d }] }))
}

fn finish(reason: &str) -> String {
    frame(json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }] }))
}

fn usage_frame(u: Value) -> String {
    frame(json!({ "choices": [], "usage": u }))
}

fn sse(parts: &[String]) -> String {
    let mut s = parts.concat();
    s.push_str(DONE);
    s
}

fn tool_chunk(index: u64, id: Option<&str>, name: Option<&str>, args: &str) -> String {
    let mut call = json!({ "index": index, "function": { "arguments": args } });
    if let Some(id) = id {
        call["id"] = json!(id);
        call["type"] = json!("function");
    }
    if let Some(name) = name {
        call["function"]["name"] = json!(name);
    }
    delta(json!({ "tool_calls": [call] }))
}

fn sent(up: &Upstream) -> Res<Value> {
    let g = up.bodies.lock().map_err(|e| e.to_string())?;
    Ok(g.first().cloned().unwrap_or(Value::Null))
}

fn interleaved_tools() -> String {
    sse(&[
        tool_chunk(0, Some("a"), Some("f"), "{\"x\":"),
        tool_chunk(1, Some("b"), Some("g"), "{\"y\":"),
        tool_chunk(0, None, None, "1}"),
        tool_chunk(1, None, None, "2}"),
        finish("tool_calls"),
    ])
}

fn no_arg_tool() -> String {
    sse(&[
        tool_chunk(0, Some("c1"), Some("ping"), ""),
        finish("tool_calls"),
    ])
}

fn text_stream() -> String {
    sse(&[
        delta(json!({ "content": "Hi" })),
        finish("stop"),
        usage_frame(json!({ "prompt_tokens": 5, "completion_tokens": 2 })),
    ])
}

fn anthropic_tool_inputs(body: &str) -> Vec<String> {
    let mut out: Vec<(u64, String)> = Vec::new();
    for (_, v) in events(body) {
        let index = v["index"].as_u64().unwrap_or(0);
        match v["type"].as_str() {
            Some("content_block_start") if v["content_block"]["type"] == "tool_use" => {
                out.push((index, String::new()));
            }
            Some("content_block_delta") if v["delta"]["type"] == "input_json_delta" => {
                if let Some(e) = out.iter_mut().find(|(k, _)| *k == index) {
                    e.1.push_str(v["delta"]["partial_json"].as_str().unwrap_or(""));
                }
            }
            _ => {}
        }
    }
    out.into_iter().map(|(_, s)| s).collect()
}

fn check_anthropic(body: &str) -> Result<Vec<String>, String> {
    let evs = events(body);
    if evs.first().map(|e| e.0.as_str()) != Some("message_start") {
        return Err(format!("first event is not message_start: {body}"));
    }
    if evs.last().map(|e| e.0.as_str()) != Some("message_stop") {
        return Err(format!("last event is not message_stop: {body}"));
    }
    let mut open: Option<u64> = None;
    let mut next = 0u64;
    let mut kinds = Vec::new();
    for (e, v) in &evs {
        let idx = v["index"].as_u64();
        match e.as_str() {
            "content_block_start" => {
                if open.is_some() {
                    return Err(format!("block started while another is open: {body}"));
                }
                if idx != Some(next) {
                    return Err(format!("block index {idx:?}, expected {next}: {body}"));
                }
                kinds.push(v["content_block"]["type"].as_str().unwrap_or("").to_owned());
                open = idx;
                next += 1;
            }
            "content_block_delta" if open != idx => {
                return Err(format!(
                    "delta for block {idx:?} but {open:?} is open: {body}"
                ));
            }
            "content_block_stop" => {
                if open != idx {
                    return Err(format!(
                        "stop for block {idx:?} but {open:?} is open: {body}"
                    ));
                }
                open = None;
            }
            "message_delta" if open.is_some() => {
                return Err(format!("message_delta with an open block: {body}"));
            }
            _ => {}
        }
    }
    if open.is_some() {
        return Err(format!("block left open: {body}"));
    }
    Ok(kinds)
}

fn chat_tool_args(body: &str) -> String {
    events(body)
        .iter()
        .filter_map(|(_, v)| {
            v.pointer("/choices/0/delta/tool_calls/0/function/arguments")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect()
}

#[tokio::test]
async fn anthropic_stream_keeps_interleaved_parallel_tool_args_apart() -> Res {
    let up = upstream(interleaved_tools()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 50, "stream": true, "messages": [{ "role": "user", "content": "go" }], "tools": [{ "name": "f", "input_schema": { "type": "object" } }, { "name": "g", "input_schema": { "type": "object" } }] }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        anthropic_tool_inputs(&body),
        ["{\"x\":1}", "{\"y\":2}"],
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_non_stream_keeps_interleaved_parallel_tool_args_apart() -> Res {
    let up = upstream(interleaved_tools()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 50, "messages": [{ "role": "user", "content": "go" }] }),
    )
    .await?;
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["content"][0]["input"], json!({ "x": 1 }), "{body}");
    assert_eq!(v["content"][1]["input"], json!({ "y": 2 }), "{body}");
    Ok(())
}

#[tokio::test]
async fn responses_stream_keeps_interleaved_parallel_tool_args_apart() -> Res {
    let up = upstream(interleaved_tools()).await?;
    let gw = gateway(Api::OpenaiResponses, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "input": "go", "stream": true }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let args: Vec<String> = events(&body)
        .iter()
        .filter(|(e, v)| e == "response.output_item.done" && v["item"]["type"] == "function_call")
        .map(|(_, v)| v["item"]["arguments"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(args, ["{\"x\":1}", "{\"y\":2}"], "{body}");
    Ok(())
}

#[tokio::test]
async fn chat_stream_keeps_interleaved_parallel_tool_args_apart() -> Res {
    let up = upstream(interleaved_tools()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "mock/m", "stream": true, "messages": [{ "role": "user", "content": "go" }] }),
    )
    .await?;
    let mut per: [String; 2] = Default::default();
    for (_, v) in events(&body) {
        let call = &v["choices"][0]["delta"]["tool_calls"][0];
        if let (Some(i), Some(a)) = (
            call["index"].as_u64(),
            call["function"]["arguments"].as_str(),
        ) && let Some(slot) = per.get_mut(i as usize)
        {
            slot.push_str(a);
        }
    }
    assert_eq!(
        per,
        ["{\"x\":1}".to_owned(), "{\"y\":2}".to_owned()],
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_no_arg_tool_call_has_valid_json_arguments() -> Res {
    let up = upstream(no_arg_tool()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let url = format!("{gw}/v1/chat/completions");
    let messages = json!([{ "role": "user", "content": "go" }]);

    let (_, body) = post(&url, json!({ "model": "mock/m", "messages": messages })).await?;
    let v: Value = serde_json::from_str(&body)?;
    let args = v["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"]
        .as_str()
        .unwrap_or("<missing>");
    assert!(
        serde_json::from_str::<Value>(args).is_ok(),
        "non-stream arguments {args:?} is not JSON: {body}"
    );

    let (_, body) = post(
        &url,
        json!({ "model": "mock/m", "messages": messages, "stream": true }),
    )
    .await?;
    let joined = chat_tool_args(&body);
    assert!(
        serde_json::from_str::<Value>(&joined).is_ok(),
        "streamed arguments {joined:?} is not JSON: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn responses_no_arg_tool_call_has_valid_json_arguments() -> Res {
    let up = upstream(no_arg_tool()).await?;
    let gw = gateway(Api::OpenaiResponses, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "input": "go" }),
    )
    .await?;
    let v: Value = serde_json::from_str(&body)?;
    let args = v["output"][0]["arguments"].as_str().unwrap_or("<missing>");
    assert!(
        serde_json::from_str::<Value>(args).is_ok(),
        "arguments {args:?} is not JSON: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_blocks_are_well_nested_across_reasoning_text_and_tools() -> Res {
    let up = upstream(sse(&[
        delta(json!({ "reasoning_content": "think" })),
        delta(json!({ "content": "A" })),
        tool_chunk(0, Some("c1"), Some("f"), "{\"a\":"),
        tool_chunk(0, None, None, "1}"),
        delta(json!({ "content": "B" })),
        finish("tool_calls"),
    ]))
    .await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 50, "stream": true, "messages": [{ "role": "user", "content": "go" }] }),
    )
    .await?;
    let kinds = check_anthropic(&body)?;
    assert_eq!(kinds, ["thinking", "text", "tool_use", "text"], "{body}");
    assert!(body.contains("\"stop_reason\":\"tool_use\""), "{body}");
    Ok(())
}

#[tokio::test]
async fn anthropic_stream_keeps_queued_tool_args_across_text() -> Res {
    let up = upstream(sse(&[
        tool_chunk(0, Some("a"), Some("f"), "{\"x\":"),
        tool_chunk(1, Some("b"), Some("g"), "{\"y\":"),
        delta(json!({ "content": "A" })),
        tool_chunk(0, None, None, "1}"),
        tool_chunk(1, None, None, "2}"),
        finish("tool_calls"),
    ]))
    .await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 50, "stream": true, "messages": [{ "role": "user", "content": "go" }], "tools": [{ "name": "f", "input_schema": { "type": "object" } }, { "name": "g", "input_schema": { "type": "object" } }] }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        anthropic_tool_inputs(&body),
        ["{\"x\":1}", "{\"y\":2}"],
        "{body}"
    );
    let kinds = check_anthropic(&body)?;
    assert_eq!(kinds, ["tool_use", "tool_use", "text"], "{body}");
    Ok(())
}

fn late_signature() -> String {
    sse(&[
        delta(json!({ "reasoning_content": "think" })),
        delta(json!({ "content": "A" })),
        delta(json!({ "thinking_blocks": [{ "type": "thinking", "signature": "sig-1" }] })),
        finish("stop"),
    ])
}

#[tokio::test]
async fn anthropic_stream_keeps_late_thinking_signature() -> Res {
    let up = upstream(late_signature()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 50, "stream": true, "messages": [{ "role": "user", "content": "go" }] }),
    )
    .await?;
    let kinds = check_anthropic(&body)?;
    assert_eq!(kinds, ["thinking", "text", "thinking"], "{body}");
    assert!(
        events(&body)
            .iter()
            .any(|(_, v)| v["delta"]["type"] == "signature_delta"
                && v["delta"]["signature"] == "sig-1"),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_non_stream_keeps_signature_without_reasoning() -> Res {
    let up = upstream(sse(&[
        delta(json!({ "thinking_blocks": [{ "type": "thinking", "signature": "sig-1" }] })),
        delta(json!({ "content": "A" })),
        finish("stop"),
    ]))
    .await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 50, "messages": [{ "role": "user", "content": "go" }] }),
    )
    .await?;
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(
        v["content"][0],
        json!({ "type": "thinking", "thinking": "", "signature": "sig-1" }),
        "{body}"
    );
    assert_eq!(v["content"][1]["text"], "A", "{body}");
    Ok(())
}

#[tokio::test]
async fn empty_reply_is_well_formed_in_every_dialect() -> Res {
    let empty = || sse(&[finish("stop")]);

    let up = upstream(empty()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let url = format!("{gw}/v1/messages");
    let req = json!({ "model": "mock/m", "max_tokens": 5, "messages": [{ "role": "user", "content": "x" }] });
    let (_, body) = post(&url, req.clone()).await?;
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["content"], json!([]), "{body}");
    assert_eq!(v["stop_reason"], "end_turn");
    let mut s = req;
    s["stream"] = json!(true);
    let (_, body) = post(&url, s).await?;
    check_anthropic(&body)?;

    let up = upstream(empty()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "mock/m", "messages": [{ "role": "user", "content": "x" }] }),
    )
    .await?;
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["choices"][0]["message"]["content"], "", "{body}");
    assert_eq!(v["choices"][0]["finish_reason"], "stop");

    let up = upstream(empty()).await?;
    let gw = gateway(Api::OpenaiResponses, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "input": "x" }),
    )
    .await?;
    let v: Value = serde_json::from_str(&body)?;
    assert_eq!(v["output"], json!([]), "{body}");
    assert_eq!(v["status"], "completed");
    Ok(())
}

#[tokio::test]
async fn cache_and_reasoning_usage_is_reported_per_dialect() -> Res {
    let stream = || {
        sse(&[
            delta(json!({ "content": "Hi" })),
            finish("stop"),
            usage_frame(json!({
                "prompt_tokens": 10,
                "completion_tokens": 4,
                "prompt_tokens_details": { "cached_tokens": 3 },
                "completion_tokens_details": { "reasoning_tokens": 2 },
            })),
        ])
    };

    let up = upstream(stream()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "mock/m", "messages": [{ "role": "user", "content": "x" }] }),
    )
    .await?;
    let u: Value = serde_json::from_str(&body)?;
    let u = &u["usage"];
    assert_eq!(u["prompt_tokens"], 10, "{u}");
    assert_eq!(u["completion_tokens"], 4, "{u}");
    assert_eq!(u["total_tokens"], 14, "{u}");
    assert_eq!(u["prompt_tokens_details"]["cached_tokens"], 3, "{u}");
    assert_eq!(u["completion_tokens_details"]["reasoning_tokens"], 2, "{u}");

    let up = upstream(stream()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 9, "messages": [{ "role": "user", "content": "x" }] }),
    )
    .await?;
    let u: Value = serde_json::from_str(&body)?;
    let u = &u["usage"];
    assert_eq!(u["input_tokens"], 7, "{u}");
    assert_eq!(u["cache_read_input_tokens"], 3, "{u}");
    assert_eq!(u["output_tokens"], 4, "{u}");

    let up = upstream(stream()).await?;
    let gw = gateway(Api::OpenaiResponses, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "input": "x" }),
    )
    .await?;
    let u: Value = serde_json::from_str(&body)?;
    let u = &u["usage"];
    assert_eq!(u["input_tokens"], 10, "{u}");
    assert_eq!(u["total_tokens"], 14, "{u}");
    assert_eq!(u["input_tokens_details"]["cached_tokens"], 3, "{u}");
    assert_eq!(u["output_tokens_details"]["reasoning_tokens"], 2, "{u}");
    Ok(())
}

#[tokio::test]
async fn unusable_images_are_a_clean_400_in_every_dialect() -> Res {
    let up = upstream(text_stream()).await?;
    let url = format!("{}/i.png", up.base);
    let chat = |image: Value| json!([{ "role": "user", "content": [{ "type": "image_url", "image_url": image }] }]);
    let anthropic = |block: Value| json!([{ "role": "user", "content": [block] }]);
    let responses = |image: Value| json!([{ "role": "user", "content": [image] }]);
    let cases = [
        (Api::OpenaiChat, chat(json!({ "url": url }))),
        (
            Api::OpenaiChat,
            chat(json!({ "url": "data:image/png,AAAA" })),
        ),
        (
            Api::Anthropic,
            anthropic(json!({ "type": "image", "source": { "type": "url", "url": url } })),
        ),
        (
            Api::Anthropic,
            anthropic(json!({ "type": "image", "source": { "type": "file", "file_id": "f" } })),
        ),
        (
            Api::Anthropic,
            anthropic(json!({
                "type": "tool_result",
                "tool_use_id": "t0",
                "content": [{ "type": "image", "source": { "type": "url", "url": url } }],
            })),
        ),
        (
            Api::OpenaiResponses,
            responses(json!({ "type": "input_image", "image_url": url })),
        ),
        (
            Api::OpenaiResponses,
            responses(json!({ "type": "input_image", "file_id": "f" })),
        ),
    ];
    for (api, history) in cases {
        let gw = gateway(api, &up.base).await?;
        let (path, field) = match api {
            Api::OpenaiChat => ("chat/completions", "messages"),
            Api::Anthropic => ("messages", "messages"),
            Api::OpenaiResponses => ("responses", "input"),
        };
        let mut req = json!({ "model": "mock/m", "max_tokens": 5 });
        req[field] = history;
        let (status, body) = post(&format!("{gw}/v1/{path}"), req).await?;
        assert_eq!(status, 400, "{body}");
        let v: Value = serde_json::from_str(&body)?;
        assert_eq!(v["error"]["type"], "invalid_request_error", "{body}");
        assert!(
            v["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("send the image inline as base64 data")),
            "{body}"
        );
    }
    let gw = gateway(Api::Anthropic, &up.base).await?;
    for (role, media_type) in [("assistant", "image/png"), ("user", "text/plain")] {
        let image = json!({ "type": "image", "source": { "type": "base64", "media_type": media_type, "data": "AAAA" } });
        let (status, body) = post(
            &format!("{gw}/v1/messages"),
            json!({ "model": "mock/m", "max_tokens": 5, "messages": [{ "role": role, "content": [image] }] }),
        )
        .await?;
        assert_eq!(status, 400, "{body}");
    }
    assert!(
        up.bodies.lock().map_err(|e| e.to_string())?.is_empty(),
        "a remote image was fetched or sent upstream"
    );
    Ok(())
}

#[tokio::test]
async fn chat_n_above_one_is_not_silently_collapsed() -> Res {
    let up = upstream(text_stream()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "mock/m", "n": 2, "messages": [{ "role": "user", "content": "x" }] }),
    )
    .await?;
    let v: Value = serde_json::from_str(&body)?;
    let choices = v["choices"].as_array().map_or(0, Vec::len);
    assert!(
        status == 400 || choices == 2,
        "n=2 returned status {status} with {choices} choice(s): {body}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_response_format_json_schema_is_not_silently_ignored() -> Res {
    let up = upstream(text_stream()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({
            "model": "mock/m",
            "messages": [{ "role": "user", "content": "x" }],
            "response_format": { "type": "json_schema", "json_schema": { "name": "r", "schema": { "type": "object" } } },
        }),
    )
    .await?;
    assert_eq!(
        status, 400,
        "json_schema response_format was accepted: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_tool_choice_none_does_not_offer_tools() -> Res {
    let up = upstream(text_stream()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({
            "model": "mock/m",
            "messages": [{ "role": "user", "content": "x" }],
            "tools": [{ "type": "function", "function": { "name": "f", "parameters": { "type": "object" } } }],
            "tool_choice": "none",
        }),
    )
    .await?;
    let offered = !sent(&up)?["tools"].is_null();
    assert!(
        status == 400 || !offered,
        "tool_choice none still sent tools upstream (status {status}): {body}"
    );
    Ok(())
}

#[tokio::test]
async fn chat_forced_tool_choice_is_not_silently_ignored() -> Res {
    let up = upstream(text_stream()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({
            "model": "mock/m",
            "messages": [{ "role": "user", "content": "x" }],
            "tools": [{ "type": "function", "function": { "name": "f", "parameters": { "type": "object" } } }],
            "tool_choice": { "type": "function", "function": { "name": "f" } },
        }),
    )
    .await?;
    assert_eq!(
        status, 400,
        "forced tool_choice was accepted and dropped: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_forced_tool_choice_is_not_silently_ignored() -> Res {
    let up = upstream(text_stream()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/messages"),
        json!({
            "model": "mock/m",
            "max_tokens": 5,
            "messages": [{ "role": "user", "content": "x" }],
            "tools": [{ "name": "f", "input_schema": { "type": "object" } }],
            "tool_choice": { "type": "any" },
        }),
    )
    .await?;
    assert_eq!(
        status, 400,
        "forced tool_choice was accepted and dropped: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_server_tools_are_rejected_like_responses_non_function_tools() -> Res {
    let up = upstream(text_stream()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/messages"),
        json!({
            "model": "mock/m",
            "max_tokens": 5,
            "messages": [{ "role": "user", "content": "x" }],
            "tools": [{ "type": "bash_20250124", "name": "bash" }],
        }),
    )
    .await?;
    assert_eq!(status, 400, "built-in tool became a function tool: {body}");
    Ok(())
}

#[tokio::test]
async fn anthropic_system_blocks_do_not_run_together() -> Res {
    let up = upstream(text_stream()).await?;
    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/messages"),
        json!({
            "model": "mock/m",
            "max_tokens": 5,
            "system": [{ "type": "text", "text": "First." }, { "type": "text", "text": "Second." }],
            "messages": [{ "role": "user", "content": "x" }],
        }),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let system = sent(&up)?["messages"][0]["content"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    assert!(
        system.contains("First.")
            && system.contains("Second.")
            && !system.contains("First.Second."),
        "system blocks were glued together: {system:?}"
    );
    Ok(())
}

#[tokio::test]
async fn responses_stream_error_is_reported_as_response_failed() -> Res {
    let up = upstream(sse(&[
        delta(json!({ "content": "Hi" })),
        frame(json!({ "error": { "message": "boom", "type": "server_error" } })),
    ]))
    .await?;
    let gw = gateway(Api::OpenaiResponses, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/responses"),
        json!({ "model": "mock/m", "input": "x", "stream": true }),
    )
    .await?;
    assert_eq!(status, 200);
    let names: Vec<String> = events(&body).into_iter().map(|(e, _)| e).collect();
    assert!(
        names.iter().any(|n| n == "response.failed"),
        "stream ended with {names:?}, no response.failed, so clients that key on it only see a closed stream"
    );
    Ok(())
}

#[tokio::test]
async fn mid_stream_errors_surface_in_chat_and_anthropic() -> Res {
    let broken = || {
        sse(&[
            delta(json!({ "content": "Hi" })),
            frame(json!({ "error": { "message": "boom", "type": "server_error" } })),
        ])
    };
    let up = upstream(broken()).await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "mock/m", "stream": true, "messages": [{ "role": "user", "content": "x" }] }),
    )
    .await?;
    assert!(
        events(&body).iter().any(|(_, v)| v["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("boom"))),
        "{body}"
    );

    let gw = gateway(Api::Anthropic, &up.base).await?;
    let (_, body) = post(
        &format!("{gw}/v1/messages"),
        json!({ "model": "mock/m", "max_tokens": 5, "stream": true, "messages": [{ "role": "user", "content": "x" }] }),
    )
    .await?;
    let err = events(&body)
        .into_iter()
        .find(|(e, _)| e == "error")
        .map(|(_, v)| v);
    assert!(
        err.is_some_and(|v| v["type"] == "error" && v["error"]["message"].is_string()),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn error_before_any_output_is_an_http_error_not_a_200_stream() -> Res {
    let up = upstream(sse(&[frame(json!({
        "error": { "message": "slow down", "type": "rate_limit_error", "code": "rate_limit_exceeded" }
    }))]))
    .await?;
    let gw = gateway(Api::OpenaiChat, &up.base).await?;
    let (status, body) = post(
        &format!("{gw}/v1/chat/completions"),
        json!({ "model": "mock/m", "stream": true, "messages": [{ "role": "user", "content": "x" }] }),
    )
    .await?;
    assert_ne!(
        status, 200,
        "an upstream failure before the first token came back as 200: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn text_that_only_starts_a_stop_sequence_is_released_in_order() -> Res {
    let texts = || ["ol", "é!", "ST"].map(|t| delta(json!({ "content": t })));
    let mut with_tool = texts().to_vec();
    with_tool.push(tool_chunk(0, Some("c1"), Some("f"), "{}"));
    with_tool.push(finish("tool_calls"));
    let mut plain = texts().to_vec();
    plain.push(finish("stop"));
    for (parts, kinds, reason) in [
        (with_tool, vec!["text", "tool_use"], "tool_use"),
        (plain, vec!["text"], "end_turn"),
    ] {
        let up = upstream(sse(&parts)).await?;
        let gw = gateway(Api::Anthropic, &up.base).await?;
        let (status, body) = post(
            &format!("{gw}/v1/messages"),
            json!({ "model": "mock/m", "max_tokens": 50, "stream": true, "stop_sequences": ["é!STOP"], "messages": [{ "role": "user", "content": "go" }] }),
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        assert_eq!(check_anthropic(&body)?, kinds, "{body}");
        let evs = events(&body);
        let text: String = evs
            .iter()
            .filter_map(|(_, v)| v["delta"]["text"].as_str())
            .collect();
        assert_eq!(text, "olé!ST", "{body}");
        let end = evs
            .iter()
            .find(|(e, _)| e == "message_delta")
            .map(|(_, v)| &v["delta"]);
        assert_eq!(
            end,
            Some(&json!({ "stop_reason": reason, "stop_sequence": null })),
            "{body}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn stop_match_does_not_depend_on_chunking() -> Res {
    for pieces in [vec!["xaaab tail"], vec!["x", "a", "a", "a", "b", " tail"]] {
        let mut parts: Vec<String> = pieces
            .iter()
            .map(|t| delta(json!({ "content": t })))
            .collect();
        parts.push(finish("stop"));
        let up = upstream(sse(&parts)).await?;
        let gw = gateway(Api::OpenaiChat, &up.base).await?;
        let (_, body) = post(
            &format!("{gw}/v1/chat/completions"),
            json!({ "model": "mock/m", "stop": ["b tail", "aab"], "messages": [{ "role": "user", "content": "go" }] }),
        )
        .await?;
        let v: Value = serde_json::from_str(&body)?;
        assert_eq!(
            v["choices"][0]["message"]["content"], "xa",
            "{pieces:?}: {body}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn background_and_malformed_stop_sequences_are_a_400() -> Res {
    let up = upstream(text_stream()).await?;
    let chat = format!(
        "{}/v1/chat/completions",
        gateway(Api::OpenaiChat, &up.base).await?
    );
    let anth = format!("{}/v1/messages", gateway(Api::Anthropic, &up.base).await?);
    let resp = format!(
        "{}/v1/responses",
        gateway(Api::OpenaiResponses, &up.base).await?
    );
    let messages = json!([{ "role": "user", "content": "x" }]);
    for (url, field, val, want) in [
        (&chat, "stop", json!(5), 400),
        (&chat, "stop", json!([""]), 400),
        (&anth, "stop_sequences", json!([""]), 400),
        (&resp, "background", json!(true), 400),
        (&resp, "background", json!(false), 200),
    ] {
        let mut req =
            json!({ "model": "mock/m", "max_tokens": 5, "messages": messages, "input": "x" });
        req[field] = val.clone();
        let (status, body) = post(url, req).await?;
        assert_eq!(status, want, "{field}={val}: {body}");
        assert!(want == 200 || body.contains(field), "{body}");
    }
    Ok(())
}
