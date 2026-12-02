use plasma_kernel::{Config, Kernel, NewSession, kind};
use plasma_provider::{Auth, Discovery, Model, Provider, Reasoning, Wire};
use plasma_store::{NewEvent, Store, input};
use serde_json::{Value, json};
use tempfile::TempDir;

type Test = Result<(), Box<dyn std::error::Error>>;

fn cfg(dir: &TempDir) -> Config {
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: "http://127.0.0.1:9/v1".into(),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m1".into(),
            ..Model::default()
        }],
        reasoning: Reasoning {
            discovery: Discovery::None,
            ..Reasoning::default()
        },
    };
    let mut cfg = Config::new(vec![provider], dir.path().join("cred"));
    cfg.model = Some("fake/m1".into());
    cfg
}

fn ev(id: &str, sid: &str, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id.into(),
        aggregate_id: sid.into(),
        kind: kind.into(),
        version: 1,
        data,
    }
}

fn seed_completed_idle_sessions(
    store: &mut Store,
    dir: &str,
    count: usize,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut sids = Vec::with_capacity(count);
    let mut events = Vec::new();
    for i in 0..count {
        let sid = format!("idle-{i:03}");
        events.push(ev(
            &format!("create-{i}"),
            &sid,
            kind::SESSION_CREATED,
            json!({
                "parent_id": null,
                "title": format!("idle {i}"),
                "directory": dir,
                "model": "fake/m1",
                "model_scoped": true,
                "agent": null,
                "slug": null,
            }),
        ));
        events.push(ev(
            &format!("q-done-{i}"),
            &sid,
            kind::PROMPT_QUEUED,
            json!({ "request_id": format!("req-{i}"), "text": "hello", "steer": false }),
        ));
        events.push(ev(
            &format!("msg-user-{i}"),
            &sid,
            kind::MESSAGE_CREATED,
            json!({ "id": format!("mu-{i}"), "role": "user", "request_id": format!("req-{i}") }),
        ));
        events.push(ev(
            &format!("in-deliv-{i}"),
            &sid,
            input::UPDATED,
            json!({
                "request_id": format!("req-{i}"),
                "state": "delivered",
                "messageID": format!("mu-{i}"),
                "turnID": format!("t-{i}"),
                "actualDelivery": "nextTurn",
            }),
        ));
        events.push(ev(
            &format!("in-cons-{i}"),
            &sid,
            input::UPDATED,
            json!({
                "request_id": format!("req-{i}"),
                "state": "consumed",
                "firstStepID": format!("s-{i}"),
                "turnID": format!("t-{i}"),
            }),
        ));
        events.push(ev(
            &format!("q-cancel-{i}"),
            &sid,
            kind::PROMPT_QUEUED,
            json!({ "request_id": format!("req-cancel-{i}"), "text": "cancelled", "steer": false }),
        ));
        events.push(ev(
            &format!("x-cancel-{i}"),
            &sid,
            kind::PROMPT_CANCELLED,
            json!({ "request_id": format!("req-cancel-{i}") }),
        ));
        events.push(ev(
            &format!("q-clear-{i}"),
            &sid,
            kind::PROMPT_QUEUED,
            json!({ "request_id": format!("req-clear-{i}"), "text": "cleared", "steer": false }),
        ));
        events.push(ev(
            &format!("cleared-{i}"),
            &sid,
            kind::QUEUE_CLEARED,
            json!({}),
        ));
        if i % 2 == 0 {
            events.push(ev(
                &format!("task-done-{i}"),
                &sid,
                kind::TASK_UPDATED,
                json!({
                    "task": {
                        "id": format!("task-{i}"),
                        "parent_id": sid,
                        "session_id": "",
                        "kind": "shell",
                        "title": "done",
                        "prompt": "true",
                        "model": null,
                        "background": true,
                        "status": "completed",
                        "attempt": 1,
                        "result": "ok",
                        "error": null,
                        "created": 1,
                        "updated": 2,
                        "started": 1,
                        "completed": 2,
                    }
                }),
            ));
            events.push(ev(
                &format!("note-sent-{i}"),
                &sid,
                kind::PROMPT_QUEUED,
                json!({
                    "request_id": format!("inbox-note-{i}"),
                    "text": "task done",
                    "synthetic": true,
                    "metadata": { "tasks": [{ "id": format!("task-{i}"), "attempt": 1, "status": "completed" }] },
                }),
            ));
            events.push(ev(
                &format!("note-msg-{i}"),
                &sid,
                kind::MESSAGE_CREATED,
                json!({
                    "id": format!("mn-{i}"),
                    "role": "user",
                    "request_id": format!("inbox-note-{i}"),
                    "synthetic": true,
                }),
            ));
        }
        events.push(ev(
            &format!("turn-start-{i}"),
            &sid,
            kind::TURN_STARTED,
            json!({ "turn_id": format!("t-{i}") }),
        ));
        events.push(ev(
            &format!("turn-end-{i}"),
            &sid,
            kind::TURN_FINISHED,
            json!({ "turn_id": format!("t-{i}"), "reason": "stop" }),
        ));
        sids.push(sid);
    }
    store.append(events)?;
    Ok(sids)
}

