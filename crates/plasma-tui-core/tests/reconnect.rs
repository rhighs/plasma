//! Reconnect: frozen timers, one notice, cleared live line and refetch.

mod common;

use common::{Test, event, fixture_events, form, permission, ready, send, session_info};
use plasma_protocol::{TaskInfo, TaskStatus};
use plasma_tui_core::{
    AppState, BlockKind, CONNECTION_LOST, ConnectionStatus, Effect, MessageKind, Msg, SERVER_GONE,
    update,
};
use serde_json::json;

fn notices(state: &AppState) -> usize {
    state
        .transcript
        .messages("ses_1")
        .iter()
        .filter(|message| {
            matches!(&message.kind, MessageKind::Notice { text } if text == CONNECTION_LOST)
        })
        .count()
}

fn replay_workflow(state: &mut AppState) -> Test {
    for event in fixture_events("workflow.jsonl")? {
        if event.event_type == "workflow.run.updated"
            || event.event_type == "workflow.step.updated"
            || event.event_type == "task.updated"
        {
            send(state, event);
        }
    }
    Ok(())
}

#[test]
fn reconnect_refreshes_a_resumed_child_while_parent_remains_selected() -> Test {
    let mut state = ready();
    let pending = json!({
        "id": "tsk_resume", "title": "attached work", "kind": "resumed",
        "parentID": "ses_1", "sessionID": "ses_2", "status": "pending",
        "dependencies": [], "background": true,
        "time": { "created": 1_050.0, "updated": 1_050.0 }
    });
    send(
        &mut state,
        event(
            "evt_resume",
            "task.updated",
            1_050.0,
            json!({ "task": pending }),
        )?,
    );
    assert_eq!(
        state.workflow.task("tsk_resume").map(|task| task.status),
        Some(TaskStatus::Pending)
    );
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: None,
        },
    );
    let effects = update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    assert!(effects.contains(&Effect::FetchTasks {
        session_id: "ses_1".into()
    }));
    let stale: TaskInfo = serde_json::from_value(pending)?;
    let mut blocked = stale.clone();
    blocked.status = TaskStatus::Blocked;
    blocked.time.updated = 1_051.0;
    blocked.error = Some("waiting for the session's current work".into());
    for task in [blocked.clone(), stale] {
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![task],
            },
        );
        let visible = state
            .workflow
            .task("tsk_resume")
            .ok_or("missing resumed task")?;
        assert_eq!(visible.status, TaskStatus::Blocked);
        assert_eq!(visible.time.updated, blocked.time.updated);
        assert_eq!(visible.error, blocked.error);
    }
    assert_eq!(state.active_session(), Some("ses_1"));
    Ok(())
}

fn task(id: &str, parent: &str, child: &str) -> Result<TaskInfo, serde_json::Error> {
    serde_json::from_value(json!({
        "id": id, "title": child, "parentID": parent, "sessionID": child,
        "status": "running", "dependencies": [], "background": true,
        "time": { "created": 1_000.0, "updated": 1_000.0 }
    }))
}

fn tasks_loaded(state: &mut AppState, session_id: &str, tasks: Vec<TaskInfo>) -> Vec<Effect> {
    update(
        state,
        Msg::TasksLoaded {
            session_id: session_id.into(),
            tasks,
        },
    )
}

fn fetch_tasks(session_id: &str) -> Effect {
    Effect::FetchTasks {
        session_id: session_id.into(),
    }
}

#[test]
fn reset_in_a_nested_child_refreshes_ancestor_task_lists() -> Test {
    let mut state = ready();
    let branch = task("tsk_branch", "ses_1", "ses_branch")?;
    let child = task("tsk_child", "ses_branch", "ses_child")?;
    let mut sibling = task("tsk_sibling", "ses_1", "ses_sibling")?;
    tasks_loaded(&mut state, "ses_1", vec![branch.clone(), sibling.clone()]);
    tasks_loaded(&mut state, "ses_branch", vec![child]);
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_child".into(),
        },
    );

    let effects = send(
        &mut state,
        event("client-reset:1", "stream.reset", 2_000.0, json!(null))?,
    );
    for id in ["ses_child", "ses_branch", "ses_1"] {
        assert!(effects.contains(&fetch_tasks(id)), "missing read of {id}");
    }
    sibling.status = TaskStatus::Completed;
    sibling.time.updated = 2_000.0;
    tasks_loaded(&mut state, "ses_1", vec![branch, sibling]);
    assert_eq!(
        state.workflow.task("tsk_sibling").map(|task| task.status),
        Some(TaskStatus::Completed)
    );
    assert_eq!(state.active_session(), Some("ses_child"));
    Ok(())
}

