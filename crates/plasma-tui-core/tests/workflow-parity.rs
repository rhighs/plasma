//! The live line, the workflow view's phases, agents and
//! cards, the stall and waiting facts, filters, stop and restart scope, saving
//! and launch consent.

mod common;

use common::{Test, ready, send_json};
use plasma_protocol::{LocationInfo, SessionMessage, WorkflowDefinition};
use plasma_tui_core::{
    AgentStatus, AppState, ApprovalDecision, CallStatus, Effect, Msg, Overlay, PhaseStatus,
    RowState, SaveScope, StatusFilter, WorkflowDialog, WorkflowLevel, update,
};
use serde_json::json;

fn with_location(state: &mut AppState, directory: &str) -> Test {
    let location: LocationInfo = serde_json::from_value(json!({
        "directory": directory,
        "project": {
            "id": "proj_1",
            "directory": directory,
            "canonical": directory
        }
    }))?;
    update(state, Msg::LocationLoaded(Box::new(location)));
    Ok(())
}

fn with_run(state: &mut AppState) -> Test {
    send_json(
        state,
        "evt_run",
        "workflow.run.updated",
        1000.0,
        json!({
            "run": {
                "id": "wfr_1",
                "sessionID": "ses_1",
                "workflow": "review",
                "source": "project",
                "path": "/work/proj/.plasma/workflows/review.ts",
                "status": "running",
                "currentStep": "step_b1",
                "waitingUntil": 9000,
                "projection": { "agents": 4, "tokens": 1000, "projectedTokens": 200000 },
                "time": { "created": 1000.0, "updated": 3000.0 }
            }
        }),
    )?;
    for (id, created, title, step_state) in [
        ("evt_phase_a", 1000.0, "Plan", "completed"),
        ("evt_phase_b", 1500.0, "Build", "running"),
        ("evt_phase_c", 1000.0, "Verify", "pending"),
    ] {
        send_json(
            state,
            id,
            "workflow.step.updated",
            created,
            json!({
                "step": {
                    "runID": "wfr_1",
                    "id": format!("step_phase_{}", title.to_ascii_lowercase()),
                    "kind": "phase",
                    "title": title,
                    "state": step_state,
                    "attempt": 1,
                    "time": {
                        "created": 1000.0,
                        "updated": created,
                        "started": if step_state == "pending" { serde_json::Value::Null } else { json!(created) },
                        "completed": if step_state == "completed" { json!(1500.0) } else { serde_json::Value::Null }
                    }
                }
            }),
        )?;
    }
    for (step, title, task, step_state, attempt, started) in [
        (
            "step_a1",
            "Survey",
            Some("tsk_a1"),
            "completed",
            1,
            Some(1100.0),
        ),
        (
            "step_b1",
            "Implement",
            Some("tsk_b1"),
            "running",
            2,
            Some(1600.0),
        ),
        (
            "step_b2",
            "Test",
            Some("tsk_b2"),
            "running",
            1,
            Some(1600.0),
        ),
        ("step_c1", "Verify run", None, "pending", 0, None),
    ] {
        send_json(
            state,
            &format!("evt_{step}"),
            "workflow.step.updated",
            started.unwrap_or(1000.0),
            json!({
                "step": {
                    "runID": "wfr_1",
                    "id": step,
                    "kind": "task",
                    "title": title,
                    "state": step_state,
                    "attempt": attempt,
                    "taskID": task,
                    "input": { "prompt": format!("Do {title}") },
                    "time": {
                        "created": 1000.0,
                        "updated": if step_state == "pending" { 1000.0 } else { 3000.0 },
                        "started": started,
                        "completed": if step_state == "completed" { json!(1400.0) } else { serde_json::Value::Null }
                    }
                }
            }),
        )?;
    }
    send_json(
        state,
        "evt_task_a1",
        "task.updated",
        1400.0,
        json!({
            "task": {
                "id": "tsk_a1",
                "title": "Survey",
                "parentID": "ses_1",
                "sessionID": "ses_survey",
                "status": "completed",
                "dependencies": [],
                "background": true,
                "agent": "explore",
                "workflow": { "runID": "wfr_1", "stepID": "step_a1" },
                "usage": {
                    "cost": 0.25,
                    "tokens": { "input": 1000, "output": 200, "reasoning": 0, "cache": { "read": 0, "write": 0 } }
                },
                "attempt": 1,
                "result": "surveyed",
                "time": { "created": 1100.0, "updated": 1400.0, "started": 1100.0, "completed": 1400.0 }
            }
        }),
    )?;
    send_json(
        state,
        "evt_task_b1",
        "task.updated",
        3000.0,
        json!({
            "task": {
                "id": "tsk_b1",
                "title": "Implement",
                "parentID": "ses_1",
                "sessionID": "ses_child",
                "status": "waiting",
                "dependencies": [],
                "background": true,
                "agent": "build",
                "workflow": { "runID": "wfr_1", "stepID": "step_b1" },
                "usage": {
                    "cost": 0.5,
                    "tokens": { "input": 700, "output": 300, "reasoning": 0, "cache": { "read": 0, "write": 0 } }
                },
                "attempt": 2,
                "stalled": true,
                "waitingUntil": 9000,
                "time": { "created": 1600.0, "updated": 3000.0, "started": 1600.0 }
            }
        }),
    )?;
    send_json(
        state,
        "evt_task_b2",
        "task.updated",
        2900.0,
        json!({
            "task": {
                "id": "tsk_b2",
                "title": "Test",
                "parentID": "ses_1",
                "sessionID": "ses_child2",
                "status": "running",
                "dependencies": [],
                "background": true,
                "agent": "verify",
                "workflow": { "runID": "wfr_1", "stepID": "step_b2" },
                "attempt": 1,
                "time": { "created": 1600.0, "updated": 2900.0, "started": 1600.0 }
            }
        }),
    )?;
    send_json(
        state,
        "evt_task_child",
        "task.updated",
        2800.0,
        json!({
            "task": {
                "id": "tsk_child",
                "title": "write tests",
                "parentID": "ses_child",
                "sessionID": "ses_nested",
                "status": "completed",
                "dependencies": [],
                "background": true,
                "agent": "verify",
                "time": { "created": 2000.0, "updated": 2800.0, "started": 2000.0, "completed": 2800.0 }
            }
        }),
    )?;
    Ok(())
}

