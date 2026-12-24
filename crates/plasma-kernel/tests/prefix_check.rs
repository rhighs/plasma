mod common;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use plasma_kernel::{Kernel, NewSession, Signal, kind};
use plasma_provider::Wire;
use serde_json::{Value, json};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const FILE: &str = "note.txt";

fn uncached(v: &Value) -> Value {
    match v {
        Value::Object(m) => m
            .iter()
            .filter(|(k, _)| k.as_str() != "cache_control")
            .map(|(k, v)| (k.clone(), uncached(v)))
            .collect(),
        Value::Array(a) => a.iter().map(uncached).collect(),
        v => v.clone(),
    }
}

fn messages(body: &Value) -> Vec<Value> {
    ["messages", "input"]
        .iter()
        .find_map(|k| body[k].as_array())
        .into_iter()
        .flatten()
        .map(uncached)
        .collect()
}

fn states(body: &Value) -> usize {
    body.to_string().matches("<plasma-state ").count()
}

fn signature(body: &Value, before: usize) -> String {
    let blocks: Vec<Value> = messages(body)[..before]
        .iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|b| b["type"] != "thinking")
        .cloned()
        .collect();
    let bound = json!([uncached(&body["system"]), uncached(&body["tools"]), blocks]);
    let mut hash = DefaultHasher::new();
    bound.to_string().hash(&mut hash);
    hash.finish().to_string()
}

fn stale_thinking(body: &Value) -> Option<String> {
    messages(body).iter().enumerate().find_map(|(i, m)| {
        m["content"]
            .as_array()?
            .iter()
            .any(|b| b["type"] == "thinking" && b["signature"] != signature(body, i))
            .then(|| format!("messages.{i}: Invalid `signature` in `thinking` block"))
    })
}

fn frames(wire: Wire, body: &Value, n: usize, input: u64, read: bool) -> Vec<Value> {
    let id = format!("call_{n}");
    let args = json!({ "path": FILE }).to_string();
    match wire {
        Wire::Anthropic => {
            let (block, delta, stop) = if read {
                (
                    json!({"type": "tool_use", "id": id, "name": "read", "input": {}}),
                    json!({"type": "input_json_delta", "partial_json": args}),
                    "tool_use",
                )
            } else {
                (
                    json!({"type": "text", "text": ""}),
                    json!({"type": "text_delta", "text": "done"}),
                    "end_turn",
                )
            };
            let sig = signature(body, messages(body).len());
            vec![
                json!({"type": "message_start", "message": {"usage": {"input_tokens": input, "output_tokens": 1}}}),
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "hm"}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": sig}}),
                json!({"type": "content_block_stop", "index": 0}),
                json!({"type": "content_block_start", "index": 1, "content_block": block}),
                json!({"type": "content_block_delta", "index": 1, "delta": delta}),
                json!({"type": "content_block_stop", "index": 1}),
                json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 5}}),
                json!({"type": "message_stop"}),
            ]
        }
        Wire::OpenaiResponses => {
            let item = if read {
                json!({"type": "response.output_item.done", "output_index": 1, "item": {"type": "function_call", "call_id": id, "name": "read", "arguments": args}})
            } else {
                json!({"type": "response.output_text.delta", "delta": "done"})
            };
            vec![
                json!({"type": "response.reasoning_summary_text.delta", "delta": "hm"}),
                json!({"type": "response.output_item.done", "item": {"type": "reasoning", "encrypted_content": format!("enc-{n}")}}),
                item,
                json!({"type": "response.completed", "response": {"usage": {"input_tokens": input, "output_tokens": 5}}}),
            ]
        }
        _ => {
            let (delta, finish) = if read {
                (
                    json!({"tool_calls": [{"index": 0, "id": id, "type": "function", "function": {"name": "read", "arguments": args}}]}),
                    "tool_calls",
                )
            } else {
                (json!({"content": "done"}), "stop")
            };
            vec![
                json!({"choices": [{"index": 0, "delta": {"reasoning_content": "hm"}}]}),
                json!({"choices": [{"index": 0, "delta": delta}]}),
                json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]}),
                json!({"choices": [], "usage": {"prompt_tokens": input, "completion_tokens": 5}}),
            ]
        }
    }
}