#[test]
fn opening_an_unseen_child_discovers_its_ancestor_task_lists() -> Test {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_child".into(),
        },
    );
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );

    for (id, parent) in [("ses_child", "ses_branch"), ("ses_branch", "ses_1")] {
        let effects = update(
            &mut state,
            Msg::SessionLoaded(Box::new(session_info(id, Some(parent), id, 1_000.0, 0.0)?)),
        );
        assert!(
            effects.contains(&fetch_tasks(parent)),
            "missing read of {parent}"
        );
        assert!(effects.contains(&Effect::FetchSession {
            session_id: parent.into(),
        }));
    }
    let effects = tasks_loaded(
        &mut state,
        "ses_1",
        vec![task("tsk_sibling", "ses_1", "ses_sibling")?],
    );
    assert!(effects.contains(&fetch_tasks("ses_sibling")));
    assert_eq!(state.active_session(), Some("ses_child"));
    Ok(())
}

#[test]
fn a_nested_task_listing_loads_pending_requests_from_descendants() -> Test {
    let mut state = ready();
    let effects = tasks_loaded(
        &mut state,
        "ses_1",
        vec![task("tsk_child", "ses_1", "ses_child")?],
    );
    assert!(effects.contains(&fetch_tasks("ses_child")));
    let effects = tasks_loaded(
        &mut state,
        "ses_child",
        vec![task("tsk_leaf", "ses_child", "ses_leaf")?],
    );
    let generation = state.requests.generation();
    assert!(effects.contains(&Effect::FetchPermissions {
        session_id: "ses_leaf".into(),
        generation,
    }));
    assert!(effects.contains(&Effect::FetchForms {
        session_id: "ses_leaf".into(),
        generation,
    }));
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_leaf".into(),
            requests: vec![permission("per_leaf", "ses_leaf", "read", &[])?],
            generation,
        },
    );
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_leaf".into(),
            forms: vec![form(
                "frm_leaf",
                "ses_leaf",
                "Name",
                json!({ "type": "string", "key": "name", "title": "Name" }),
            )?],
            generation,
        },
    );
    let scope = state.request_scope();
    assert_eq!(
        state
            .requests
            .permission_in(&scope)
            .map(|req| req.id.as_str()),
        Some("per_leaf")
    );
    assert_eq!(
        state.requests.form_in(&scope).map(|form| form.id.as_str()),
        Some("frm_leaf")
    );
    Ok(())
}

#[test]
fn refreshing_sibling_task_lists_leaves_their_requests_out_of_scope() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_child".into(),
        },
    );
    let effects = tasks_loaded(
        &mut state,
        "ses_1",
        vec![
            task("tsk_child", "ses_1", "ses_child")?,
            task("tsk_sibling", "ses_1", "ses_sibling")?,
        ],
    );
    assert_effects(
        effects,
        [
            fetch_tasks("ses_sibling"),
            Effect::FetchSession {
                session_id: "ses_1".into(),
            },
        ],
    );
    Ok(())
}

fn assert_effects(mut actual: Vec<Effect>, expected: impl IntoIterator<Item = Effect>) {
    for effect in expected {
        let index = actual.iter().position(|candidate| *candidate == effect);
        assert!(index.is_some(), "missing {effect:?}; remaining: {actual:?}");
        let Some(index) = index else {
            return;
        };
        actual.swap_remove(index);
    }
    assert!(actual.is_empty(), "unexpected effects: {actual:?}");
}

fn queue_reads(session: &str, generation: u64) -> [Effect; 2] {
    [
        Effect::FetchPermissions {
            session_id: session.into(),
            generation,
        },
        Effect::FetchForms {
            session_id: session.into(),
            generation,
        },
    ]
}

