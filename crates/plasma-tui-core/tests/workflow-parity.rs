//! R17–R19 parity: the live line, the workflow view's phases, agents and
//! cards, the stall and waiting facts, filters, stop and restart scope, saving
//! and launch consent.

mod common;

use common::{Test, ready, send_json};
use plasma_protocol::{LocationInfo, SessionMessage, WorkflowDefinition};
use plasma_tui_core::{
    AgentStatus, AppState, ApprovalDecision, CallStatus, Effect, LargeRunThresholds, Msg, Overlay,
    PhaseStatus, RowState, SaveScope, StatusFilter, WorkflowDialog, WorkflowLevel, update,
};
use serde_json::json;

#[test]
fn session_total_counts_cached_input_without_double_counting_reasoning() {
    let usage = plasma_tui_core::SessionUsage {
        tokens: plasma_protocol::TokenUsage {
            input: 100.0,
            output: 40.0,
            reasoning: 30.0,
            cache: plasma_protocol::TokenCache {
                read: 200.0,
                write: 50.0,
            },
        },
        ..Default::default()
    };
    assert_eq!(usage.total_tokens(), 390);
}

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
fn the_live_line_counts_done_agents_against_every_agent() -> Test {
    let state = parity_state()?;
    let live = state.workflow.live().ok_or("expected a live line")?;
    assert_eq!(state.workflow.projection().totals(), (1, 4));
    assert_eq!(live.agents_done, 1);
    assert_eq!(live.agents_total, 4);
    assert!(live.running);
    assert!(!live.failed);
    assert_eq!(live.started, 1000.0);
    Ok(())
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

#[test]
fn space_closes_the_view_and_its_list() -> Test {
    let mut state = parity_state()?;
    state.composer.set_draft("/workflows");
    update(&mut state, Msg::SubmitPrompt);
    open(&mut state);
    update(&mut state, Msg::WorkflowClose);
    assert!(state.workflow.view().is_none());
    assert_ne!(state.overlays.top(), Some(Overlay::Workflows));
    Ok(())
}

#[test]
fn inferred_phases_group_agents_and_unreached_phases_have_not_started() -> Test {
    let mut state = parity_state()?;
    send_json(
        &mut state,
        "evt_phase_ship",
        "workflow.step.updated",
        1000.0,
        json!({
            "step": {
                "runID": "wfr_1", "id": "step_phase_ship", "kind": "phase", "title": "Ship",
                "state": "pending", "attempt": 1, "time": { "created": 1000.0, "updated": 1000.0 }
            }
        }),
    )?;
    let projection = state.workflow.projection();
    let titles: Vec<&str> = projection
        .phases
        .iter()
        .map(|phase| phase.title.as_str())
        .collect();
    assert_eq!(titles, vec!["Plan", "Build", "Verify", "Ship"]);
    let summary: Vec<(PhaseStatus, u32, u32)> = projection
        .phases
        .iter()
        .map(|phase| (phase.status, phase.done, phase.total))
        .collect();
    assert_eq!(
        summary,
        vec![
            (PhaseStatus::Done, 1, 1),
            (PhaseStatus::Running, 0, 2),
            (PhaseStatus::Running, 0, 1),
            (PhaseStatus::NotStarted, 0, 0),
        ]
    );
    let statuses: Vec<AgentStatus> = projection
        .agents
        .iter()
        .map(|agent| agent.status(projection.active()))
        .collect();
    assert_eq!(
        statuses,
        vec![
            AgentStatus::Done,
            AgentStatus::Running,
            AgentStatus::Running,
            AgentStatus::Queued
        ]
    );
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
        vec!["Plan", "Build", "Review", "Ship", "Phase 0", "Extra"]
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
fn a_large_run_warns_at_the_threshold_and_clears_below_it() -> Test {
    let mut state = parity_state()?;
    state.workflow.set_thresholds(LargeRunThresholds {
        agents: 4,
        tokens: 0,
    });
    let live = state.workflow.live().ok_or("expected a live line")?;
    let warning = live.warning.clone().ok_or("expected a warning")?;
    assert!(warning.contains("4 agents"));
    assert!(warning.contains("large run"));

    state.workflow.set_thresholds(LargeRunThresholds::default());
    assert!(
        state
            .workflow
            .live()
            .is_some_and(|live| live.warning.is_none())
    );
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
fn an_attempt_restarted_after_a_stall_keeps_the_reason() -> Test {
    let mut state = parity_state()?;
    // After a watchdog restart the server clears `stalled` and reports the
    // replaced stall as `stallRestarted`.
    send_json(
        &mut state,
        "evt_task_b1_restarted",
        "task.updated",
        3500.0,
        json!({
            "task": {
                "id": "tsk_b1",
                "title": "Implement",
                "parentID": "ses_1",
                "sessionID": "ses_child",
                "status": "running",
                "dependencies": [],
                "background": true,
                "agent": "build",
                "workflow": { "runID": "wfr_1", "stepID": "step_b1" },
                "usage": {
                    "cost": 0.5,
                    "tokens": { "input": 700, "output": 300, "reasoning": 0, "cache": { "read": 0, "write": 0 } }
                },
                "attempt": 2,
                "stallRestarted": true,
                "time": { "created": 1600.0, "updated": 3500.0, "started": 1600.0 }
            }
        }),
    )?;
    let projection = state.workflow.projection();
    assert_eq!(
        projection.agents[1].attempt_note().as_deref(),
        Some("attempt 2 (stalled)")
    );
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
fn stopping_from_the_list_cancels_the_selected_run() -> Test {
    let mut state = parity_state()?;
    let effects = update(
        &mut state,
        Msg::WorkflowStop {
            run_id: Some("wfr_1".to_string()),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::CancelWorkflow {
            run_id: "wfr_1".to_string()
        }]
    );
    let effects = update(&mut state, Msg::WorkflowStop { run_id: None });
    assert_eq!(
        effects,
        vec![Effect::CancelWorkflow {
            run_id: "wfr_1".to_string()
        }],
        "the current run is the fallback"
    );
    Ok(())
}

#[test]
fn the_workflows_command_opens_a_list_across_sessions() -> Test {
    let mut state = parity_state()?;
    state.composer.set_draft("/workflows");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.overlays.top(), Some(Overlay::Workflows));
    assert!(effects.contains(&Effect::FetchWorkflowRecent));

    let other: plasma_protocol::WorkflowRun = serde_json::from_value(json!({
        "id": "wfr_other",
        "sessionID": "ses_2",
        "workflow": "deliver",
        "source": "project",
        "status": "running",
        "projection": { "agents": 2, "tokens": 10, "projectedTokens": 20 },
        "time": { "created": 2000.0, "updated": 4000.0 }
    }))?;
    update(&mut state, Msg::WorkflowRecentLoaded(vec![other]));
    let rows = plasma_tui_core::rows(&state, Overlay::Workflows, "");
    let titles: Vec<&str> = rows.items().iter().map(|row| row.title.as_str()).collect();
    assert!(titles.contains(&"review"));
    assert!(titles.contains(&"deliver"));
    let deliver = rows
        .items()
        .iter()
        .find(|row| row.title == "deliver")
        .ok_or("the other run")?;
    assert!(
        deliver
            .detail
            .as_deref()
            .is_some_and(|detail| detail.ends_with("2 agents")),
        "{:?}",
        deliver.detail
    );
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
fn the_script_digest_is_sha256_and_an_old_short_digest_never_approves() -> Test {
    assert_eq!(
        plasma_tui_core::script_digest("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let mut approvals = plasma_tui_core::Approvals::default();
    approvals.grant("/work/proj", "review", "a1b2c3d4e5f60718");
    assert!(!approvals.allows(
        "/work/proj",
        "review",
        &plasma_tui_core::script_digest("export default () => 1")
    ));
    Ok(())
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
            script: "export default () => 1".to_string(),
        },
    );
    assert!(state.workflow.dialog().is_none());
    assert_eq!(
        effects,
        vec![Effect::StartWorkflow {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input: None,
            digest: Some(plasma_tui_core::script_digest("export default () => 1")),
        }]
    );

    // An edited script re-asks.
    update(
        &mut state,
        Msg::WorkflowScriptLoaded {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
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
            overwrite: false,
        }]
    );
    Ok(())
}

#[test]
fn a_run_without_a_script_has_nothing_to_save() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_run_builtin",
        "workflow.run.updated",
        1000.0,
        json!({
            "run": {
                "id": "wfr_b", "sessionID": "ses_1", "workflow": "ultra", "source": "builtin",
                "status": "running", "time": { "created": 1000.0, "updated": 1000.0 }
            }
        }),
    )?;
    update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_b".to_string(),
        },
    );
    update(&mut state, Msg::WorkflowSaveOpen);
    assert!(state.workflow.dialog().is_none());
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

