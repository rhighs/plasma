//! Workflow projection: order independence, precedence, attempt and usage.

mod common;

use common::{Test, fixture_events, ready, send};
use plasma_protocol::{Event, TaskInfo, TaskStatus, WorkflowDetail, WorkflowRun, WorkflowStatus};
use plasma_tui_core::{AppState, Msg, RowState, update};
use std::error::Error;

fn apply_type(state: &mut AppState, events: &[Event], event_type: &str) -> Test {
    for event in events {
        if event.event_type == event_type {
            send(state, event.clone());
        }
    }
    Ok(())
}

fn projected(order: &[&str]) -> Result<plasma_tui_core::WorkflowProjection, Box<dyn Error>> {
    let events = fixture_events("workflow.jsonl")?;
    let mut state = ready();
    apply_type(&mut state, &events, "workflow.run.updated")?;
    for event_type in order {
        apply_type(&mut state, &events, event_type)?;
    }
    Ok(state.workflow.projection())
}

#[test]
fn task_and_step_order_do_not_change_projection() -> Test {
    let first = projected(&["workflow.step.updated", "task.updated"])?;
    let second = projected(&["task.updated", "workflow.step.updated"])?;
    assert_eq!(format!("{first:?}"), format!("{second:?}"));
    Ok(())
}

#[test]
fn projection_joins_phase_task_state_attempt_and_usage() -> Test {
    let projection = projected(&["workflow.step.updated", "task.updated"])?;
    assert_eq!(projection.phases.len(), 1);
    assert_eq!(projection.phases[0].title, "Plan");
    assert_eq!(projection.phases[0].agents, vec![0]);
    assert_eq!(projection.agents.len(), 1);
    let agent = &projection.agents[0];
    assert_eq!(agent.step_id, "step_2");
    assert_eq!(agent.phase, Some(0));
    assert_eq!(agent.task_id.as_deref(), Some("tsk_1"));
    // The task's write is newer than the step's, so its finer state wins.
    assert_eq!(agent.state, RowState::Waiting);
    // Attempt always comes from the step.
    assert_eq!(agent.attempt, 2);
    let usage = agent.usage.as_ref().ok_or("expected joined usage")?;
    assert_eq!(usage.cost, 0.5);
    assert_eq!(usage.tokens.input, 7.0);
    Ok(())
}

#[test]
fn stale_task_snapshot_does_not_restore_a_completed_agent() -> Test {
    let events = fixture_events("workflow.jsonl")?;
    let mut state = ready();
    apply_type(&mut state, &events, "workflow.run.updated")?;
    apply_type(&mut state, &events, "workflow.step.updated")?;
    let mut task = serde_json::json!({
        "id": "tsk_1", "title": "Implement", "parentID": "ses_1",
        "sessionID": "ses_child", "status": "completed", "dependencies": [],
        "background": true, "workflow": { "runID": "wfr_1", "stepID": "step_2" },
        "time": { "created": 2000.0, "updated": 4000.0, "completed": 4000.0 }
    });
    state
        .workflow
        .apply_task(&serde_json::from_value(task.clone())?);
    task["status"] = "running".into();
    task["time"]["updated"] = 3500.0.into();
    task["time"]["completed"] = serde_json::Value::Null;
    state
        .workflow
        .replace_tasks("ses_1", vec![serde_json::from_value(task)?]);
    assert_eq!(
        state.workflow.projection().agents[0].state,
        RowState::Completed
    );
    Ok(())
}