fn parity_state() -> Result<AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    with_location(&mut state, "/work/proj")?;
    with_run(&mut state)?;
    Ok(state)
}

fn open(state: &mut AppState) {
    update(
        state,
        Msg::WorkflowOpen {
            run_id: "wfr_1".to_string(),
        },
    );
}

#[test]
fn the_view_moves_through_phases_agents_and_a_card_and_back() -> Test {
    let mut state = parity_state()?;
    open(&mut state);
    let view = state.workflow.view().ok_or("expected the view")?;
    assert_eq!((view.level, view.phase), (WorkflowLevel::Phases, 0));

    // Moves stop at either end instead of wrapping.
    update(&mut state, Msg::WorkflowMove { delta: -1 });
    assert_eq!(state.workflow.view().map(|view| view.phase), Some(0));
    update(&mut state, Msg::WorkflowMove { delta: 10 });
    assert_eq!(state.workflow.view().map(|view| view.phase), Some(2));
    update(&mut state, Msg::WorkflowMove { delta: -1 });

    update(&mut state, Msg::WorkflowDrill);
    let view = state.workflow.view().ok_or("expected the view")?;
    assert_eq!(
        (view.level, view.phase, view.agent),
        (WorkflowLevel::Agents, 1, 0)
    );
    update(&mut state, Msg::WorkflowMove { delta: 1 });
    let selected = state.workflow.selected_agent().ok_or("an agent")?;
    assert_eq!(selected.step_id, "step_b2");

    let effects = update(&mut state, Msg::WorkflowDrill);
    let view = state.workflow.view().ok_or("expected the view")?;
    assert_eq!((view.level, view.agent), (WorkflowLevel::Agent, 1));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::FetchMessages { session_id, .. } if session_id == "ses_child2"
        )),
        "opening a card reads the child transcript: {effects:?}"
    );

    // On a card, enter folds and unfolds; up and down change agent.
    update(&mut state, Msg::WorkflowDrill);
    assert_eq!(state.workflow.view().map(|view| view.expanded), Some(true));
    update(&mut state, Msg::WorkflowMove { delta: -1 });
    let view = state.workflow.view().ok_or("expected the view")?;
    assert_eq!((view.agent, view.expanded), (0, false));

    update(&mut state, Msg::WorkflowBack);
    assert_eq!(
        state.workflow.view().map(|view| view.level),
        Some(WorkflowLevel::Agents)
    );
    update(&mut state, Msg::WorkflowBack);
    assert_eq!(
        state.workflow.view().map(|view| view.level),
        Some(WorkflowLevel::Phases)
    );
    update(&mut state, Msg::WorkflowBack);
    assert!(state.workflow.view().is_none());
    Ok(())
}

