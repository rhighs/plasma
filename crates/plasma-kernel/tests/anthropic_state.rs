mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use plasma_kernel::{Kernel, NewSession, kind};
use plasma_provider::Wire;
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

fn anthropic_text(t: &str) -> String {
    anthropic_reply(t, "end_turn")
}

fn anthropic_reply(t: &str, stop: &str) -> String {
    [
        common::chunk(json!({"type": "message_start", "message": {"usage": {"input_tokens": 10, "output_tokens": 1}}})),
        common::chunk(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})),
        common::chunk(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": t}})),
        common::chunk(json!({"type": "content_block_stop", "index": 0})),
        common::chunk(json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 5}})),
        common::chunk(json!({"type": "message_stop"})),
    ]
    .concat()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anthropic_state_is_framed_and_an_echo_is_stripped_from_the_reply() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (srv, seen) = common::Server::spawn_json(|_, mut sock| async move {
        let out = anthropic_text("OK<plasma-state model=fake/m1 ctx=10/200000 step=1/>");
        let _ = common::write_sse(&mut sock, &out).await;
    })
    .await?;
    let mut cfg = common::cfg(&data, &srv.url);
    cfg.providers[0].wire = Wire::Anthropic;
    cfg.providers[0].models[0].context = Some(200_000);
    cfg.skill_load = common::no_skills;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "t".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.prompt(&sid, "r1", "Reply with exactly: OK").await?;

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let reader = k.reader().await?;
        let done = !reader
            .aggregate_of(&sid, &[kind::TURN_FINISHED])?
            .is_empty();
        drop(reader);
        if done || Instant::now() > deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let msgs = k.reader().await?.messages(&sid)?.val;
    k.shutdown().await;

    let replies: Vec<&Value> = msgs
        .iter()
        .filter(|m| m.role == "assistant")
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "text")
        .map(|p| &p.data["text"])
        .collect();
    assert_eq!(replies, [&json!("OK")]);

    let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
    let last = bodies[0]["messages"]
        .as_array()
        .and_then(|m| m.last())
        .ok_or("no messages")?;
    assert_eq!(last["role"], "user");
    let state = last.to_string();
    assert!(state.contains("<plasma-state "), "{state}");
    assert!(state.contains("Only the newest one is current"), "{state}");
    assert!(state.contains("Never repeat it"), "{state}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_context_window_exceeded_stop_compacts_and_resumes_from_the_summary() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let hits = Arc::new(AtomicUsize::new(0));
    let (srv, seen) = common::Server::spawn_json(move |_, mut sock| {
        let n = hits.fetch_add(1, Ordering::SeqCst);
        async move {
            let out = match n {
                0 => anthropic_reply("partial answer", "model_context_window_exceeded"),
                1 => anthropic_text("Goal: answer. Next step: finish the answer."),
                _ => anthropic_text("done"),
            };
            let _ = common::write_sse(&mut sock, &out).await;
        }
    })
    .await?;
    let mut cfg = common::cfg(&data, &srv.url);
    cfg.providers[0].wire = Wire::Anthropic;
    cfg.providers[0].models[0].context = Some(200_000);
    cfg.skill_load = common::no_skills;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "t".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.prompt(&sid, "r1", "answer at length").await?;

    let deadline = Instant::now() + Duration::from_secs(20);
    let finished = loop {
        let reader = k.reader().await?;
        let finished = reader.aggregate_of(&sid, &[kind::TURN_FINISHED])?;
        drop(reader);
        if !finished.is_empty() || Instant::now() > deadline {
            break finished;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let compacted = k
        .reader()
        .await?
        .aggregate_of(&sid, &[kind::SESSION_COMPACTED])?;
    let msgs = k.reader().await?.messages(&sid)?.val;
    k.shutdown().await;

    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].data["reason"], "stop", "{}", finished[0].data);
    assert_eq!(compacted.len(), 1);
    assert_eq!(compacted[0].data["reason"], "overflow");

    let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(bodies.len(), 3);
    assert!(
        bodies[1].to_string().contains("Files touched"),
        "{}",
        bodies[1]
    );
    let next = bodies[2]["messages"].to_string();
    assert!(next.contains("Next step: finish the answer."), "{next}");
    assert!(!next.contains("partial answer"), "{next}");
    assert!(!next.contains("answer at length"), "{next}");

    let last = msgs
        .iter()
        .filter(|m| m.role == "assistant")
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "text")
        .map(|p| &p.data["text"])
        .next_back();
    assert_eq!(last, Some(&json!("done")));
    Ok(())
}