fn hinted_branch() -> Result<plasma_protocol::SessionInfo, Box<dyn std::error::Error>> {
    let mut info = session_info("ses_branch", Some("ses_old"), "branch", 1.0, 0.0)?;
    info.resumed_parent_id = Some("ses_1".into());
    Ok(info)
}

#[test]
fn terminal_event_for_old_parent_preserves_new_tree_attachment() -> Test {
    let mut state = ready();
    let leaf = task("tsk_leaf", "ses_branch", "ses_leaf")?;
    tasks_loaded(&mut state, "ses_branch", vec![leaf]);
    update(&mut state, Msg::SessionsLoaded(vec![hinted_branch()?]));
    assert_eq!(state.request_scope(), ["ses_1", "ses_branch", "ses_leaf"]);

    let effects = send(
        &mut state,
        event(
            "evt_old_terminal",
            "task.updated",
            2_000.0,
            json!({
                "task": {
                    "id": "tsk_old", "title": "branch", "kind": "resumed",
                    "parentID": "ses_old", "sessionID": "ses_branch",
                    "status": "completed", "dependencies": [], "background": true,
                    "time": { "created": 1_000.0, "updated": 2_000.0 }
                }
            }),
        )?,
    );
    assert_effects(effects, []);
    assert_eq!(state.request_scope(), ["ses_1", "ses_branch", "ses_leaf"]);
    Ok(())
}

#[test]
fn delayed_tree_cannot_revive_branch_removed_by_empty_listing() -> Test {
    let mut state = ready();
    let branch = hinted_branch()?;
    let leaf = task("tsk_leaf", "ses_branch", "ses_leaf")?;
    tasks_loaded(&mut state, "ses_branch", vec![leaf]);
    let generation = state.requests.generation();
    let effects = update(&mut state, Msg::SessionsLoaded(vec![branch.clone()]));
    assert_effects(effects, queue_reads("ses_leaf", generation));

    // Settle the reads so deduplication cannot hide a bad scope restoration.
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_leaf".into(),
            generation,
            requests: vec![],
        },
    );
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_leaf".into(),
            generation,
            forms: vec![],
        },
    );

    assert_effects(tasks_loaded(&mut state, "ses_1", vec![]), []);
    assert_eq!(state.request_scope(), ["ses_1"]);
    assert_effects(update(&mut state, Msg::SessionsLoaded(vec![branch])), []);
    assert_eq!(state.request_scope(), ["ses_1"]);

    let mut resumed = task("tsk_new", "ses_1", "ses_branch")?;
    resumed.kind = Some("resumed".into());
    let effects = tasks_loaded(&mut state, "ses_1", vec![resumed]);
    assert_effects(
        effects,
        queue_reads("ses_branch", generation)
            .into_iter()
            .chain(queue_reads("ses_leaf", generation)),
    );
    assert_eq!(state.request_scope(), ["ses_1", "ses_branch", "ses_leaf"]);
    Ok(())
}

#[test]
fn stale_queue_reads_do_not_retry_for_a_detached_leaf() -> Test {
    stale_leaf_queue_reads(true)
}

#[test]
fn stale_queue_reads_retry_for_an_attached_leaf() -> Test {
    stale_leaf_queue_reads(false)
}

fn stale_leaf_queue_reads(detach: bool) -> Test {
    let mut state = ready();
    let leaf = task("tsk_leaf", "ses_branch", "ses_leaf")?;
    tasks_loaded(&mut state, "ses_branch", vec![leaf]);
    let generation = state.requests.generation();
    assert_effects(
        update(&mut state, Msg::SessionsLoaded(vec![hinted_branch()?])),
        queue_reads("ses_leaf", generation),
    );
    assert_eq!(state.request_scope(), ["ses_1", "ses_branch", "ses_leaf"]);

    if detach {
        assert_effects(tasks_loaded(&mut state, "ses_1", vec![]), []);
        assert_eq!(state.request_scope(), ["ses_1"]);
    }

    // Make both in-flight reads stale without issuing new reads for the leaf.
    send(
        &mut state,
        event(
            "evt_parent_permission",
            "permission.asked",
            2_000.0,
            json!({
                "id": "per_parent",
                "sessionID": "ses_1",
                "action": "read",
                "resources": []
            }),
        )?,
    );
    let retry_generation = state.requests.generation();
    assert_ne!(generation, retry_generation);

    let completions = [
        Msg::PermissionsLoaded {
            session_id: "ses_leaf".into(),
            generation,
            requests: vec![],
        },
        Msg::FormsLoaded {
            session_id: "ses_leaf".into(),
            generation,
            forms: vec![],
        },
    ];
    for (completion, retry) in completions
        .into_iter()
        .zip(queue_reads("ses_leaf", retry_generation))
    {
        assert_effects(update(&mut state, completion), (!detach).then_some(retry));
    }
    Ok(())
}