fn phase_titles(state: &AppState) -> Vec<(String, Vec<String>)> {
    let projection = state.workflow.projection_for("wfr_n");
    projection
        .phases
        .iter()
        .map(|phase| {
            (
                phase.title.clone(),
                phase
                    .agents
                    .iter()
                    .map(|index| projection.agents[*index].step_id.clone())
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn declared_phases_never_hide_agents_a_script_ran_outside_any_phase() -> Test {
    let mut state = ready();
    script_run(&mut state, "wfr_n", "running", 1000.0, 1000.0)?;
    for (id, title) in [("p1", "Plan"), ("p2", "Build")] {
        script_step(
            &mut state,
            json!({
                "runID": "wfr_n", "id": id, "kind": "phase", "title": title, "state": "pending",
                "attempt": 1, "time": { "created": 1000.0, "updated": 1000.0 }
            }),
        )?;
    }
    script_step(
        &mut state,
        agent_step("a1", 1, None, "running", Some(1100.0), 1100.0),
    )?;
    script_step(
        &mut state,
        agent_step("a2", 2, None, "completed", Some(1100.0), 1200.0),
    )?;
    assert_eq!(
        phase_titles(&state),
        vec![
            ("Plan".to_string(), vec![]),
            ("Build".to_string(), vec![]),
            (
                "Agents".to_string(),
                vec!["a1".to_string(), "a2".to_string()]
            ),
        ]
    );

    script_step(
        &mut state,
        agent_step("a3", 3, Some("Build"), "pending", None, 1300.0),
    )?;
    let queued = phase_titles(&state);
    script_step(
        &mut state,
        agent_step("a3", 3, Some("Build"), "running", Some(1400.0), 1400.0),
    )?;
    assert_eq!(phase_titles(&state), queued, "starting keeps the phase");
    assert_eq!(
        queued,
        vec![
            ("Plan".to_string(), vec![]),
            ("Build".to_string(), vec!["a3".to_string()]),
            (
                "Phase 0".to_string(),
                vec!["a1".to_string(), "a2".to_string()]
            ),
        ]
    );
    Ok(())
}

#[test]
fn moving_between_cards_reads_the_next_agents_transcript() -> Test {
    let mut state = parity_state()?;
    open(&mut state);
    update(&mut state, Msg::WorkflowMove { delta: 1 });
    update(&mut state, Msg::WorkflowDrill);
    update(&mut state, Msg::WorkflowDrill);
    let effects = update(&mut state, Msg::WorkflowMove { delta: 1 });
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::FetchMessages { session_id, .. }] if session_id == "ses_child2"
        ),
        "{effects:?}"
    );
    assert!(update(&mut state, Msg::WorkflowMove { delta: 1 }).is_empty());
    Ok(())
}

#[test]
fn a_resumed_agent_waiting_for_a_slot_is_queued_despite_its_old_task() -> Test {
    let mut state = parity_state()?;
    send_json(
        &mut state,
        "evt_step_b1_requeued",
        "workflow.step.updated",
        4000.0,
        json!({
            "step": {
                "runID": "wfr_1", "id": "step_b1", "kind": "task", "title": "Implement",
                "state": "pending", "attempt": 2, "taskID": "tsk_b1",
                "time": { "created": 1000.0, "updated": 4000.0 }
            }
        }),
    )?;
    let projection = state.workflow.projection();
    let agent = projection
        .agents
        .iter()
        .find(|agent| agent.step_id == "step_b1")
        .ok_or("expected step_b1")?;
    assert_eq!(agent.status(true), AgentStatus::Queued);
    assert_eq!(agent.duration(AgentStatus::Queued, 9000.0), None);
    Ok(())
}

#[test]
fn a_save_collision_arms_an_overwrite_until_the_name_changes() -> Test {
    let mut state = ready();
    state.unsupported = plasma_tui_core::Unsupported(&[]);
    script_run(&mut state, "wfr_n", "completed", 1000.0, 1000.0)?;
    update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_n".to_string(),
        },
    );
    update(&mut state, Msg::WorkflowSaveOpen);
    match state.workflow.dialog() {
        Some(WorkflowDialog::Save(dialog)) => assert_eq!(dialog.extension, ".js"),
        _ => return Err("expected the save dialog".into()),
    }
    update(
        &mut state,
        Msg::WorkflowActionFailed {
            message: "Dynamic workflow \"wfr_n\" already exists at /work/.plasma/workflows/wfr_n.js. Use a different name or overwrite.".to_string(),
        },
    );
    match state.workflow.dialog() {
        Some(WorkflowDialog::Save(dialog)) => {
            assert!(dialog.overwrite);
            assert_eq!(
                dialog.error.as_deref(),
                Some(
                    "/work/.plasma/workflows/wfr_n.js already exists. Press Enter again to overwrite, or change the name."
                )
            );
        }
        _ => return Err("expected the save dialog".into()),
    }
    assert!(matches!(
        update(&mut state, Msg::WorkflowSaveSubmit).as_slice(),
        [Effect::SaveWorkflow {
            overwrite: true,
            ..
        }]
    ));
    update(&mut state, Msg::WorkflowSaveName { value: 'x' });
    assert!(matches!(
        update(&mut state, Msg::WorkflowSaveSubmit).as_slice(),
        [Effect::SaveWorkflow {
            overwrite: false,
            ..
        }]
    ));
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
fn the_list_orders_runs_by_start_so_updates_never_reorder_it() -> Test {
    let mut state = ready();
    script_run(&mut state, "wfr_old", "running", 1000.0, 1000.0)?;
    script_run(&mut state, "wfr_new", "running", 2000.0, 2000.0)?;
    script_run(&mut state, "wfr_old", "running", 1000.0, 9000.0)?;
    let order: Vec<&str> = state.workflow.runs().map(|run| run.id.as_str()).collect();
    assert_eq!(order, vec!["wfr_new", "wfr_old"]);
    Ok(())
}

