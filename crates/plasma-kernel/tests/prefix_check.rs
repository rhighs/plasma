mod common;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::Wire;
use serde_json::{Value, json};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const FILE: &str = "note.txt";
const CLAUDE: &str = "claude-opus-5-6";
const TOO_LONG: u64 = u64::MAX;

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

fn is_summary(body: &Value) -> bool {
    body.to_string().contains("Summarize this session so far")
}

fn states(body: &Value) -> usize {
    body.to_string().matches("<plasma-state ").count()
}

fn thinking(msgs: &[Value]) -> Vec<Value> {
    msgs.iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|b| b["type"] == "thinking")
        .map(|b| b["signature"].clone())
        .collect()
}

fn rejected(bodies: &[Value]) -> usize {
    bodies
        .iter()
        .filter(|b| stale_thinking(b).is_some())
        .count()
}

fn signature(body: &Value, before: usize) -> String {
    let blocks: Vec<Value> = messages(body)[..before]
        .iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|b| b["type"] != "thinking")
        .cloned()
        .collect();
    let bound = json!([uncached(&body["system"]), uncached(&body["tools"]), blocks]);
    let prev = thinking(&messages(body)[..before]).pop();
    format!("{}/{}", digest(&bound), digest(&json!(prev)))
}

fn digest(v: &Value) -> u64 {
    let mut hash = DefaultHasher::new();
    v.to_string().hash(&mut hash);
    hash.finish()
}

fn same_binding(sent: &Value, want: &str, first: bool) -> bool {
    let sent = sent.as_str().unwrap_or_default();
    sent == want || first && sent.split('/').next() == want.split('/').next()
}

fn stale_thinking(body: &Value) -> Option<String> {
    let msgs = messages(body);
    msgs.iter().enumerate().find_map(|(i, m)| {
        let first = thinking(&msgs[..i]).is_empty();
        thinking(std::slice::from_ref(m))
            .iter()
            .any(|sent| !same_binding(sent, &signature(body, i), first))
            .then(|| format!("messages.{i}.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation."))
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
    requests_with(wire, model, turns, |_, _, _| Ok(())).await
}

async fn requests_with(
    wire: Wire,
    model: &str,
    turns: &[&'static [u64]],
    before: fn(usize, &Path, &mut Config) -> std::io::Result<()>,
) -> Res<Vec<Value>> {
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
        let stale = stale_thinking(&body);
        let n = if stale.is_some() {
            usize::MAX
        } else {
            hits.fetch_add(1, Ordering::SeqCst)
        };
        let step = steps.get(n).copied();
        async move {
            let too_long = step.is_some_and(|(input, _)| input == TOO_LONG);
            if let Some(e) = stale.or(too_long.then(|| "prompt is too long".to_owned())) {
                let err = json!({"type": "error", "error": {"type": "invalid_request_error", "message": e}});
                let _ = common::write_http_error(&mut sock, 400, 0, &err.to_string()).await;
                return;
            }
            let Some((input, read)) = step else { return };
            let read = read && !is_summary(&body);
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
        before(i, &work, &mut cfg)?;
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
    let bodies = requests(Wire::Anthropic, CLAUDE, &[&[10, 20, 30, 40], &[50, 60]]).await?;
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
        (Wire::Anthropic, CLAUDE),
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

fn thoughts(bodies: &[Value]) -> Vec<usize> {
    bodies
        .iter()
        .map(|b| thinking(&messages(b)).len())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn thinking_goes_back_only_under_the_instructions_it_was_written_for() -> Res<()> {
    let bodies = requests_with(
        Wire::Anthropic,
        CLAUDE,
        &[&[10, 20], &[30, 40], &[50], &[60]],
        |turn, work, _| std::fs::write(work.join("AGENTS.md"), format!("Rule {}.", turn % 2)),
    )
    .await?;
    assert_eq!(rejected(&bodies), 0);
    assert_eq!(thoughts(&bodies), [0, 1, 0, 1, 2, 2]);
    assert!(bodies[2]["system"].to_string().contains("Rule 1."));
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejected_thinking_is_dropped_once_and_stays_out() -> Res<()> {
    let bodies = requests_with(
        Wire::Anthropic,
        "gateway-alias",
        &[&[10, 20], &[30, 40], &[50]],
        |turn, work, _| std::fs::write(work.join("AGENTS.md"), format!("Rule {}.", turn.min(1))),
    )
    .await?;
    assert_eq!(rejected(&bodies), 1);
    assert_eq!(thoughts(&bodies), [0, 1, 2, 0, 1, 2]);
    let last = bodies[5]["messages"].to_string();
    assert_eq!(
        last.matches("rejected the earlier thinking").count(),
        1,
        "{last}"
    );
    Ok(())
}

fn tomorrow() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from((now + Duration::from_secs(86_400)).as_millis()).unwrap_or(i64::MAX)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_day_is_one_appended_message_and_keeps_thinking() -> Res<()> {
    let bodies = requests_with(
        Wire::Anthropic,
        CLAUDE,
        &[&[10, 20], &[30, 40], &[50]],
        |turn, _, cfg| {
            if turn > 0 {
                cfg.clock = tomorrow;
            }
            Ok(())
        },
    )
    .await?;
    assert_eq!(rejected(&bodies), 0);
    assert_append_only(&bodies);
    assert!(bodies.iter().all(|b| b["system"] == bodies[0]["system"]));
    assert_eq!(
        bodies
            .iter()
            .map(|b| b.to_string().matches("Today's date is now").count())
            .collect::<Vec<_>>(),
        [0, 0, 1, 1, 1]
    );
    assert_eq!(thoughts(&bodies), [0, 1, 2, 3, 4]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_date_is_stated_again_after_a_compaction_in_the_turn() -> Res<()> {
    let bodies = requests_with(
        Wire::Anthropic,
        CLAUDE,
        &[&[10, 190_000, 20, 30]],
        |_, _, cfg| {
            cfg.clock = tomorrow;
            Ok(())
        },
    )
    .await?;
    assert_eq!(
        bodies.iter().map(is_summary).collect::<Vec<_>>(),
        [false, false, true, false]
    );
    let next = bodies[3]["messages"].to_string();
    assert_eq!(next.matches("Today's date is now").count(), 1, "{next}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_overflow_summary_sends_no_thinking() -> Res<()> {
    let bodies = requests(
        Wire::Anthropic,
        CLAUDE,
        &[&[
            10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
            TOO_LONG, 10, 10,
        ]],
    )
    .await?;
    assert_eq!(rejected(&bodies), 0);
    assert_eq!(bodies.len(), 25);
    let summary = &bodies[23];
    assert!(is_summary(summary));
    assert!(summary.to_string().contains("[output cleared: read"));
    assert_eq!(thoughts(&bodies[22..]), [22, 0, 0]);
    Ok(())
}