#[test]
fn tree_and_task_responses_share_pending_queue_reads_until_they_settle() -> Test {
    let mut state = ready();
    let leaf = task("tsk_leaf", "ses_branch", "ses_leaf")?;
    assert_effects(
        tasks_loaded(&mut state, "ses_branch", vec![leaf.clone()]),
        [fetch_tasks("ses_leaf")],
    );
    let generation = state.requests.generation();
    assert_effects(
        update(&mut state, Msg::SessionsLoaded(vec![hinted_branch()?])),
        queue_reads("ses_leaf", generation),
    );
    assert_effects(
        tasks_loaded(&mut state, "ses_branch", vec![leaf.clone()]),
        [],
    );

    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_leaf".into(),
            generation,
            requests: vec![],
        },
    );
    let [permissions, _] = queue_reads("ses_leaf", generation);
    assert_effects(
        tasks_loaded(&mut state, "ses_branch", vec![leaf.clone()]),
        [permissions],
    );
    for forms in [false, true] {
        update(
            &mut state,
            Msg::QueueReadFailed {
                session_id: "ses_leaf".into(),
                generation,
                forms,
                retryable: false,
            },
        );
    }
    assert_effects(
        tasks_loaded(&mut state, "ses_branch", vec![leaf]),
        queue_reads("ses_leaf", generation),
    );
    Ok(())
}

#[test]
fn branch_response_before_attachment_reconciles_newly_visible_queues() -> Test {
    let mut state = ready();
    state
        .sessions
        .insert(&session_info("ses_view", Some("ses_1"), "view", 1.0, 0.0)?);
    let effects = update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_view".into(),
        },
    );
    assert!(effects.contains(&fetch_tasks("ses_view")));
    assert!(effects.contains(&fetch_tasks("ses_1")));

    let effects = tasks_loaded(
        &mut state,
        "ses_1",
        vec![task("tsk_branch", "ses_1", "ses_branch")?],
    );
    assert!(effects.contains(&fetch_tasks("ses_branch")));
    let effects = tasks_loaded(
        &mut state,
        "ses_branch",
        vec![task("tsk_leaf", "ses_branch", "ses_leaf")?],
    );
    assert!(effects.contains(&fetch_tasks("ses_leaf")));
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::FetchPermissions { .. } | Effect::FetchForms { .. }
    )));
    assert_eq!(state.request_scope(), vec!["ses_view"]);

    let mut resumed = task("tsk_resume", "ses_view", "ses_branch")?;
    resumed.kind = Some("resumed".into());
    let effects = tasks_loaded(&mut state, "ses_view", vec![resumed]);
    let generation = state.requests.generation();
    for id in ["ses_branch", "ses_leaf"] {
        for expected in [
            Effect::FetchPermissions {
                session_id: id.into(),
                generation,
            },
            Effect::FetchForms {
                session_id: id.into(),
                generation,
            },
        ] {
            assert_eq!(
                effects.iter().filter(|effect| **effect == expected).count(),
                1
            );
        }
        assert!(!effects.contains(&fetch_tasks(id)));
    }
    assert_eq!(
        state.request_scope(),
        vec!["ses_view", "ses_branch", "ses_leaf"]
    );
    Ok(())
}