fn scripted_run(state: &mut AppState, status: &str) -> Test {
    send_json(
        state,
        "evt_run_scripted",
        "workflow.run.updated",
        1000.0,
        json!({
            "run": {
                "id": "wfr_s", "sessionID": "ses_1", "workflow": "sf-assemble-conductor",
                "source": "dynamic", "status": status, "path": "/tmp/wfr_s.js",
                "description": "squads plan, build, review and ship",
                "time": { "created": 1000.0, "updated": 5000.0 }
            }
        }),
    )?;
    for (id, title) in [
        ("p1", "Plan"),
        ("p2", "Build"),
        ("p3", "Review"),
        ("p4", "Ship"),
    ] {
        send_json(
            state,
            &format!("evt_{id}"),
            "workflow.step.updated",
            1000.0,
            json!({
                "step": {
                    "runID": "wfr_s", "id": id, "kind": "phase", "title": title,
                    "state": "pending", "attempt": 1, "time": { "created": 1000.0, "updated": 1000.0 }
                }
            }),
        )?;
    }
    for (index, id, title, phase, step_state, skipped) in [
        (1, "a1", "plan the cards", Some("plan"), "completed", false),
        (
            2,
            "a2",
            "review correctness",
            Some("Review cards"),
            "running",
            false,
        ),
        (
            3,
            "a3",
            "review guidelines",
            Some("Review cards"),
            "cancelled",
            true,
        ),
        (4, "a4", "stray", None, "failed", false),
        (5, "a5", "extra work", Some("Extra"), "pending", false),
    ] {
        send_json(
            state,
            &format!("evt_{id}"),
            "workflow.step.updated",
            1000.0 + f64::from(index),
            json!({
                "step": {
                    "runID": "wfr_s", "id": id, "kind": "task", "title": title,
                    "state": step_state, "attempt": 1, "index": index, "phase": phase,
                    "skipped": skipped, "model": "anthropic/claude-opus-5-5",
                    "time": {
                        "created": 1000.0,
                        "updated": 2000.0,
                        "started": if step_state == "pending" { serde_json::Value::Null } else { json!(1100.0) }
                    }
                }
            }),
        )?;
    }
    Ok(())
}

#[test]
fn recorded_phase_titles_claim_declared_phases_by_prefix() -> Test {
    let mut state = ready();
    scripted_run(&mut state, "running")?;
    let projection = state.workflow.projection_for("wfr_s");
    let titles: Vec<&str> = projection
        .phases
        .iter()
        .map(|phase| phase.title.as_str())
        .collect();
    // Declared phases keep their order; the unmatched `Build` and `Ship` have
    // not started; groups no declared phase claimed follow in call order.
    assert_eq!(
        titles,
        vec!["Plan", "Build", "Review", "Ship", "phase 0", "Extra"]
    );
    assert_eq!(projection.phases[2].agents, vec![1, 2]);
    assert_eq!(projection.phases[2].status, PhaseStatus::Running);
    assert_eq!(projection.phases[4].status, PhaseStatus::Failed);
    let active = projection.active();
    let statuses: Vec<AgentStatus> = projection
        .agents
        .iter()
        .map(|agent| agent.status(active))
        .collect();
    assert_eq!(
        statuses,
        vec![
            AgentStatus::Done,
            AgentStatus::Running,
            AgentStatus::Skipped,
            AgentStatus::Failed,
            AgentStatus::Queued
        ]
    );
    assert_eq!(
        projection.agents[0].model_label().as_deref(),
        Some("Opus 5.5")
    );
    Ok(())
}

#[test]
fn a_paused_run_shows_its_unsettled_agents_as_stopped() -> Test {
    let mut state = ready();
    scripted_run(&mut state, "paused")?;
    let projection = state.workflow.projection_for("wfr_s");
    let active = projection.active();
    assert!(!active);
    assert_eq!(
        projection.agents[1].status(active),
        AgentStatus::Interrupted
    );
    assert_eq!(
        projection.agents[4].status(active),
        AgentStatus::Interrupted
    );
    assert_eq!(projection.agents[0].status(active), AgentStatus::Done);
    Ok(())
}

