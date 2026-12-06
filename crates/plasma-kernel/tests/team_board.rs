mod common;

use std::time::{Duration, Instant};

use plasma_kernel::{Kernel, NewSession};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

fn tool_results(body: &Value) -> usize {
    body["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

fn reply(body: &Value) -> String {
    if common::is_lead(body) {
        if tool_results(body) == 0 {
            return common::sse_call(
                "call_spawn",
                "agent",
                &json!({"description": "scout", "name": "scout", "prompt": "scout it", "run_in_background": true}),
            );
        }
        return common::sse_text("noted");
    }
    match tool_results(body) {
        0 => common::sse_call(
            "call_post",
            "board",
            &json!({"action": "post", "text": "found the bug in a.rs", "to": ["lead"], "channel": "bugs"}),
        ),
        1 => common::sse_call(
            "call_read",
            "board",
            &json!({"action": "read", "channel": "bugs"}),
        ),
        _ => common::sse_text("done"),
    }
}

fn mentions(body: &Value, needle: &str) -> bool {
    body["messages"].to_string().contains(needle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scout_post_to_the_lead_wakes_it_and_reads_back() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (srv, seen) = common::Server::spawn_json(|body, mut sock| async move {
        let out = reply(&body);
        let _ = common::write_sse(&mut sock, &out).await;
    })
    .await?;
    let mut cfg = common::cfg(&data, &srv.url);
    cfg.skill_load = common::no_skills;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "lead".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.prompt(&sid, "r1", "start the team").await?;
    let post = r##"<board-post n="1" from="scout" to="lead" channel="#bugs">found the bug in a.rs</board-post>"##;
    let deadline = Instant::now() + Duration::from_secs(30);
    let (woke, read_back) = loop {
        let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
        let woke = bodies
            .iter()
            .any(|b| common::is_lead(b) && mentions(b, "from=\\\"scout\\\""));
        let read_back = bodies.iter().any(|b| {
            !common::is_lead(b) && tool_results(b) == 2 && mentions(b, "found the bug in a.rs")
        });
        if (woke && read_back) || Instant::now() > deadline {
            break (woke, read_back);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let reader = k.reader().await?;
    let log = reader.aggregate_of(&sid, &[plasma_kernel::kind::BOARD_POSTED])?;
    let posts = plasma_kernel::board::posts(&log);
    drop(reader);
    k.shutdown().await;
    assert!(woke, "the lead never saw the scout's post");
    assert!(read_back, "the scout's read did not return its own post");
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(posts[0].from, "scout");
    assert_eq!(posts[0].to, vec!["lead".to_owned()]);
    assert_eq!(posts[0].channel, "bugs");
    assert_eq!(
        plasma_kernel::board::render(&posts[0]),
        post,
        "the rendered post is what the lead reads"
    );
    Ok(())
}