#[test]
fn reverse_resume_does_not_reread_a_branch_twice_in_one_refresh() -> Test {
    let mut state = ready();
    let branch = task("tsk_branch", "ses_1", "ses_branch")?;
    let mut old = task("tsk_old", "ses_branch", "ses_other")?;
    old.kind = Some("resumed".into());
    old.status = TaskStatus::Completed;
    let mut reverse = task("tsk_reverse", "ses_other", "ses_branch")?;
    reverse.kind = Some("resumed".into());
    reverse.time.updated = 2_000.0;
    tasks_loaded(&mut state, "ses_other", vec![reverse.clone()]);
    state
        .sessions
        .insert(&session_info("ses_view", Some("ses_1"), "view", 1.0, 0.0)?);

    for _ in 0..2 {
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "ses_view".into(),
            },
        );
        assert!(
            tasks_loaded(&mut state, "ses_1", vec![branch.clone()])
                .contains(&fetch_tasks("ses_branch"))
        );
        assert!(
            tasks_loaded(&mut state, "ses_branch", vec![old.clone()])
                .contains(&fetch_tasks("ses_other"))
        );
        assert!(
            !tasks_loaded(&mut state, "ses_other", vec![reverse.clone()])
                .contains(&fetch_tasks("ses_branch"))
        );
    }
    Ok(())
}

#[test]
fn detaching_a_resumed_session_excludes_its_descendants_from_requests() -> Test {
    let mut state = ready();
    let mut resumed = task("tsk_resume", "ses_1", "ses_branch")?;
    resumed.kind = Some("resumed".into());
    tasks_loaded(&mut state, "ses_1", vec![resumed.clone()]);
    let child = task("tsk_child", "ses_branch", "ses_leaf")?;
    tasks_loaded(&mut state, "ses_branch", vec![child.clone()]);
    state
        .requests
        .queue_permission(permission("per_leaf", "ses_leaf", "read", &[])?);
    assert!(
        state
            .requests
            .permission_in(&state.request_scope())
            .is_some()
    );

    resumed.status = TaskStatus::Completed;
    resumed.time.updated = 2_000.0;
    tasks_loaded(&mut state, "ses_1", vec![resumed]);
    assert_eq!(state.request_scope(), vec!["ses_1"]);
    assert!(
        state
            .requests
            .permission_in(&state.request_scope())
            .is_none()
    );
    let effects = tasks_loaded(&mut state, "ses_branch", vec![child]);
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::FetchPermissions { .. } | Effect::FetchForms { .. }
    )));
    Ok(())
}

#[test]
fn a_stale_running_snapshot_does_not_fetch_requests_after_a_terminal_event() -> Test {
    let mut state = ready();
    let running = task("tsk_child", "ses_1", "ses_child")?;
    send(
        &mut state,
        event(
            "evt_terminal",
            "task.updated",
            2_000.0,
            json!({
                "task": {
                    "id": "tsk_child", "title": "ses_child", "parentID": "ses_1", "sessionID": "ses_child",
                    "status": "completed", "dependencies": [], "background": true,
                    "time": { "created": 1_000.0, "updated": 2_000.0 }
                }
            }),
        )?,
    );

    assert!(tasks_loaded(&mut state, "ses_1", vec![running]).is_empty());
    Ok(())
}

#[test]
fn opening_a_summary_only_attachment_refreshes_its_attached_ancestry() -> Test {
    let mut state = ready();
    let mut child = session_info("ses_child", Some("ses_original"), "child", 1.0, 0.0)?;
    child.resumed_parent_id = Some("ses_1".into());
    let parent = session_info("ses_1", Some("ses_root"), "parent", 1.0, 0.0)?;
    update(&mut state, Msg::SessionsLoaded(vec![child.clone(), parent]));
    assert!(state.request_scope().iter().any(|id| id == "ses_child"));

    let effects = update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_child".into(),
        },
    );
    assert!(effects.contains(&fetch_tasks("ses_1")));
    assert!(effects.contains(&fetch_tasks("ses_root")));
    assert!(!effects.contains(&fetch_tasks("ses_original")));

    child.resumed_parent_id = None;
    let effects = update(&mut state, Msg::SessionLoaded(Box::new(child)));
    assert!(!effects.contains(&fetch_tasks("ses_original")));
    assert!(state.transcript_scope().iter().any(|id| id == "ses_1"));
    Ok(())
}

