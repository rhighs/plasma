//! Workflow projection: order independence, precedence, attempt and usage.

mod common;

use common::{Test, fixture_events, ready, send};
use plasma_protocol::Event;
use plasma_tui_core::{AppState, RowState};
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
    // The step's write at 3000 is newer, so the step's running state wins.
    assert_eq!(
        state.workflow.projection().agents[0].state,
        RowState::Running
    );
    Ok(())
}