#[test]
fn a_terminal_step_wins_a_same_millisecond_running_task() -> Test {
    let events = fixture_events("workflow.jsonl")?;
    let step = |state: &str| {
        serde_json::json!({
            "step": {
                "runID": "wfr_1", "id": "step_2", "parentID": "step_1", "kind": "task",
                "title": "Implement", "state": state, "attempt": 2, "taskID": "tsk_1",
                "time": { "created": 2000.0, "updated": 4000.0, "started": 2100.0, "completed": 4000.0 }
            }
        })
    };
    let task = serde_json::json!({
        "task": {
            "id": "tsk_1", "title": "Implement", "parentID": "ses_1",
            "sessionID": "ses_child", "status": "running", "dependencies": [],
            "background": true, "workflow": { "runID": "wfr_1", "stepID": "step_2" },
            "time": { "created": 2000.0, "updated": 4000.0, "started": 2100.0 }
        }
    });
    for (terminal, expected) in [
        ("completed", RowState::Completed),
        ("failed", RowState::Failed),
        ("cancelled", RowState::Cancelled),
    ] {
        for step_first in [true, false] {
            let mut state = ready();
            apply_type(&mut state, &events, "workflow.run.updated")?;
            let writes = [
                ("evt_step", "workflow.step.updated", step(terminal)),
                ("evt_task", "task.updated", task.clone()),
            ];
            for (id, kind, data) in if step_first {
                [writes[0].clone(), writes[1].clone()]
            } else {
                [writes[1].clone(), writes[0].clone()]
            } {
                common::send_json(&mut state, id, kind, 4000.0, data)?;
            }
            assert_eq!(
                state.workflow.projection().agents[0].state,
                expected,
                "{terminal}, step first: {step_first}"
            );
        }
    }
    let mut state = ready();
    apply_type(&mut state, &events, "workflow.run.updated")?;
    common::send_json(
        &mut state,
        "evt_step",
        "workflow.step.updated",
        4000.0,
        step("running"),
    )?;
    common::send_json(
        &mut state,
        "evt_task",
        "task.updated",
        4000.0,
        serde_json::json!({
            "task": {
                "id": "tsk_1", "title": "Implement", "parentID": "ses_1",
                "sessionID": "ses_child", "status": "waiting", "dependencies": [],
                "background": true, "workflow": { "runID": "wfr_1", "stepID": "step_2" },
                "time": { "created": 2000.0, "updated": 4000.0, "started": 2100.0 }
            }
        }),
    )?;
    assert_eq!(
        state.workflow.projection().agents[0].state,
        RowState::Waiting,
        "a running step still shows its task's finer state on a tie"
    );
    Ok(())
}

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
    let mut state = ready();
    let completed = task("task", "parent", "completed", 1, 2000.0)?;
    state.workflow.apply_task(&completed);
    let mut snapshot = completed.clone();
    snapshot.title = "snapshot title".into();
    snapshot.status = TaskStatus::Running;
    snapshot.usage = Some(serde_json::from_value(serde_json::json!({
        "cost": 0.5, "tokens": { "input": 7, "output": 3, "reasoning": 0,
            "cache": { "read": 0, "write": 0 } }
    }))?);
    state.workflow.replace_tasks("parent", vec![snapshot]);
    let merged = state.workflow.task("task").ok_or("missing task")?;
    assert_eq!(merged.title, completed.title);
    assert_eq!(merged.status, TaskStatus::Completed);
    let usage = merged.usage.as_ref().ok_or("missing usage")?;
    assert_eq!(usage.cost, 0.5);
    assert_eq!(usage.tokens.input, 7.0);
    state
        .workflow
        .replace_tasks("parent", vec![completed.clone()]);
    let mut event = completed;
    event.time.updated = 3000.0;
    state.workflow.apply_task(&event);
    assert_eq!(
        state
            .workflow
            .task("task")
            .and_then(|t| t.usage.as_ref())
            .map(|u| u.cost),
        Some(0.5)
    );
    Ok(())
}

#[test]
fn task_events_and_snapshots_follow_freshness_and_event_ties() -> Test {
    let mut state = ready();
    let running = task("task", "parent", "running", 1, 2000.0)?;
    let waiting = task("task", "parent", "waiting", 1, 2000.0)?;
    let completed = task("task", "parent", "completed", 1, 2000.0)?;

    state
        .workflow
        .replace_tasks("parent", vec![running.clone()]);
    state.workflow.apply_task(&waiting);
    state
        .workflow
        .replace_tasks("parent", vec![running.clone()]);
    assert_eq!(
        state.workflow.task("task").map(|t| t.status),
        Some(TaskStatus::Waiting)
    );
    state.workflow.apply_task(&completed);
    assert_eq!(
        state.workflow.task("task").map(|t| t.status),
        Some(TaskStatus::Completed)
    );

    let newer = task("task", "parent", "running", 2, 2000.0)?;
    state.workflow.replace_tasks("parent", vec![newer]);
    state.workflow.apply_task(&completed);
    assert_eq!(
        state.workflow.task("task").map(|t| (t.attempt, t.status)),
        Some((Some(2), TaskStatus::Running))
    );

    let newest = task("task", "parent", "waiting", 2, 3000.0)?;
    state.workflow.replace_tasks("parent", vec![newest]);
    state.workflow.apply_task(&running);
    state
        .workflow
        .apply_task(&task("task", "parent", "running", 2, 2500.0)?);
    assert_eq!(
        state.workflow.task("task").map(|t| t.status),
        Some(TaskStatus::Waiting)
    );
    Ok(())
}