async fn finish_turn(k: &Kernel, sid: &str, rid: &str) -> Res<()> {
    let mut rx = k.subscribe();
    k.prompt(sid, rid, "read the note").await?;
    let reason = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Signal::Durable(e) = rx.recv().await?
                && e.aggregate_id == sid
                && e.kind == kind::TURN_FINISHED
            {
                return Ok::<_, tokio::sync::broadcast::error::RecvError>(e.data);
            }
        }
    })
    .await??;
    assert_eq!(reason["reason"], "stop", "{reason}");
    Ok(())
}

async fn requests(wire: Wire, model: &str, turns: &[&'static [u64]]) -> Res<Vec<Value>> {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    std::fs::write(work.join(FILE), "hello")?;
    let steps: Vec<(u64, bool)> = turns
        .iter()
        .flat_map(|t| t.iter().enumerate().map(|(i, n)| (*n, i + 1 < t.len())))
        .collect();
    let hits = AtomicUsize::new(0);
    let (srv, seen) = common::Server::spawn_json(move |body, mut sock| {
        let n = hits.fetch_add(1, Ordering::SeqCst);
        let step = steps.get(n).copied();
        async move {
            if let Some(e) = stale_thinking(&body) {
                let err = json!({"type": "error", "error": {"type": "invalid_request_error", "message": e}});
                let _ = common::write_http_error(&mut sock, 400, 0, &err.to_string()).await;
                return;
            }
            let Some((input, read)) = step else { return };
            let out: String = frames(wire, &body, n, input, read)
                .into_iter()
                .map(common::chunk)
                .collect();
            let _ = common::write_sse(&mut sock, &out).await;
        }
    })
    .await?;
    let mut sid = String::new();
    for i in 0..turns.len() {
        let mut cfg = common::cfg(&data, &srv.url);
        cfg.model = Some(format!("fake/{model}"));
        cfg.providers[0].wire = wire;
        cfg.providers[0].models[0].id = model.into();
        cfg.providers[0].models[0].context = Some(200_000);
        cfg.skill_load = common::no_skills;
        let k = Kernel::open(&data, cfg)?;
        if i == 0 {
            sid = k
                .create(NewSession {
                    title: "t".into(),
                    directory: work.display().to_string(),
                    ..NewSession::default()
                })
                .await?;
        }
        let done = finish_turn(&k, &sid, &format!("r{i}")).await;
        k.shutdown().await;
        done?;
    }
    let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
    Ok(bodies)
}

fn assert_append_only(bodies: &[Value]) {
    for (n, pair) in bodies.windows(2).enumerate() {
        let (prev, cur) = (messages(&pair[0]), messages(&pair[1]));
        assert!(
            cur.len() > prev.len() && cur.starts_with(&prev),
            "request {} changed an earlier message:\n{prev:#?}\n{cur:#?}",
            n + 2
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_loop_passes_the_prefix_check() -> Res<()> {
    let bodies = requests(
        Wire::Anthropic,
        "claude-opus-5-6",
        &[&[10, 20, 30, 40], &[50, 60]],
    )
    .await?;
    assert_eq!(bodies.len(), 6);
    assert_append_only(&bodies);
    assert_eq!(
        bodies.iter().map(states).collect::<Vec<_>>(),
        [1, 1, 1, 1, 2, 2]
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_state_in_a_turn_keeps_every_earlier_message() -> Res<()> {
    for (wire, model) in [
        (Wire::Anthropic, "claude-opus-5-6"),
        (Wire::OpenaiChat, "m1"),
        (Wire::OpenaiResponses, "m1"),
    ] {
        let bodies = requests(wire, model, &[&[30_000, 31_000, 60_000, 61_000]]).await?;
        assert_eq!(bodies.len(), 4, "{wire:?}");
        assert_append_only(&bodies);
        assert_eq!(
            bodies.iter().map(states).collect::<Vec<_>>(),
            [1, 2, 2, 3],
            "{wire:?}"
        );
    }
    Ok(())
}