#[test]
fn a_task_read_that_discovers_detach_restores_original_ancestry() -> Test {
    let mut state = ready();
    let mut info = session_info("ses_child", Some("ses_original"), "child", 1.0, 0.0)?;
    info.resumed_parent_id = Some("ses_1".into());
    update(&mut state, Msg::SessionsLoaded(vec![info.clone()]));
    let mut resumed = task("tsk_resume", "ses_1", "ses_child")?;
    resumed.kind = Some("resumed".into());
    let select = || Msg::SelectSession {
        session_id: "ses_child".into(),
    };
    assert!(update(&mut state, select()).contains(&fetch_tasks("ses_1")));

    resumed.status = TaskStatus::Completed;
    resumed.time.updated = 2_000.0;
    let effects = tasks_loaded(&mut state, "ses_1", vec![resumed]);
    assert!(effects.contains(&fetch_tasks("ses_original")));
    assert!(
        state
            .sessions
            .get("ses_child")
            .is_some_and(|s| s.resumed_parent_id.is_none())
    );
    update(&mut state, Msg::SessionsLoaded(vec![info]));
    let effects = update(&mut state, select());
    assert!(effects.contains(&fetch_tasks("ses_original")));
    assert!(!effects.contains(&fetch_tasks("ses_1")));
    Ok(())
}

#[test]
fn reconnect_freezes_timers_clears_live_and_refetches() -> Test {
    let mut state = ready();
    replay_workflow(&mut state)?;
    assert!(state.workflow.live().is_some());
    update(&mut state, Msg::Tick { now: 6000.0 });
    let before = state.elapsed_ms(1000.0);
    assert_eq!(before, 5000.0);

    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: Some("stream closed".to_string()),
        },
    );
    assert!(state.workflow.live().is_none());
    assert_eq!(state.connection.frozen_at(), Some(6000.0));
    assert_eq!(notices(&state), 1);

    // Ticks while disconnected do not move any timer.
    update(&mut state, Msg::Tick { now: 9000.0 });
    assert_eq!(state.elapsed_ms(1000.0), 5000.0);

    // The second half of a reconnect (reconnecting -> disconnected) does not
    // add another notice.
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Disconnected,
            attempt: 2,
            error: Some("stream closed".to_string()),
        },
    );
    assert_eq!(notices(&state), 1);

    let effects = update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    assert_eq!(
        effects,
        vec![
            Effect::FetchSession {
                session_id: "ses_1".to_string()
            },
            Effect::FetchMessages {
                generation: 2,
                session_id: "ses_1".to_string(),
                limit: 200,
                cursor: None
            },
            Effect::FetchPermissions {
                generation: state.requests.generation(),
                session_id: "ses_1".to_string()
            },
            Effect::FetchForms {
                generation: state.requests.generation(),
                session_id: "ses_1".to_string()
            },
            Effect::FetchTasks {
                session_id: "ses_1".to_string()
            },
            Effect::FetchWorkflowDefinitions {
                session_id: "ses_1".to_string()
            },
            Effect::FetchWorkflow {
                run_id: "wfr_1".to_string()
            },
            Effect::FetchActive { generation: 2 },
            Effect::FetchModelSelection,
            Effect::FetchQuestions,
        ]
    );
    assert_eq!(
        notices(&state),
        0,
        "the line is gone once the stream is back"
    );
    // Resume: the clock advances again.
    update(&mut state, Msg::Tick { now: 10000.0 });
    assert_eq!(state.elapsed_ms(1000.0), 9000.0);
    Ok(())
}

#[test]
fn a_stale_message_page_never_overwrites_a_newer_one() -> Test {
    let mut state = ready();
    for status in [ConnectionStatus::Reconnecting, ConnectionStatus::Connected] {
        update(
            &mut state,
            Msg::Connection {
                status,
                attempt: 0,
                error: None,
            },
        );
    }
    let newest = state.message_fetches.get("ses_1").copied().unwrap_or(0);
    assert!(newest >= 2, "each refetch takes a new generation");
    let page =
        |id: &str, text: &str| -> Result<plasma_protocol::SessionMessage, serde_json::Error> {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "time": { "created": 1000.0 },
                "type": "user",
                "text": text
            }))
        };
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".to_string(),
            messages: vec![page("msg_new", "newer")?],
            cursor: None,
            generation: newest,
        },
    );
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "ses_1".to_string(),
            messages: vec![page("msg_old", "older")?],
            cursor: None,
            generation: newest - 1,
        },
    );
    let ids: Vec<&str> = state
        .transcript
        .messages("ses_1")
        .iter()
        .filter(|message| !message.local)
        .map(|message| message.id.as_str())
        .collect();
    assert_eq!(ids, vec!["msg_new"]);
    Ok(())
}

