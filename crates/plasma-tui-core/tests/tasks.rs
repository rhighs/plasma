use plasma_protocol::{TaskInfo, TaskStatus};
use plasma_tui_core::TaskState;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn task(
    id: &str,
    parent: &str,
    status: &str,
    attempt: u32,
    updated: f64,
) -> Result<TaskInfo, Box<dyn Error>> {
    Ok(serde_json::from_value(serde_json::json!({
        "id": id, "title": id, "parentID": parent, "status": status,
        "dependencies": [], "background": true, "attempt": attempt,
        "time": { "created": 1000.0, "updated": updated }
    }))?)
}

#[test]
fn equally_fresh_snapshots_fill_task_usage_without_replacing_event_state() -> Test {
    let mut tasks = TaskState::default();
    let completed = task("task", "parent", "completed", 1, 2000.0)?;
    tasks.apply_task(&completed);
    let mut snapshot = completed.clone();
    snapshot.title = "snapshot title".into();
    snapshot.status = TaskStatus::Running;
    snapshot.usage = Some(serde_json::from_value(serde_json::json!({
        "cost": 0.5, "tokens": { "input": 7, "output": 3, "reasoning": 0,
            "cache": { "read": 0, "write": 0 } }
    }))?);
    tasks.replace_tasks("parent", vec![snapshot]);
    let merged = tasks.task("task").ok_or("missing task")?;
    assert_eq!(merged.title, completed.title);
    assert_eq!(merged.status, TaskStatus::Completed);
    let usage = merged.usage.as_ref().ok_or("missing usage")?;
    assert_eq!(usage.cost, 0.5);
    assert_eq!(usage.tokens.input, 7.0);
    tasks.replace_tasks("parent", vec![completed.clone()]);
    let mut event = completed;
    event.time.updated = 3000.0;
    tasks.apply_task(&event);
    assert_eq!(
        tasks
            .task("task")
            .and_then(|t| t.usage.as_ref())
            .map(|u| u.cost),
        Some(0.5)
    );
    Ok(())
}

#[test]
fn task_events_and_snapshots_follow_freshness_and_event_ties() -> Test {
    let mut tasks = TaskState::default();
    let running = task("task", "parent", "running", 1, 2000.0)?;
    let waiting = task("task", "parent", "waiting", 1, 2000.0)?;
    let completed = task("task", "parent", "completed", 1, 2000.0)?;

    tasks.replace_tasks("parent", vec![running.clone()]);
    tasks.apply_task(&waiting);
    tasks.replace_tasks("parent", vec![running.clone()]);
    assert_eq!(
        tasks.task("task").map(|t| t.status),
        Some(TaskStatus::Waiting)
    );
    tasks.apply_task(&completed);
    assert_eq!(
        tasks.task("task").map(|t| t.status),
        Some(TaskStatus::Completed)
    );

    let newer = task("task", "parent", "running", 2, 2000.0)?;
    tasks.replace_tasks("parent", vec![newer]);
    tasks.apply_task(&completed);
    assert_eq!(
        tasks.task("task").map(|t| (t.attempt, t.status)),
        Some((Some(2), TaskStatus::Running))
    );

    let newest = task("task", "parent", "waiting", 2, 3000.0)?;
    tasks.replace_tasks("parent", vec![newest]);
    tasks.apply_task(&running);
    tasks.apply_task(&task("task", "parent", "running", 2, 2500.0)?);
    assert_eq!(
        tasks.task("task").map(|t| t.status),
        Some(TaskStatus::Waiting)
    );
    Ok(())
}

#[test]
fn omitted_tasks_survive_one_read_without_preventing_deletes() -> Test {
    let mut tasks = TaskState::default();
    let old = task("old", "parent", "running", 1, 1000.0)?;
    let other = task("other", "other-parent", "running", 1, 1000.0)?;
    let new = task("new", "parent", "running", 1, 2000.0)?;
    tasks.replace_tasks("parent", vec![old]);
    tasks.apply_task(&other);
    tasks.apply_task(&new);
    tasks.replace_tasks("parent", vec![]);
    assert!(tasks.task("old").is_some());
    assert!(tasks.task("new").is_some());
    assert!(tasks.task("other").is_some());
    tasks.replace_tasks("parent", vec![]);
    assert!(tasks.task("old").is_none());
    assert!(tasks.task("new").is_none());
    assert!(tasks.task("other").is_some());
    Ok(())
}

#[test]
fn step_usage_ignores_untracked_root_sessions_and_tracks_then_prunes_task_sessions() -> Test {
    use plasma_protocol::{DurableEvent, Event};
    use plasma_tui_core::{AppState, ConnectionStatus, Msg, update};

    let mut state = AppState::default();
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
        },
    );
    let step_event =
        |id: &str, session_id: &str, seq: u64, output: f64| -> Result<Event, Box<dyn Error>> {
            let mut event: Event = serde_json::from_value(serde_json::json!({
                "id": id,
                "type": "session.step.ended",
                "created": 1_000.0 + seq as f64,
                "data": {
                    "sessionID": session_id,
                    "assistantMessageID": format!("msg_{seq}"),
                    "finish": "stop",
                    "cost": 0.0,
                    "tokens": {
                        "input": 10.0,
                        "output": output,
                        "reasoning": 0.0,
                        "cache": { "read": 0.0, "write": 0.0 }
                    }
                }
            }))?;
            event.durable = Some(DurableEvent {
                aggregate_id: session_id.to_owned(),
                seq,
                version: 1,
            });
            Ok(event)
        };

    // Root session steps must NOT accumulate in TaskState::step_usage.
    update(
        &mut state,
        Msg::Event(Box::new(step_event("e_root_1", "ses_root", 1, 50.0)?)),
    );
    update(
        &mut state,
        Msg::Event(Box::new(step_event("e_root_2", "ses_root", 2, 75.0)?)),
    );
    assert!(
        state.tasks.step_usage("ses_root").is_none(),
        "untracked root session must not accumulate step_usage"
    );

    // Tracked task session DOES record step_usage.
    let mut child_task = task("tsk_1", "ses_root", "running", 1, 1_500.0)?;
    child_task.session_id = Some("ses_child".into());
    state.tasks.apply_task(&child_task);
    update(
        &mut state,
        Msg::Event(Box::new(step_event("e_child_1", "ses_child", 3, 20.0)?)),
    );
    let (last, total_out) = state
        .tasks
        .step_usage("ses_child")
        .ok_or("tracked child records step_usage")?;
    assert_eq!(last.map(|t| t.input), Some(10.0));
    assert_eq!(total_out, Some(20.0));

    // Removing the task drops its step_usage entry.
    state.tasks.replace_tasks("ses_root", vec![]);
    state.tasks.replace_tasks("ses_root", vec![]);
    assert!(state.tasks.step_usage("ses_child").is_none());
    Ok(())
}
