use plasma_store::Event;
use plasma_workflow::{StepState, fold, kind};
use serde_json::json;

#[test]
fn retry_start_updates_existing_step_time() -> Result<(), Box<dyn std::error::Error>> {
    let events: Vec<Event> = [
        (
            kind::STARTED,
            json!({"session_id":"session", "workflow":"retry", "source":"dynamic"}),
        ),
        (kind::STEP_STARTED, json!({"key":"sibling", "attempt":1})),
        (
            kind::STEP_FINISHED,
            json!({"key":"sibling", "task_id":"sibling-task", "value":"kept"}),
        ),
        (kind::STEP_STARTED, json!({"key":"retry", "attempt":1})),
        (kind::STEP_FAILED, json!({"key":"retry", "error":"failed"})),
        (kind::FAILED, json!({"error":"failed"})),
        (kind::RESUMED, json!({})),
        (kind::STEP_STARTED, json!({"key":"retry", "attempt":2})),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (kind, data))| Event {
        stream_seq: i as i64 + 1,
        id: format!("event-{i}"),
        aggregate_id: "run".into(),
        aggregate_seq: i as i64 + 1,
        kind: kind.into(),
        version: 1,
        data,
        created: (i as i64 + 1) * 1000,
    })
    .collect();
    let failed = fold(&events[..6]).ok_or("missing failed run")?;
    let retried = fold(&events).ok_or("missing retried run")?;
    assert_eq!(retried.steps.len(), 2);
    assert_eq!(retried.steps[0], failed.steps[0]);
    let step = &retried.steps[1];
    assert_eq!(step.id, failed.steps[1].id);
    assert_eq!(step.state, StepState::Running);
    assert_eq!(step.attempt, 2.0);
    assert_eq!(step.error, None);
    assert_eq!(step.time.created, 4000.0);
    assert_eq!(step.time.started, Some(8000.0));
    assert_eq!(step.time.updated, 8000.0);
    assert!(step.time.updated > failed.steps[1].time.updated);
    assert_eq!(step.time.completed, None);
    Ok(())
}