#[test]
fn reconnect_rereads_requests_queued_in_other_sessions() -> Test {
    let mut state = ready();
    state.requests.queue_permission(common::permission(
        "per_child",
        "ses_child",
        "bash",
        &["ls"],
    )?);
    for status in [ConnectionStatus::Reconnecting, ConnectionStatus::Connected] {
        let effects = update(
            &mut state,
            Msg::Connection {
                status,
                attempt: 0,
                error: None,
            },
        );
        if status != ConnectionStatus::Connected {
            continue;
        }
        assert!(effects.contains(&Effect::FetchPermissions {
            generation: state.requests.generation(),
            session_id: "ses_child".to_string()
        }));
        assert!(effects.contains(&Effect::FetchForms {
            generation: state.requests.generation(),
            session_id: "ses_child".to_string()
        }));
    }
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
            session_id: "ses_child".to_string(),
            requests: Vec::new(),
        },
    );
    assert!(
        state.requests.permissions().is_empty(),
        "an answered request leaves the queue"
    );
    Ok(())
}

fn reconnect(state: &mut AppState) -> u64 {
    update(
        state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt: 1,
            error: None,
        },
    );
    let effects = update(
        state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    let generation = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::FetchActive { generation } => Some(*generation),
            _ => None,
        })
        .unwrap_or_default();
    assert!(generation > 0, "a reconnect reads the active set");
    generation
}

#[test]
fn a_snapshot_read_before_execution_started_does_not_idle_the_turn() -> Test {
    let mut state = ready();
    let generation = reconnect(&mut state);
    send(
        &mut state,
        event(
            "evt_start",
            "session.execution.started",
            2000.0,
            serde_json::json!({ "sessionID": "ses_1" }),
        )?,
    );
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: Vec::new(),
            generation,
        },
    );
    assert!(
        state.sessions.is_running("ses_1"),
        "the live start is newer than the snapshot"
    );
    let generation = reconnect(&mut state);
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: Vec::new(),
            generation,
        },
    );
    assert!(
        !state.sessions.is_running("ses_1"),
        "a snapshot requested after the event applies"
    );
    Ok(())
}