#[test]
fn the_filter_cycles_only_through_statuses_the_phase_has() -> Test {
    let mut state = ready();
    scripted_run(&mut state, "running")?;
    update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_s".to_string(),
        },
    );
    // The filter belongs to the agents level.
    update(&mut state, Msg::WorkflowCycleFilter);
    assert_eq!(
        state.workflow.view().map(|view| view.filter),
        Some(StatusFilter::All)
    );
    update(&mut state, Msg::WorkflowMove { delta: 2 });
    update(&mut state, Msg::WorkflowDrill);
    let mut seen = Vec::new();
    for _ in 0..3 {
        update(&mut state, Msg::WorkflowCycleFilter);
        seen.push(state.workflow.view().map(|view| view.filter));
    }
    assert_eq!(
        seen,
        vec![
            Some(StatusFilter::Only(AgentStatus::Running)),
            Some(StatusFilter::Only(AgentStatus::Skipped)),
            Some(StatusFilter::All),
        ]
    );

    // Opening a card from a filtered list clears the filter and keeps the
    // same agent selected.
    update(&mut state, Msg::WorkflowCycleFilter);
    update(&mut state, Msg::WorkflowCycleFilter);
    update(&mut state, Msg::WorkflowDrill);
    let view = state.workflow.view().ok_or("expected the view")?;
    assert_eq!(view.filter, StatusFilter::All);
    assert_eq!(view.level, WorkflowLevel::Agent);
    assert_eq!(
        state.workflow.selected_agent().map(|agent| agent.step_id),
        Some("a3".to_string())
    );
    Ok(())
}

#[test]
fn x_stops_the_workflow_at_the_phases_and_a_running_agent_below() -> Test {
    let mut state = ready();
    state.unsupported = plasma_tui_core::Unsupported(&[]);
    scripted_run(&mut state, "running")?;
    update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_s".to_string(),
        },
    );
    let effects = update(&mut state, Msg::WorkflowStop { run_id: None });
    assert_eq!(
        effects,
        vec![Effect::CancelWorkflow {
            run_id: "wfr_s".to_string()
        }]
    );
    update(&mut state, Msg::WorkflowMove { delta: 2 });
    update(&mut state, Msg::WorkflowDrill);
    let effects = update(&mut state, Msg::WorkflowStop { run_id: None });
    assert_eq!(
        effects,
        vec![Effect::SkipWorkflowStep {
            run_id: "wfr_s".to_string(),
            step_id: "a2".to_string()
        }]
    );
    // A settled agent has nothing to stop.
    update(&mut state, Msg::WorkflowMove { delta: 1 });
    assert!(update(&mut state, Msg::WorkflowStop { run_id: None }).is_empty());
    Ok(())
}

#[test]
fn a_stalled_agent_shows_its_attempt_and_settled_tokens() -> Test {
    let state = parity_state()?;
    let projection = state.workflow.projection();
    let implement = &projection.agents[1];
    assert_eq!(implement.attempt, 2);
    assert!(implement.stalled);
    assert_eq!(
        implement.attempt_note().as_deref(),
        Some("attempt 2 (stalled)")
    );
    assert_eq!(implement.tokens(), Some(1000));
    assert_eq!(implement.waiting_until, Some(9000.0));

    let survey = &projection.agents[0];
    assert_eq!(survey.state, RowState::Completed);
    assert_eq!(survey.tokens(), Some(1200));
    assert_eq!(survey.attempt_note(), None, "a first attempt has no note");

    let run = state.workflow.run("wfr_1").ok_or("expected the run")?;
    assert_eq!(state.workflow.resume_at(run), Some(9000.0));
    Ok(())
}

#[test]
fn restarting_one_agent_targets_only_that_task() -> Test {
    let mut state = parity_state()?;
    open(&mut state);
    update(&mut state, Msg::WorkflowMove { delta: 1 });
    update(&mut state, Msg::WorkflowDrill);
    let effects = update(&mut state, Msg::WorkflowRestart);
    assert_eq!(
        effects,
        vec![Effect::RestartTask {
            task_id: "tsk_b1".to_string()
        }]
    );
    let projection = state.workflow.projection();
    assert_eq!(projection.agents.len(), 4);
    assert_eq!(projection.agents[2].state, RowState::Running);
    Ok(())
}

