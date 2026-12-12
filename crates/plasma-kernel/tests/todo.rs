mod common;

use std::time::{Duration, Instant};

use plasma_kernel::todo::{TodoStatus, items};
use plasma_kernel::{Kernel, NewSession, kind};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

fn tool_results(body: &Value) -> usize {
    body["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

fn reply(body: &Value) -> String {
    if common::is_lead(body) {
        return match tool_results(body) {
            0 => common::sse_calls(&[(
                "call_plan",
                "todo",
                json!({
                    "steps": [
                        { "title": "Audit API routes", "status": "in_progress" },
                        { "title": "Audit TUI layout", "status": "in_progress" },
                        { "title": "Ship release", "status": "pending", "owner": "lead" }
                    ]
                }),
            )]),
            1 => common::sse_calls(&[
                (
                    "call_api",
                    "agent",
                    json!({"description": "api", "name": "api-scout", "prompt": "step 1"}),
                ),
                (
                    "call_tui",
                    "agent",
                    json!({"description": "tui", "name": "tui-scout", "prompt": "step 2"}),
                ),
            ]),
            3 => common::sse_calls(&[(
                "call_ship",
                "todo",
                json!({ "step": "3", "status": "done" }),
            )]),
            _ => common::sse_text("all done"),
        };
    }
    let msg = body["messages"].to_string();
    let step = if msg.contains("step 1") { "1" } else { "2" };
    match tool_results(body) {
        0 => common::sse_calls(&[(
            "call_done",
            "todo",
            json!({ "step": step, "status": "done" }),
        )]),
        _ => common::sse_text("slice complete"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_teammates_update_shared_todo_list_without_lost_writes() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (srv, _seen) = common::Server::spawn_json(|body, mut sock| async move {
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
    k.prompt(&sid, "r1", "coordinate the team").await?;

    let deadline = Instant::now() + Duration::from_secs(20);
    let list = loop {
        let reader = k.reader().await?;
        let log = reader.aggregate_of(&sid, &[kind::TODO_UPDATED])?;
        let cur = items(&log);
        drop(reader);
        if (cur.len() == 3 && cur.iter().all(|i| i.status == TodoStatus::Done))
            || Instant::now() > deadline
        {
            break cur;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    k.shutdown().await;

    assert_eq!(list.len(), 3, "{list:?}");
    assert_eq!(list[0].title, "Audit API routes");
    assert_eq!(list[0].status, TodoStatus::Done);
    assert_eq!(list[0].owner.as_deref(), Some("api-scout"));
    assert_eq!(list[1].title, "Audit TUI layout");
    assert_eq!(list[1].status, TodoStatus::Done);
    assert_eq!(list[1].owner.as_deref(), Some("tui-scout"));
    assert_eq!(list[2].title, "Ship release");
    assert_eq!(list[2].status, TodoStatus::Done);
    assert_eq!(list[2].owner.as_deref(), Some("lead"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subagent_set_keeps_the_lead_list_and_its_open_steps_reset_when_it_ends() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (srv, seen) = common::Server::spawn_json(|body, mut sock| async move {
        let out = if common::is_lead(&body) {
            match tool_results(&body) {
                0 => common::sse_calls(&[(
                    "call_plan",
                    "todo",
                    json!({"steps": [{"title": "Lead step", "status": "in_progress", "owner": "lead"}]}),
                )]),
                1 => common::sse_calls(&[(
                    "call_scout",
                    "agent",
                    json!({"description": "scout", "name": "scout", "prompt": "plan your slice"}),
                )]),
                _ => common::sse_text("lead done"),
            }
        } else {
            match tool_results(&body) {
                0 => common::sse_calls(&[(
                    "call_own",
                    "todo",
                    json!({"steps": [
                        {"id": "1", "title": "Scout A", "status": "in_progress"},
                        {"title": "Scout B", "status": "pending"}
                    ]}),
                )]),
                _ => common::sse_text("scout stopped early"),
            }
        };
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
    k.prompt(&sid, "r1", "plan and delegate").await?;

    let deadline = Instant::now() + Duration::from_secs(20);
    let list = loop {
        let reader = k.reader().await?;
        let cur = items(&reader.aggregate_of(&sid, &[kind::TODO_UPDATED])?);
        drop(reader);
        let reset = cur.len() == 3
            && cur
                .iter()
                .all(|i| i.owner.as_deref() != Some("scout") || i.status == TodoStatus::Pending);
        if reset || Instant::now() > deadline {
            break cur;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
    k.shutdown().await;

    assert_eq!(list.len(), 3, "{list:?}");
    assert_eq!(list[0].title, "Lead step");
    assert_eq!(list[0].id, "1");
    assert_eq!(list[0].owner.as_deref(), Some("lead"));
    assert_eq!(list[0].status, TodoStatus::InProgress);
    assert_eq!(list[1].title, "Scout A");
    assert_eq!(list[1].id, "2");
    assert_eq!(list[1].owner.as_deref(), Some("scout"));
    assert_eq!(list[1].status, TodoStatus::Pending);
    assert_eq!(list[2].title, "Scout B");
    assert_eq!(list[2].owner.as_deref(), Some("scout"));
    let told = bodies.iter().any(|b| {
        common::is_lead(b)
            && b["messages"]
                .to_string()
                .contains("Todo steps @scout left open: 2. Scout A; 3. Scout B")
    });
    assert!(told, "lead was not told about open steps");
    Ok(())
}
