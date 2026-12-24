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

    let told = |bodies: &[Value]| {
        bodies.iter().any(|b| {
            common::is_lead(b)
                && b["messages"]
                    .to_string()
                    .contains("Todo steps @scout left open: 2. Scout A; 3. Scout B")
        })
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    let (list, bodies) = loop {
        let reader = k.reader().await?;
        let cur = items(&reader.aggregate_of(&sid, &[kind::TODO_UPDATED])?);
        drop(reader);
        let bodies = seen.lock().map_err(|_| "poisoned")?.clone();
        let reset = cur.len() == 3
            && cur
                .iter()
                .all(|i| i.owner.as_deref() != Some("scout") || i.status == TodoStatus::Pending);
        if (reset && told(&bodies)) || Instant::now() > deadline {
            break (cur, bodies);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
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
    assert!(told(&bodies), "lead was not told about open steps");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subagent_clear_removes_only_its_own_steps() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (srv, _seen) = common::Server::spawn_json(|body, mut sock| async move {
        let out = match (common::is_lead(&body), tool_results(&body)) {
            (true, 0) => common::sse_calls(&[(
                "call_plan",
                "todo",
                json!({"steps": [{"title": "Lead step", "status": "in_progress", "owner": "lead"}]}),
            )]),
            (true, 1) => common::sse_calls(&[(
                "call_scout",
                "agent",
                json!({"description": "scout", "name": "scout", "prompt": "plan your slice"}),
            )]),
            (true, _) => common::sse_text("lead done"),
            (false, 0) => common::sse_calls(&[(
                "call_own",
                "todo",
                json!({"steps": [{"title": "Scout step", "status": "in_progress"}]}),
            )]),
            (false, 1) => {
                common::sse_calls(&[("call_clear", "todo", json!({"action": "clear"}))])
            }
            (false, _) => common::sse_text("scout done"),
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
    let log = loop {
        let log = k
            .reader()
            .await?
            .aggregate_of(&sid, &[kind::TODO_UPDATED])?;
        if log.len() == 3 || Instant::now() > deadline {
            break log;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    k.shutdown().await;

    let titles =
        |upto: usize| -> Vec<String> { items(&log[..upto]).into_iter().map(|i| i.title).collect() };
    assert_eq!(log.len(), 3, "{log:?}");
    assert_eq!(titles(2), ["Lead step", "Scout step"]);
    assert_eq!(titles(3), ["Lead step"]);
    Ok(())
}

fn first_user(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|m| m.iter().find(|m| m["role"] == "user"))
        .map_or_else(String::new, |m| m["content"].to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_subagents_of_one_type_get_unique_names_todos_and_targets() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    let agents = work.join(".plasma/agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(
        agents.join("explore.md"),
        "---\nname: explore\ndescription: Reads code\n---\nExplore.\n",
    )?;
    let target = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let srv_target = std::sync::Arc::clone(&target);
    let (srv, _seen) = common::Server::spawn_json(move |body, mut sock| {
        let target = std::sync::Arc::clone(&srv_target);
        async move {
            let user = first_user(&body);
            let msgs = body["messages"].to_string();
            let out = if user.contains("slice api") || user.contains("slice tui") {
                let api = user.contains("slice api");
                match (tool_results(&body), api) {
                    (0, _) => common::sse_calls(&[(
                        "call_claim",
                        "todo",
                        json!({"steps": [{
                            "title": if api { "API step" } else { "TUI step" },
                            "status": "in_progress"
                        }]}),
                    )]),
                    (_, true) => common::sse_text("api done"),
                    (_, false) => {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        common::sse_text("tui done")
                    }
                }
            } else if msgs.contains("call_stop") {
                common::sse_text("stopped")
            } else if msgs.contains("call_swap") {
                let t = target.lock().map(|t| t.clone()).unwrap_or_default();
                common::sse_calls(&[("call_stop", "agent", json!({"action": "stop", "target": t}))])
            } else if msgs.contains("retarget") {
                let t = target.lock().map(|t| t.clone()).unwrap_or_default();
                common::sse_calls(&[(
                    "call_swap",
                    "agent",
                    json!({"action": "set_model", "target": t, "model": "alt/m2"}),
                )])
            } else if tool_results(&body) == 0 {
                common::sse_calls(&[
                    (
                        "call_api",
                        "agent",
                        json!({"description": "api", "agent": "explore", "prompt": "slice api", "run_in_background": true}),
                    ),
                    (
                        "call_tui",
                        "agent",
                        json!({"description": "tui", "agent": "explore", "prompt": "slice tui", "run_in_background": true}),
                    ),
                ])
            } else {
                common::sse_text("ok")
            };
            let _ = common::write_sse(&mut sock, &out).await;
        }
    })
    .await?;
    let mut cfg = common::cfg(&data, &srv.url);
    cfg.providers.push(common::provider("alt", &srv.url, "m2"));
    cfg.skill_load = common::no_skills;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "lead".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.prompt(&sid, "r1", "coordinate the explorers").await?;

    let deadline = Instant::now() + Duration::from_secs(20);
    let (tasks, list) = loop {
        let tasks = k.tasks(&sid).await?;
        let reader = k.reader().await?;
        let list = items(&reader.aggregate_of(&sid, &[kind::TODO_UPDATED])?);
        drop(reader);
        let api_done = tasks
            .iter()
            .any(|t| t.title == "api" && t.status == "completed");
        let released = list
            .iter()
            .any(|i| i.title == "API step" && i.status == TodoStatus::Pending);
        if (api_done && released && list.len() == 2) || Instant::now() > deadline {
            break (tasks, list);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let slug = |title: &str| {
        tasks
            .iter()
            .find(|t| t.title == title)
            .and_then(|t| t.slug.clone())
            .unwrap_or_default()
    };
    let (api, tui) = (slug("api"), slug("tui"));
    let mut names = [api.as_str(), tui.as_str()];
    names.sort_unstable();
    assert_eq!(names, ["explore", "explore-2"], "{tasks:?}");
    let tui_step = list
        .iter()
        .find(|i| i.title == "TUI step")
        .ok_or("missing TUI step")?;
    assert_eq!(tui_step.owner.as_deref(), Some(tui.as_str()));
    assert_eq!(tui_step.status, TodoStatus::InProgress, "{list:?}");

    *target.lock().map_err(|_| "poisoned")? = tui.clone();
    k.prompt(&sid, "r2", "retarget").await?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let tasks = loop {
        let tasks = k.tasks(&sid).await?;
        if tasks.iter().any(|t| t.title == "tui" && t.done()) || Instant::now() > deadline {
            break tasks;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    k.shutdown().await;

    let by_title = |title: &str| tasks.iter().find(|t| t.title == title);
    let api_task = by_title("api").ok_or("missing api task")?;
    let tui_task = by_title("tui").ok_or("missing tui task")?;
    assert_eq!(tui_task.status, "cancelled", "{tui_task:?}");
    assert_eq!(tui_task.model.as_deref(), Some("alt/m2"));
    assert_eq!(api_task.status, "completed", "{api_task:?}");
    assert_ne!(api_task.model.as_deref(), Some("alt/m2"));
    Ok(())
}