#[test]
fn detail_carries_calls_and_child_tasks() -> Test {
    let message: SessionMessage = serde_json::from_value(json!({
        "id": "msg_child",
        "time": { "created": 2000.0, "completed": 2100.0 },
        "type": "assistant",
        "agent": "build",
        "model": { "id": "m", "providerID": "p" },
        "content": [{
            "type": "tool",
            "id": "call_1",
            "name": "read",
            "executed": true,
            "state": {
                "status": "completed",
                "input": { "path": "src/workflow.rs" },
                "content": [{ "type": "text", "text": "file" }]
            },
            "time": { "created": 2000.0, "completed": 2100.0 }
        }],
        "finish": "stop"
    }))?;
    let mut state = parity_state()?;
    let generation = state.message_fetches.get("ses_child").copied().unwrap_or(0);
    update(
        &mut state,
        Msg::MessagesLoaded {
            generation,
            session_id: "ses_child".to_string(),
            messages: vec![message],
            cursor: None,
        },
    );

    let projection = state.workflow.projection();
    let implement = &projection.agents[1];
    assert_eq!(implement.prompt().as_deref(), Some("Do Implement"));
    let detail = state.workflow.detail(implement, &state.transcript);
    assert_eq!(detail.calls.len(), 1);
    assert_eq!(detail.calls[0].name, "read");
    assert_eq!(detail.calls[0].status, CallStatus::Ok);
    assert_eq!(detail.tasks.len(), 1);
    assert_eq!(detail.tasks[0].title, "write tests");
    assert_eq!(detail.tasks[0].state, RowState::Completed);

    assert_eq!(projection.agents[0].outcome().as_deref(), Some("surveyed"));
    Ok(())
}

fn definitions() -> Result<Vec<WorkflowDefinition>, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(json!([
        {
            "name": "review",
            "description": "Review the tree",
            "phases": [{ "title": "Plan" }, { "title": "Build" }],
            "source": "project",
            "path": ".plasma/workflows/review.ts"
        }
    ]))?)
}

#[test]
fn a_script_the_server_could_not_read_cannot_be_approved() -> Test {
    let mut state = parity_state()?;
    update(
        &mut state,
        Msg::WorkflowDefinitionsLoaded {
            session_id: "ses_1".to_string(),
            definitions: definitions()?,
        },
    );
    update(
        &mut state,
        Msg::WorkflowScriptFailed {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input: None,
            message: "workflow.definition.source failed".to_string(),
        },
    );
    assert!(matches!(
        state.workflow.dialog(),
        Some(WorkflowDialog::Approval(_))
    ));
    let effects = update(
        &mut state,
        Msg::WorkflowApproval {
            decision: ApprovalDecision::Always,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(state.workflow.dialog().is_none());
    Ok(())
}

#[test]
fn launch_consent_records_always_reasks_after_an_edit_and_can_be_revoked() -> Test {
    let mut state = parity_state()?;
    update(
        &mut state,
        Msg::WorkflowDefinitionsLoaded {
            session_id: "ses_1".to_string(),
            definitions: definitions()?,
        },
    );

    update(
        &mut state,
        Msg::WorkflowScriptLoaded {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input: None,
            script: "export default () => 1".to_string(),
        },
    );
    let dialog = match state.workflow.dialog() {
        Some(WorkflowDialog::Approval(dialog)) => dialog.clone(),
        _ => return Err("expected the approval dialog".into()),
    };
    assert_eq!(dialog.phases.len(), 2);
    assert_eq!(dialog.script.as_deref(), Some("export default () => 1"));
    assert_eq!(dialog.project, "/work/proj");

    let effects = update(
        &mut state,
        Msg::WorkflowApproval {
            decision: ApprovalDecision::Always,
        },
    );
    assert!(state.workflow.dialog().is_none());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::PersistApprovals(_)))
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::StartWorkflow { digest: Some(digest), .. }
            if *digest == plasma_tui_core::script_digest("export default () => 1")
    )));
    assert!(state.workflow.approvals().allows(
        "/work/proj",
        "review",
        &plasma_tui_core::script_digest("export default () => 1")
    ));

    // The same bytes launch without asking again.
    let effects = update(
        &mut state,
        Msg::WorkflowScriptLoaded {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input: None,
            script: "export default () => 1".to_string(),
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::StartWorkflow { .. }]));

    // An edited script re-asks.
    update(
        &mut state,
        Msg::WorkflowScriptLoaded {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input: None,
            script: "export default () => 2".to_string(),
        },
    );
    assert!(matches!(
        state.workflow.dialog(),
        Some(WorkflowDialog::Approval(_))
    ));
    update(
        &mut state,
        Msg::WorkflowApproval {
            decision: ApprovalDecision::Deny,
        },
    );
    assert!(state.workflow.dialog().is_none());

    // Revoking the old approval re-asks for the original bytes.
    let effects = update(
        &mut state,
        Msg::WorkflowRevoke {
            workflow: "review".to_string(),
        },
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::PersistApprovals(_)))
    );
    assert!(state.workflow.approvals().is_empty());
    update(
        &mut state,
        Msg::WorkflowScriptLoaded {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input: None,
            script: "export default () => 1".to_string(),
        },
    );
    assert!(matches!(
        state.workflow.dialog(),
        Some(WorkflowDialog::Approval(_))
    ));
    Ok(())
}