#[test]
fn omitted_tasks_survive_one_read_without_preventing_deletes() -> Test {
    let mut state = ready();
    let old = task("old", "parent", "running", 1, 1000.0)?;
    let other = task("other", "other-parent", "running", 1, 1000.0)?;
    let new = task("new", "parent", "running", 1, 2000.0)?;
    state.workflow.replace_tasks("parent", vec![old]);
    state.workflow.apply_task(&other);
    state.workflow.apply_task(&new);
    state.workflow.replace_tasks("parent", vec![]);
    assert!(state.workflow.task("old").is_some());
    assert!(state.workflow.task("new").is_some());
    assert!(state.workflow.task("other").is_some());
    state.workflow.replace_tasks("parent", vec![]);
    assert!(state.workflow.task("old").is_none());
    assert!(state.workflow.task("new").is_none());
    assert!(state.workflow.task("other").is_some());
    Ok(())
}

#[test]
fn task_events_survive_stale_snapshots_and_restarts_are_accepted() -> Test {
    let mut state = ready();
    let mut task: TaskInfo = serde_json::from_value(serde_json::json!({
        "id": "tsk_1", "title": "Implement", "parentID": "ses_1",
        "status": "completed", "dependencies": [], "background": true, "attempt": 1,
        "time": { "created": 2000.0, "updated": 4000.0, "completed": 4000.0 }
    }))?;
    state.workflow.apply_task(&task);
    state.workflow.replace_tasks("ses_1", vec![]);
    assert_eq!(
        state.workflow.task("tsk_1").ok_or("missing task")?.status,
        TaskStatus::Completed
    );
    let completed = task.clone();
    task.status = TaskStatus::Running;
    task.time.completed = None;
    task.time.updated = 3500.0;
    state.workflow.apply_task(&task);
    assert_eq!(
        state.workflow.task("tsk_1").ok_or("missing task")?.status,
        TaskStatus::Completed
    );
    task.time.updated = 4000.0;
    state.workflow.replace_tasks("ses_1", vec![task.clone()]);
    assert_eq!(
        state.workflow.task("tsk_1").ok_or("missing task")?.status,
        TaskStatus::Completed
    );
    task.attempt = Some(2);
    state.workflow.apply_task(&task);
    assert_eq!(
        state.workflow.task("tsk_1").ok_or("missing task")?.status,
        TaskStatus::Running
    );
    state.workflow.apply_task(&completed);
    assert_eq!(
        state.workflow.task("tsk_1").ok_or("missing task")?.status,
        TaskStatus::Running
    );
    Ok(())
}

#[test]
fn the_newest_write_decides_the_state() -> Test {
    let events = fixture_events("workflow.jsonl")?;
    let mut state = ready();
    apply_type(&mut state, &events, "workflow.run.updated")?;
    apply_type(&mut state, &events, "workflow.step.updated")?;
    apply_type(&mut state, &events, "task.updated")?;
    assert_eq!(
        state.workflow.projection().agents[0].state,
        RowState::Waiting
    );

    common::send_json(
        &mut state,
        "evt_task_older",
        "task.updated",
        1400.0,
        serde_json::json!({
            "task": {
                "id": "tsk_1",
                "title": "Implement",
                "parentID": "ses_1",
                "sessionID": "ses_child",
                "status": "running",
                "dependencies": [],
                "background": true,
                "workflow": { "runID": "wfr_1", "stepID": "step_2" },
                "time": { "created": 2000.0, "updated": 2500.0, "started": 2100.0 }
            }
        }),
    )?;
    // The older event cannot replace the task's newer waiting state.
    assert_eq!(
        state.workflow.projection().agents[0].state,
        RowState::Waiting
    );
    Ok(())
}