#[tokio::test]
async fn kernel_open_loads_zero_completed_idle_session_logs() -> Test {
    let dir = TempDir::new()?;
    let db = dir.path().join("store");
    let k = Kernel::open(&db, cfg(&dir))?;
    let _created = k
        .create(NewSession {
            title: "empty-idle".into(),
            directory: dir.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    k.shutdown().await;
    drop(k);

    let mut store = Store::open(&db)?;
    seed_completed_idle_sessions(&mut store, &dir.path().display().to_string(), 60)?;
    drop(store);

    let reopened = Kernel::open(&db, cfg(&dir))?;
    let reader = reopened.reader().await?;
    assert_eq!(reader.sessions()?.val.len(), 61);
    assert_eq!(reader.loaded_sessions_count(), 0);
    reopened.shutdown().await;
    Ok(())
}

#[test]
fn kernel_open_recovers_only_candidate_sessions_and_skips_completed_idle_ones() -> Test {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let dir = TempDir::new()?;
    let db = dir.path().join("store");
    let open = || {
        let _guard = runtime.enter();
        Kernel::open(&db, cfg(&dir))
    };
    let k = open()?;
    runtime.block_on(k.shutdown());
    drop(k);

    let workdir = dir.path().display().to_string();
    let mut store = Store::open(&db)?;
    seed_completed_idle_sessions(&mut store, &workdir, 60)?;

    let running_sid = "cand-running";
    let queued_sid = "cand-queued";
    let open_task_sid = "cand-open-task";
    let unnotified_sid = "cand-unnotified";

    let session_create = |sid: &str| {
        ev(
            &format!("create-{sid}"),
            sid,
            kind::SESSION_CREATED,
            json!({
                "parent_id": null,
                "title": sid,
                "directory": workdir,
                "model": "fake/m1",
                "model_scoped": true,
                "agent": null,
                "slug": null,
            }),
        )
    };

    store.append(vec![
        session_create(running_sid),
        ev(
            "run-q",
            running_sid,
            kind::PROMPT_QUEUED,
            json!({ "request_id": "run-req", "text": "keep going", "steer": false }),
        ),
        ev(
            "run-msg",
            running_sid,
            kind::MESSAGE_CREATED,
            json!({ "id": "run-m1", "role": "user", "request_id": "run-req" }),
        ),
        ev(
            "run-in",
            running_sid,
            input::UPDATED,
            json!({ "request_id": "run-req", "state": "delivered", "messageID": "run-m1", "turnID": "t-run", "actualDelivery": "nextTurn" }),
        ),
        ev(
            "run-asst",
            running_sid,
            kind::MESSAGE_CREATED,
            json!({ "id": "run-m2", "role": "assistant" }),
        ),
        ev(
            "run-tool",
            running_sid,
            kind::MESSAGE_PART_UPDATED,
            json!({ "message_id": "run-m2", "id": "tool-1", "kind": "tool", "data": { "name": "shell", "status": "running" } }),
        ),
        ev(
            "run-turn",
            running_sid,
            kind::TURN_STARTED,
            json!({ "turn_id": "t-run" }),
        ),
        ev(
            "run-step",
            running_sid,
            kind::STEP_STARTED,
            json!({ "turn_id": "t-run", "step": 1, "message_id": "run-m2" }),
        ),
        ev(
            "run-claim",
            running_sid,
            kind::SESSION_UPDATED,
            json!({ "status": "running", "claim": { "turn_id": "t-run" } }),
        ),
        session_create(queued_sid),
        ev(
            "q-pend",
            queued_sid,
            kind::PROMPT_QUEUED,
            json!({ "request_id": "pend-req", "text": "queued prompt", "steer": false }),
        ),
        session_create(open_task_sid),
        ev(
            "t-open",
            open_task_sid,
            kind::TASK_UPDATED,
            json!({
                "task": {
                    "id": "shell-1",
                    "parent_id": open_task_sid,
                    "session_id": "",
                    "kind": "shell",
                    "title": "sleep",
                    "prompt": "sleep 60",
                    "model": null,
                    "background": false,
                    "status": "running",
                    "attempt": 1,
                    "result": null,
                    "error": null,
                    "created": 1,
                    "updated": 1,
                    "started": 1,
                    "completed": null,
                }
            }),
        ),
        session_create(unnotified_sid),
        ev(
            "t-unnotified",
            unnotified_sid,
            kind::TASK_UPDATED,
            json!({
                "task": {
                    "id": "bg-1",
                    "parent_id": unnotified_sid,
                    "session_id": "",
                    "kind": "shell",
                    "title": "bg job",
                    "prompt": "echo hi",
                    "model": null,
                    "background": true,
                    "status": "cancelled",
                    "attempt": 1,
                    "result": null,
                    "error": "cancelled",
                    "created": 1,
                    "updated": 2,
                    "started": 1,
                    "completed": 2,
                }
            }),
        ),
    ])?;
    drop(store);

    let recovered = open()?;
    let reader = runtime.handle().block_on(recovered.reader())?;
    assert_eq!(reader.sessions()?.val.len(), 64);
    assert_eq!(reader.loaded_sessions_count(), 4);

    assert_eq!(
        reader
            .session(running_sid)?
            .val
            .ok_or("missing running")?
            .status,
        "idle"
    );
    let run_events = reader.aggregate(running_sid)?;
    assert!(
        run_events
            .iter()
            .any(|e| e.kind == kind::TURN_FINISHED && e.data["by"] == "restart")
    );
    assert!(
        run_events
            .iter()
            .any(|e| e.kind == kind::STEP_FAILED && e.data["by"] == "restart")
    );

    let tasks = runtime.handle().block_on(recovered.tasks(open_task_sid))?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].status, "cancelled");

    let note_events = reader.aggregate(unnotified_sid)?;
    assert!(
        note_events
            .iter()
            .any(|e| e.kind == kind::MESSAGE_CREATED && e.data["synthetic"] == true)
    );

    assert!(recovered.running(queued_sid) || reader.recovery()?[queued_sid].has_pending_queue);

    runtime.block_on(recovered.shutdown());
    drop(recovered);

    let third = open()?;
    let reader3 = runtime.handle().block_on(third.reader())?;
    assert_eq!(reader3.loaded_sessions_count(), 2);
    runtime.block_on(third.shutdown());
    Ok(())
}