#[test]
fn the_save_dialog_slugs_the_name_and_carries_the_scope() -> Test {
    let mut state = parity_state()?;
    state.unsupported = plasma_tui_core::Unsupported(&[]);
    open(&mut state);
    update(&mut state, Msg::WorkflowSaveOpen);
    match state.workflow.dialog() {
        Some(WorkflowDialog::Save(dialog)) => assert_eq!(dialog.name, "review"),
        _ => return Err("expected the save dialog".into()),
    }
    for _ in 0.."review".len() {
        update(&mut state, Msg::WorkflowSaveBackspace);
    }
    for value in "Review Cards!".chars() {
        update(&mut state, Msg::WorkflowSaveName { value });
    }
    update(&mut state, Msg::WorkflowSaveScope);
    let effects = update(&mut state, Msg::WorkflowSaveSubmit);
    assert_eq!(
        effects,
        vec![Effect::SaveWorkflow {
            run_id: "wfr_1".to_string(),
            name: "review-cards".to_string(),
            scope: SaveScope::Personal,
        }]
    );
    Ok(())
}

#[test]
fn a_saved_workflow_is_refetched_and_slash_launch_carries_input_through_approval() -> Test {
    let mut state = parity_state()?;
    let saved: WorkflowDefinition = serde_json::from_value(json!({
        "name": "review-cards", "source": "project", "phases": [],
        "path": "/work/proj/.plasma/workflows/review-cards.js"
    }))?;
    let effects = update(&mut state, Msg::WorkflowSaved(Box::new(saved.clone())));
    assert_eq!(
        effects,
        vec![Effect::FetchWorkflowDefinitions {
            session_id: "ses_1".into()
        }]
    );
    update(
        &mut state,
        Msg::WorkflowDefinitionsLoaded {
            session_id: "ses_1".into(),
            definitions: vec![saved],
        },
    );
    let effects = common::submitted(&mut state, "/review-cards check the parser");
    let [
        Effect::ReadWorkflowScript {
            session_id,
            workflow,
            input,
        },
    ] = effects.as_slice()
    else {
        return Err(format!("expected the script to be read, got {effects:?}").into());
    };
    assert_eq!(workflow, "review-cards");
    assert_eq!(input.as_deref(), Some("check the parser"));
    assert_eq!(state.composer.outbox_len(), 0);
    let script = "export const meta = { name: 'review-cards', description: '' }\nreturn args";
    assert!(
        update(
            &mut state,
            Msg::WorkflowScriptLoaded {
                session_id: session_id.clone(),
                workflow: workflow.clone(),
                input: input.clone(),
                script: script.into(),
            }
        )
        .is_empty()
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Workflows));
    assert!(matches!(
        state.workflow.dialog(),
        Some(WorkflowDialog::Approval(_))
    ));
    let effects = update(
        &mut state,
        Msg::WorkflowApproval {
            decision: ApprovalDecision::Once,
        },
    );
    assert_eq!(
        effects,
        vec![Effect::StartWorkflow {
            session_id: "ses_1".into(),
            workflow: "review-cards".into(),
            input: Some("check the parser".into()),
            digest: Some(plasma_tui_core::script_digest(script)),
        }]
    );
    let effects = common::submitted(&mut state, "/review-cards");
    assert!(matches!(
        effects.as_slice(),
        [Effect::ReadWorkflowScript { input: None, .. }]
    ));
    Ok(())
}

