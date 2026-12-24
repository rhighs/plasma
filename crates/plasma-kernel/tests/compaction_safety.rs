#![allow(
    clippy::unwrap_used,
    reason = "integration test helpers panic directly on setup failure"
)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::{Admission, Buffer, Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Provider, Wire};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::sync::broadcast;

type Test = Result<(), Box<dyn std::error::Error>>;
type Bodies = common::Seen;

fn response(delta: Value, finish: Option<&str>, input: u64) -> String {
    let frames = [
        json!({"choices":[{"index":0,"delta":delta}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":finish}]}),
        json!({"choices":[],"usage":{"prompt_tokens":input,"completion_tokens":50000,"completion_tokens_details":{"reasoning_tokens":49000},"prompt_tokens_details":{"cached_tokens":input / 2}}}),
    ];
    let mut out: String = frames.into_iter().map(common::chunk).collect();
    if finish.is_some() {
        out.push_str("data: [DONE]\n\n");
    }
    out
}

fn text(text: &str, finish: Option<&str>) -> String {
    response(json!({"content":text}), finish, 10)
}

fn read(input: u64, padding: usize, calls: usize) -> String {
    let calls: Vec<_> = (0..calls).map(|i| json!({
        "index":i,"id":format!("call_{i}"),"type":"function",
        "function":{"name":"read","arguments":json!({"path":format!("{i}.txt")}).to_string()}
    })).collect();
    response(
        json!({"content":"x".repeat(padding),"tool_calls":calls}),
        Some("tool_calls"),
        input,
    )
}

async fn serve(scripts: Vec<String>) -> Result<(String, Bodies), std::io::Error> {
    serve_gated(scripts, None).await
}

async fn serve_gated(
    scripts: Vec<String>,
    summary: Option<Arc<tokio::sync::Notify>>,
) -> Result<(String, Bodies), std::io::Error> {
    let (listener, _, url) = common::Server::bind().await?;
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    tokio::spawn(async move {
        for (index, script) in scripts.into_iter().enumerate() {
            let (mut socket, _) = listener.accept().await.unwrap();
            let body = common::read_json(&mut socket).await.unwrap();
            seen.lock().unwrap().push(body);
            if index == 1
                && let Some(summary) = &summary
            {
                summary.notify_one();
                let mut closed = [0];
                let _ =
                    tokio::time::timeout(Duration::from_secs(5), socket.read(&mut closed)).await;
                continue;
            }
            common::write_sse(&mut socket, &script).await.unwrap();
        }
    });
    Ok((url, bodies))
}

async fn finished(rx: &mut broadcast::Receiver<Signal>) -> Test {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Signal::Durable(e) = rx.recv().await?
                && e.kind == kind::TURN_FINISHED
            {
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
        }
    })
    .await??;
    Ok(())
}

async fn open(
    tmp: &tempfile::TempDir,
    url: &str,
) -> Result<(Kernel, String), Box<dyn std::error::Error>> {
    open_with(tmp, common::provider("local", url, "m")).await
}

async fn open_with(
    tmp: &tempfile::TempDir,
    provider: Provider,
) -> Result<(Kernel, String), Box<dyn std::error::Error>> {
    let model = format!("{}/{}", provider.name, provider.models[0].id);
    let mut cfg = Config::new(vec![provider], tmp.path().join("cred"));
    cfg.model = Some(model);
    let kernel = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = kernel
        .create(NewSession {
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    Ok((kernel, sid))
}

#[tokio::test]
async fn interrupted_summary_leaves_steering_for_the_next_turn() -> Test {
    let tmp = tempfile::tempdir()?;
    std::fs::write(tmp.path().join("0.txt"), "source history marker")?;
    let summary = Arc::new(tokio::sync::Notify::new());
    let (url, bodies) = serve_gated(
        vec![
            read(190_000, 0, 1),
            String::new(),
            text("steering delivered", Some("stop")),
        ],
        Some(Arc::clone(&summary)),
    )
    .await?;
    let (k, sid) = open(&tmp, &url).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "first", "read the file").await?;
    tokio::time::timeout(Duration::from_secs(5), summary.notified()).await?;
    assert!(
        bodies.lock().unwrap()[1]["messages"]
            .to_string()
            .contains("Summarize")
    );
    k.prompt_files(&sid, "steer", "keep this queued", vec![], true)
        .await?;
    assert_eq!(
        k.input(&sid, "steer").await?.ok_or("missing receipt")?["admission"],
        "steering"
    );
    assert!(k.interrupt(&sid));
    finished(&mut rx).await?;
    finished(&mut rx).await?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while k.running(&sid) {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    let receipt = k.input(&sid, "steer").await?.ok_or("missing receipt")?;
    assert_eq!(receipt["state"], "consumed");
    assert_eq!(receipt["actualDelivery"], "nextTurn");
    let first = k
        .input(&sid, "first")
        .await?
        .ok_or("missing first receipt")?;
    assert_ne!(receipt["turnID"], first["turnID"]);
    {
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 3);
        assert!(
            !bodies[1]["messages"]
                .to_string()
                .contains("keep this queued")
        );
        let sent: usize = bodies
            .iter()
            .map(|b| {
                b["messages"]
                    .to_string()
                    .matches("keep this queued")
                    .count()
            })
            .sum();
        assert_eq!(sent, 1, "the steering text reaches the provider once");
        assert_eq!(
            bodies[2]["messages"]
                .to_string()
                .matches("keep this queued")
                .count(),
            1
        );
    }
    assert_eq!(
        k.prompt_files(&sid, "steer", "keep this queued", vec![], true)
            .await?,
        Admission::Duplicate,
        "a resend of the consumed steering is not admitted again"
    );
    assert!(!k.running(&sid));
    assert_eq!(bodies.lock().unwrap().len(), 3);
    let msgs = k.reader().await?.messages(&sid)?.val;
    let stored = msgs
        .iter()
        .filter(|m| m.role == "user")
        .flat_map(|m| &m.parts)
        .filter(|p| p.data["text"] == "keep this queued")
        .count();
    assert_eq!(stored, 1, "the steering is stored once");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn unsuccessful_summary_keeps_history_for_manual_and_automatic_compaction() -> Test {
    for automatic in [false, true] {
        for finish in [Some("length"), Some("tool_calls"), Some("content_filter")] {
            let tmp = tempfile::tempdir()?;
            std::fs::write(tmp.path().join("0.txt"), "source history marker")?;
            let first = if automatic {
                read(170_000, 0, 1)
            } else {
                text("original answer", Some("stop"))
            };
            let (url, bodies) = serve(vec![
                first,
                text("incomplete summary", finish),
                text("continued", Some("stop")),
            ])
            .await?;
            let (k, sid) = open(&tmp, &url).await?;
            let mut rx = k.subscribe();
            k.prompt(&sid, "p1", "original request").await?;
            finished(&mut rx).await?;
            if !automatic {
                k.compact(&sid).await?;
                finished(&mut rx).await?;
                k.prompt(&sid, "p2", "continue").await?;
                finished(&mut rx).await?;
            }
            let events = k.reader().await?.aggregate(&sid)?;
            assert!(
                !events.iter().any(|e| e.kind == kind::SESSION_COMPACTED),
                "{finish:?}"
            );
            assert!(events.iter().any(|e| e.kind == kind::STEP_FAILED
                && e.data["compaction"] == true
                && e.data["error"].as_str().is_some_and(|s| !s.is_empty())));
            let turn_ends: Vec<_> = events
                .iter()
                .filter(|e| e.kind == kind::TURN_FINISHED)
                .collect();
            if !automatic {
                assert_eq!(
                    turn_ends[1].data["reason"], "failed",
                    "manual compaction failure must surface as failed turn: {finish:?}"
                );
                assert!(
                    turn_ends[1].data["error"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                );
            } else {
                assert_eq!(
                    turn_ends[0].data["reason"], "stop",
                    "auto compaction failure must remain non-fatal: {finish:?}"
                );
            }
            {
                let bodies = bodies.lock().unwrap();
                assert_eq!(bodies.len(), 3);
                let next = bodies[2]["messages"].to_string();
                assert!(next.contains("original request"));
                assert!(next.contains(if automatic {
                    "source history marker"
                } else {
                    "original answer"
                }));
                assert!(!next.contains("incomplete summary"));
            }
            k.shutdown().await;
        }
    }
    Ok(())
}

#[tokio::test]
async fn retained_response_and_tool_results_trigger_compaction_without_double_counting_usage()
-> Test {
    for (input, padding, file_size, calls, compact) in [
        (166_000, 0, 12_000, 1, true),
        (166_000, 0, 2_000, 2, true),
        (166_000, 0, 2_000, 1, false),
        (166_000, 8_000, 10, 1, true),
        (166_000, 0, 10, 1, false),
        (100_000, 0, 10, 1, false),
    ] {
        let tmp = tempfile::tempdir()?;
        for i in 0..calls {
            std::fs::write(
                tmp.path().join(format!("{i}.txt")),
                format!("{}\n", "a".repeat(99)).repeat(file_size / 100 + 1),
            )?;
        }
        let mut scripts = vec![read(input, padding, calls)];
        if compact {
            scripts.push(text("complete summary", Some("stop")));
        }
        scripts.push(text("done", Some("stop")));
        let (url, bodies) = serve(scripts).await?;
        let (k, sid) = open(&tmp, &url).await?;
        let mut rx = k.subscribe();
        k.prompt(&sid, "p1", "read the file").await?;
        finished(&mut rx).await?;
        let events = k.reader().await?.aggregate(&sid)?;
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == kind::SESSION_COMPACTED)
                .count(),
            usize::from(compact),
            "input={input}, padding={padding}"
        );
        {
            let bodies = bodies.lock().unwrap();
            assert_eq!(bodies.len(), if compact { 3 } else { 2 });
            if compact {
                assert!(bodies[1]["messages"].to_string().contains("Files touched"));
                let next = bodies[2]["messages"].to_string();
                assert!(next.contains("complete summary"));
                assert!(!next.contains("call_1"));
                assert_eq!(bodies[0]["tools"], bodies[1]["tools"]);
            }
        }
        k.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn a_read_after_a_summary_does_not_point_at_a_read_the_summary_replaced() -> Test {
    let tmp = tempfile::tempdir()?;
    std::fs::write(tmp.path().join("0.txt"), "source history marker")?;
    let (url, _) = serve(vec![
        read(190_000, 0, 1),
        text("complete summary", Some("stop")),
        read(10, 0, 1),
        text("done", Some("stop")),
    ])
    .await?;
    let (k, sid) = open(&tmp, &url).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "read the file twice").await?;
    finished(&mut rx).await?;
    let msgs = k.reader().await?.messages(&sid)?.val;
    assert!(msgs.iter().any(|m| m.role == "compaction"));
    let outs: Vec<&str> = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.kind == "tool")
        .map(|p| p.data["output"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(outs.len(), 2);
    assert!(outs[0].contains("source history marker"), "{outs:?}");
    assert_eq!(outs[1], outs[0]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn compaction_fires_at_the_configured_fill_and_not_before() -> Test {
    for (at, compact) in [
        (None, false),
        (Some("95%"), false),
        (Some("70%"), false),
        (Some("50%"), true),
    ] {
        let tmp = tempfile::tempdir()?;
        std::fs::write(tmp.path().join("0.txt"), "a\n")?;
        let mut scripts = vec![read(120_000, 0, 1)];
        if compact {
            scripts.push(text("complete summary", Some("stop")));
        }
        scripts.push(text("done", Some("stop")));
        let (url, _) = serve(scripts).await?;
        let (k, sid) = open(&tmp, &url).await?;
        if let Some(at) = at {
            k.set_compaction_buffer(Buffer::at(at)?);
        }
        let mut rx = k.subscribe();
        k.prompt(&sid, "p1", "read the file").await?;
        finished(&mut rx).await?;
        let n = k
            .reader()
            .await?
            .aggregate(&sid)?
            .iter()
            .filter(|e| e.kind == kind::SESSION_COMPACTED)
            .count();
        assert_eq!(n, usize::from(compact), "at={at:?}");
        k.shutdown().await;
    }
    Ok(())
}

fn responses(frames: Vec<Value>, input: u64) -> String {
    let done = json!({"type":"response.completed","response":{"id":"r","status":"completed","usage":{"input_tokens":input,"output_tokens":5}}});
    frames
        .into_iter()
        .chain([done])
        .map(common::chunk)
        .collect()
}

fn delta(text: &str) -> Vec<Value> {
    vec![json!({"type":"response.output_text.delta","output_index":0,"delta":text})]
}

#[tokio::test]
async fn compacts_before_the_input_limit() -> Test {
    let tmp = tempfile::tempdir()?;
    std::fs::write(tmp.path().join("0.txt"), "hello")?;
    let call = json!({"type":"function_call","call_id":"call_0","name":"read","arguments":json!({"path":"0.txt"}).to_string()});
    let (url, bodies) = serve(vec![
        responses(
            vec![
                json!({"type":"response.output_item.added","output_index":0,"item":call}),
                json!({"type":"response.output_item.done","output_index":0,"item":call}),
            ],
            271_000,
        ),
        responses(delta("complete summary"), 900),
        responses(delta("done"), 900),
    ])
    .await?;
    let provider = Provider {
        wire: Wire::OpenaiResponses,
        ..common::provider("local", &url, "gpt-5.4-mini")
    };
    let (k, sid) = open_with(&tmp, provider).await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "read the file").await?;
    finished(&mut rx).await?;
    let events = k.reader().await?.aggregate(&sid)?;
    let reasons: Vec<_> = events
        .iter()
        .filter(|e| e.kind == kind::SESSION_COMPACTED)
        .map(|e| &e.data["reason"])
        .collect();
    assert_eq!(reasons, ["auto"]);
    assert!(!events.iter().any(|e| e.kind == kind::STEP_FAILED));
    {
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 3);
        assert!(bodies[1]["input"].to_string().contains("Files touched"));
        assert!(bodies[2]["input"].to_string().contains("complete summary"));
    }
    k.shutdown().await;
    Ok(())
}

#[test]
fn at_accepts_50_to_95_percent_only() {
    assert_eq!(Buffer::at("80%").ok(), Some(Buffer::At(80)));
    assert_eq!(Buffer::at(" 50 % ").ok(), Some(Buffer::At(50)));
    assert_eq!(Buffer::at("95%").ok(), Some(Buffer::At(95)));
    for bad in ["40%", "49%", "96%", "100%", "80", "0.8", "", "%"] {
        assert!(Buffer::at(bad).is_err(), "{bad}");
    }
    assert_eq!(Buffer::At(80).tokens(200_000), 40_000);
}
