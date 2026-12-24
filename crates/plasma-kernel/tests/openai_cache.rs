mod common;

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::chunk;
use plasma_kernel::{Kernel, NewSession, Signal, kind};
use plasma_provider::Wire;
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

const PREAMBLE: &str = "I'll read the files.";

fn input(body: &Value) -> &[Value] {
    body["input"].as_array().map_or(&[], Vec::as_slice)
}

fn said(body: &Value) -> Vec<&Value> {
    input(body)
        .iter()
        .filter(|i| i["role"] == "assistant")
        .collect()
}

fn cache_points(body: &Value) -> Vec<String> {
    let items = input(body);
    let output = |i: usize| {
        items
            .get(i)
            .is_some_and(|x| x["type"] == "function_call_output")
    };
    (0..items.len())
        .filter(|&i| {
            items[i]["role"] == "developer"
                || items[i]["role"] == "user"
                || (output(i) && !output(i + 1))
        })
        .map(|i| format!("{}{}", body["tools"], json!(items[..=i])))
        .collect()
}

fn cache_reads(bodies: &[Value]) -> Vec<usize> {
    let mut cache = HashSet::new();
    bodies
        .iter()
        .map(|b| {
            let mut points = cache_points(b);
            let hit = points
                .iter()
                .rev()
                .take(21)
                .find(|p| cache.contains(*p))
                .map_or(0, String::len);
            cache.extend(points.pop());
            hit
        })
        .collect()
}

fn reply(n: usize, path: &str) -> String {
    let mut out = vec![chunk(json!({
        "type": "response.output_item.done", "output_index": 0,
        "item": { "type": "reasoning", "summary": [], "encrypted_content": format!("enc-{n}") },
    }))];
    let said = match n {
        0 => Some((PREAMBLE, "commentary")),
        4 | 7 => Some(("done", "final_answer")),
        _ => None,
    };
    if let Some((text, phase)) = said {
        out.push(chunk(json!({
            "type": "response.output_text.delta", "output_index": 1, "delta": text,
        })));
        out.push(chunk(json!({
            "type": "response.output_item.done", "output_index": 1,
            "item": { "type": "message", "role": "assistant", "phase": phase },
        })));
    }
    if !matches!(n, 4 | 7) {
        out.push(chunk(json!({
            "type": "response.output_item.done", "output_index": 2,
            "item": {
                "type": "function_call", "call_id": format!("call_{n}"), "name": "read",
                "arguments": json!({ "path": path }).to_string(),
            },
        })));
    }
    out.push(chunk(json!({
        "type": "response.completed",
        "response": { "usage": { "input_tokens": 10, "output_tokens": 5 } },
    })));
    out.concat()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_loop_reads_the_cache_on_gpt_6() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    for n in 0..8 {
        std::fs::write(work.join(format!("a{n}.txt")), "hello world\n".repeat(300))?;
    }
    let hits = AtomicUsize::new(0);
    let dir = work.clone();
    let (srv, seen) = common::Server::spawn_json(move |_, mut sock| {
        let n = hits.fetch_add(1, Ordering::SeqCst);
        let out = reply(n, &dir.join(format!("a{n}.txt")).display().to_string());
        async move {
            let _ = common::write_sse(&mut sock, &out).await;
        }
    })
    .await?;
    let mut cfg = common::cfg(&data, &srv.url);
    cfg.model = Some("fake/gpt-6.2-sol".into());
    cfg.providers[0].wire = Wire::OpenaiResponses;
    cfg.providers[0].models[0].id = "gpt-6.2-sol".into();
    cfg.skill_load = common::no_skills;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "t".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    for (rid, text) in [("r1", "read the files"), ("r2", "now the rest")] {
        k.prompt(&sid, rid, text).await?;
        tokio::time::timeout(Duration::from_secs(20), async {
            while !matches!(rx.recv().await?, Signal::Durable(e) if e.kind == kind::TURN_FINISHED) {
            }
            Ok::<_, tokio::sync::broadcast::error::RecvError>(())
        })
        .await??;
    }
    k.shutdown().await;

    let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(bodies.len(), 8);
    for body in &bodies {
        assert!(body.get("instructions").is_none(), "{body}");
        assert_eq!(input(body)[0]["role"], "developer", "{body}");
        assert!(
            input(body)[0]["content"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{body}"
        );
    }
    for (i, pair) in bodies.windows(2).enumerate() {
        assert!(
            input(&pair[1]).starts_with(input(&pair[0])),
            "request {} rewrites request {i}",
            i + 1
        );
    }
    let reads = cache_reads(&bodies);
    assert!(reads[1..].iter().all(|n| *n > 0), "{reads:?}");

    let preamble = json!({ "role": "assistant", "content": PREAMBLE, "phase": "commentary" });
    let answer = json!({ "role": "assistant", "content": "done", "phase": "final_answer" });
    assert_eq!(said(&bodies[1]), [&preamble]);
    assert_eq!(said(&bodies[7]), [&preamble, &answer]);
    Ok(())
}