fn script_run(state: &mut AppState, id: &str, status: &str, created: f64, updated: f64) -> Test {
    send_json(
        state,
        &format!("evt_run_{id}_{updated}"),
        "workflow.run.updated",
        updated,
        json!({
            "run": {
                "id": id, "sessionID": "ses_1", "workflow": id, "source": "dynamic",
                "status": status, "path": format!("/tmp/{id}.js"),
                "time": { "created": created, "updated": updated }
            }
        }),
    )?;
    Ok(())
}

fn script_step(state: &mut AppState, step: serde_json::Value) -> Test {
    let id = step["id"].as_str().unwrap_or_default().to_string();
    let updated = step["time"]["updated"].as_f64().unwrap_or_default();
    send_json(
        state,
        &format!("evt_{id}_{updated}"),
        "workflow.step.updated",
        updated,
        json!({ "step": step }),
    )?;
    Ok(())
}

fn agent_step(
    id: &str,
    index: u32,
    phase: Option<&str>,
    step_state: &str,
    started: Option<f64>,
    updated: f64,
) -> serde_json::Value {
    json!({
        "runID": "wfr_n", "id": id, "kind": "task", "title": id, "state": step_state,
        "attempt": 1, "index": index, "phase": phase,
        "time": { "created": 1000.0, "updated": updated, "started": started }
    })
}

#[test]
fn a_save_collision_stays_visible_until_the_name_changes() -> Test {
    let mut state = parity_state()?;
    state.unsupported = plasma_tui_core::Unsupported(&[]);
    open(&mut state);
    update(&mut state, Msg::WorkflowSaveOpen);
    let message = "workflow review already exists";
    update(
        &mut state,
        Msg::WorkflowActionFailed {
            message: message.into(),
        },
    );
    match state.workflow.dialog() {
        Some(WorkflowDialog::Save(dialog)) => assert_eq!(dialog.error.as_deref(), Some(message)),
        _ => return Err("expected the save dialog".into()),
    }
    update(&mut state, Msg::WorkflowSaveName { value: 's' });
    match state.workflow.dialog() {
        Some(WorkflowDialog::Save(dialog)) => assert!(dialog.error.is_none()),
        _ => return Err("expected the save dialog".into()),
    }
    Ok(())
}

#[test]
fn p_pauses_a_run_held_on_a_person() -> Test {
    let mut state = ready();
    script_run(&mut state, "wfr_n", "waiting", 1000.0, 1000.0)?;
    update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_n".to_string(),
        },
    );
    assert_eq!(
        update(&mut state, Msg::WorkflowPause),
        vec![Effect::PauseWorkflow {
            run_id: "wfr_n".to_string()
        }]
    );
    script_run(&mut state, "wfr_n", "paused", 1000.0, 2000.0)?;
    assert_eq!(
        update(&mut state, Msg::WorkflowPause),
        vec![Effect::ResumeWorkflow {
            run_id: "wfr_n".to_string()
        }]
    );
    Ok(())
}

#[test]
fn a_slow_detail_read_keeps_newer_steps() -> Test {
    let mut state = ready();
    script_run(&mut state, "wfr_n", "running", 1000.0, 1000.0)?;
    script_step(
        &mut state,
        agent_step("a1", 1, None, "completed", Some(1100.0), 5000.0),
    )?;
    script_step(
        &mut state,
        agent_step("a2", 2, None, "running", Some(1200.0), 5000.0),
    )?;
    let detail: plasma_protocol::WorkflowDetail = serde_json::from_value(json!({
        "run": {
            "id": "wfr_n", "sessionID": "ses_1", "workflow": "wfr_n", "source": "dynamic",
            "status": "running", "time": { "created": 1000.0, "updated": 1000.0 }
        },
        "steps": [agent_step("a1", 1, None, "running", Some(1100.0), 3000.0)]
    }))?;
    update(&mut state, Msg::WorkflowLoaded(Box::new(detail)));
    let projection = state.workflow.projection_for("wfr_n");
    let states: Vec<(&str, RowState)> = projection
        .agents
        .iter()
        .map(|agent| (agent.step_id.as_str(), agent.state))
        .collect();
    assert_eq!(
        states,
        vec![("a1", RowState::Completed), ("a2", RowState::Running)]
    );
    Ok(())
}