fn notice_texts(state: &AppState) -> Vec<String> {
    state
        .transcript
        .messages("ses_1")
        .iter()
        .filter_map(|message| match &message.kind {
            MessageKind::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn reconnecting(state: &mut AppState, attempt: u32, error: &str) {
    update(
        state,
        Msg::Connection {
            status: ConnectionStatus::Reconnecting,
            attempt,
            error: Some(error.to_owned()),
        },
    );
}

#[test]
fn a_gone_server_replaces_the_reconnecting_notice_until_the_stream_is_back() -> Test {
    let mut state = ready();
    reconnecting(&mut state, 1, "event stream closed");
    assert_eq!(notice_texts(&state), [CONNECTION_LOST]);
    reconnecting(&mut state, 4, SERVER_GONE);
    reconnecting(&mut state, 5, SERVER_GONE);
    assert_eq!(notice_texts(&state), [SERVER_GONE]);
    assert_eq!(state.connection.error(), Some(SERVER_GONE));
    reconnecting(&mut state, 6, "event stream request failed");
    assert_eq!(notice_texts(&state), [CONNECTION_LOST]);
    reconnecting(&mut state, 7, SERVER_GONE);
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    assert!(notice_texts(&state).is_empty());
    Ok(())
}

#[test]
fn a_refetch_keeps_client_notices_in_time_order() -> Test {
    let mut state = ready();
    let page = || -> Result<Vec<plasma_protocol::SessionMessage>, Box<dyn std::error::Error>> {
        Ok(vec![
            common::user_message("msg_u1", "first", 1000.0)?,
            common::user_message("msg_u2", "second", 3000.0)?,
        ])
    };
    common::load_messages(&mut state, "ses_1", page()?);
    let notice = state
        .transcript
        .append_notice("ses_1", 2000.0, CONNECTION_LOST);
    common::load_messages(&mut state, "ses_1", page()?);
    let ids: Vec<&str> = state
        .transcript
        .messages("ses_1")
        .iter()
        .map(|message| message.id.as_str())
        .collect();
    assert_eq!(ids, ["msg_u1", notice.as_str(), "msg_u2"]);
    Ok(())
}

#[test]
fn a_turn_that_fails_outside_a_step_says_why_in_the_transcript() -> Test {
    let mut state = ready();
    send(
        &mut state,
        event(
            "evt_failed",
            "session.execution.failed",
            2000.0,
            serde_json::json!({ "sessionID": "ses_1", "error": "unable to open database file" }),
        )?,
    );
    let notices: Vec<String> = state
        .transcript
        .messages("ses_1")
        .iter()
        .filter_map(|m| match &m.kind {
            MessageKind::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notices, ["turn failed: unable to open database file"]);
    Ok(())
}

fn message_fetches(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::FetchMessages { .. }))
        .count()
}

#[test]
fn lost_events_resync_history_at_a_bounded_rate() -> Test {
    let mut state = ready();
    update(&mut state, Msg::Tick { now: 5000.0 });
    let invalid = event(
        "evt_bad_1",
        "session.step.ended",
        5000.0,
        serde_json::json!({ "sessionID": 7 }),
    )?;
    assert_eq!(message_fetches(&send(&mut state, invalid)), 1);

    let mut burst = 0;
    for n in 0..50 {
        burst += message_fetches(&send(
            &mut state,
            event(
                &format!("client-reset:{n}"),
                "stream.reset",
                0.0,
                serde_json::Value::Null,
            )?,
        ));
    }
    assert_eq!(burst, 0, "junk inside one interval waits");
    assert_eq!(
        message_fetches(&update(&mut state, Msg::Tick { now: 5500.0 })),
        0
    );
    assert_eq!(
        message_fetches(&update(&mut state, Msg::Tick { now: 6000.0 })),
        1,
        "the deferred resync still runs"
    );
    assert_eq!(
        message_fetches(&update(&mut state, Msg::Tick { now: 9000.0 })),
        0,
        "nothing left to resync"
    );
    Ok(())
}

fn streaming(state: &mut AppState) -> Test {
    for (id, kind, data) in [
        (
            "evt_step",
            "session.step.started",
            json!({
                "sessionID": "ses_1", "assistantMessageID": "msg_a", "agent": "build",
                "model": { "id": "m", "providerID": "p" }, "started": 1000.0
            }),
        ),
        (
            "evt_text",
            "session.text.started",
            json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0 }),
        ),
    ] {
        send(state, event(id, kind, 1000.0, data)?);
    }
    Ok(())
}

fn delta(id: &str, text: &str, durable: bool) -> Result<plasma_protocol::Event, serde_json::Error> {
    let mut frame = json!({
        "id": id, "type": "session.text.delta", "created": 1001.0,
        "data": {
            "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0, "delta": text
        }
    });
    if durable {
        frame["durable"] = json!({ "aggregateID": "ses_1", "seq": 7, "version": 1 });
    }
    serde_json::from_value(frame)
}

fn streamed(state: &AppState) -> String {
    state
        .blocks()
        .iter()
        .find_map(|block| match &block.kind {
            BlockKind::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn a_restarted_server_reusing_live_ids_is_not_dropped() -> Test {
    let mut state = ready();
    streaming(&mut state)?;
    send(&mut state, delta("live:1", "Hello", false)?);
    send(&mut state, delta("live:1", "Hello", false)?);
    assert_eq!(
        streamed(&state),
        "Hello",
        "a repeat on one connection is ignored"
    );

    reconnect(&mut state);
    send(&mut state, delta("live:1", " again", false)?);
    assert_eq!(streamed(&state), "Hello again");
    Ok(())
}

#[test]
fn durable_events_stay_deduplicated_across_a_reconnect() -> Test {
    let mut state = ready();
    streaming(&mut state)?;
    send(&mut state, delta("evt_d:0", "Hello", true)?);
    reconnect(&mut state);
    send(&mut state, delta("evt_d:0", "Hello", true)?);
    assert_eq!(streamed(&state), "Hello");
    Ok(())
}