#[test]
fn restart_targets_only_a_running_agent() -> Test {
    let mut state = parity_state()?;
    open(&mut state);
    update(&mut state, Msg::WorkflowDrill);
    assert_eq!(
        state.workflow.selected_agent().map(|agent| agent.step_id),
        Some("step_a1".to_string())
    );
    assert!(update(&mut state, Msg::WorkflowRestart).is_empty());
    Ok(())
}

#[test]
fn a_step_without_a_loaded_task_still_restarts_by_its_task_id() -> Test {
    let mut state = ready();
    script_run(&mut state, "wfr_n", "running", 1000.0, 1000.0)?;
    let mut step = agent_step("a1", 1, Some("Plan"), "running", Some(1100.0), 1100.0);
    step["taskID"] = json!("tsk_far");
    script_step(&mut state, step)?;
    update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_n".to_string(),
        },
    );
    update(&mut state, Msg::WorkflowDrill);
    assert_eq!(
        update(&mut state, Msg::WorkflowRestart),
        vec![Effect::RestartTask {
            task_id: "tsk_far".to_string()
        }]
    );
    Ok(())
}

#[test]
fn opening_another_sessions_run_reads_its_tasks() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_run_far",
        "workflow.run.updated",
        1000.0,
        json!({
            "run": {
                "id": "wfr_far", "sessionID": "ses_far", "workflow": "far", "source": "dynamic",
                "status": "running", "time": { "created": 1000.0, "updated": 1000.0 }
            }
        }),
    )?;
    let effects = update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_far".to_string(),
        },
    );
    assert!(effects.contains(&Effect::FetchTasks {
        session_id: "ses_far".to_string()
    }));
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

#[test]
fn the_live_line_clock_stops_while_the_run_is_paused() -> Test {
    let mut state = ready();
    script_run(&mut state, "wfr_n", "running", 1000.0, 1000.0)?;
    script_step(
        &mut state,
        agent_step("a1", 1, None, "running", Some(1100.0), 1100.0),
    )?;
    assert_eq!(state.workflow.live().and_then(|live| live.ended), None);
    script_run(&mut state, "wfr_n", "paused", 1000.0, 4000.0)?;
    assert_eq!(
        state.workflow.live().and_then(|live| live.ended),
        Some(4000.0)
    );
    Ok(())
}