#[test]
fn stale_run_reads_preserve_terminal_state_but_allow_newer_retries() -> Test {
    type LoadRun = fn(WorkflowRun) -> Msg;
    let reads: [(&str, LoadRun); 3] = [
        ("detail", |run| {
            Msg::WorkflowLoaded(Box::new(WorkflowDetail { run, steps: vec![] }))
        }),
        ("session", |run| Msg::WorkflowsLoaded {
            session_id: "ses_1".into(),
            runs: vec![run],
        }),
        ("recent", |run| Msg::WorkflowRecentLoaded(vec![run])),
    ];
    for (read, load) in reads {
        for (wire, status) in [
            ("completed", WorkflowStatus::Completed),
            ("failed", WorkflowStatus::Failed),
            ("cancelled", WorkflowStatus::Cancelled),
        ] {
            let mut state = ready();
            let run = serde_json::json!({
                "id": "wfr_1", "sessionID": "ses_1", "workflow": "review",
                "source": "project", "status": wire,
                "time": { "created": 1000.0, "updated": 6000.0, "completed": 6000.0 }
            });
            common::send_json(
                &mut state,
                "evt_run_done",
                "workflow.run.updated",
                6000.0,
                serde_json::json!({ "run": run.clone() }),
            )?;
            let mut snapshot: WorkflowRun = serde_json::from_value(run)?;
            snapshot.status = WorkflowStatus::Running;
            snapshot.time.completed = None;
            for updated in [5000.0, 6000.0] {
                snapshot.time.updated = updated;
                update(&mut state, load(snapshot.clone()));
                assert_eq!(
                    state.workflow.run("wfr_1").map(|run| run.status),
                    Some(status),
                    "{read} read at {updated} after {wire}",
                );
                assert!(state.workflow.live().is_none());
            }
            if status != WorkflowStatus::Completed {
                snapshot.time.updated = 6001.0;
                update(&mut state, load(snapshot));
                assert_eq!(
                    state.workflow.run("wfr_1").map(|run| run.status),
                    Some(WorkflowStatus::Running),
                    "newer {read} read after retrying {wire} run",
                );
                assert!(state.workflow.live().is_some());
            }
        }
    }
    Ok(())
}

#[test]
fn stale_detail_preserves_terminal_steps_but_allows_newer_retries() -> Test {
    for (wire, terminal, retry_updated) in [
        ("completed", RowState::Completed, None),
        ("failed", RowState::Failed, Some(6000.0)),
        ("failed", RowState::Failed, Some(6001.0)),
        ("cancelled", RowState::Cancelled, Some(6001.0)),
        ("interrupted", RowState::Interrupted, Some(6001.0)),
    ] {
        let mut state = ready();
        common::send_json(
            &mut state,
            "evt_step_terminal",
            "workflow.step.updated",
            6000.0,
            serde_json::json!({ "step": {
                "runID": "wfr_1", "id": "step_1", "kind": "task",
                "title": "Implement", "state": wire, "attempt": 1,
                "time": { "created": 1000.0, "updated": 6000.0, "completed": 6000.0 }
            } }),
        )?;
        let mut detail: WorkflowDetail = serde_json::from_value(serde_json::json!({
            "run": {
                "id": "wfr_1", "sessionID": "ses_1", "workflow": "review",
                "source": "project", "status": "running",
                "time": { "created": 1000.0, "updated": 6000.0 }
            },
            "steps": [{
                "runID": "wfr_1", "id": "step_1", "kind": "task",
                "title": "Implement", "state": "running", "attempt": 1,
                "time": { "created": 1000.0, "updated": 6000.0, "started": 1000.0 }
            }]
        }))?;
        update(&mut state, Msg::WorkflowLoaded(Box::new(detail.clone())));
        let projection = state.workflow.projection_for("wfr_1");
        let row = &projection.agents[0];
        assert_eq!((row.state, row.attempt), (terminal, 1), "{wire} on a tie");

        if let Some(updated) = retry_updated {
            detail.run.time.updated = updated;
            detail.steps[0].time.updated = updated;
            detail.steps[0].time.started = Some(updated);
            detail.steps[0].attempt = 2.0;
            update(&mut state, Msg::WorkflowLoaded(Box::new(detail)));
            let projection = state.workflow.projection_for("wfr_1");
            let row = &projection.agents[0];
            assert_eq!(
                (row.state, row.attempt),
                (RowState::Running, 2),
                "{wire} retry at {updated}",
            );
        }
    }
    Ok(())
}
