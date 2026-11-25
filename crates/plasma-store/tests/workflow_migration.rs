use plasma_store::{NewEvent, Store, Tail, kind};
use serde_json::{Value, json};

#[test]
fn opening_v8_purges_only_native_workflow_history() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    // Append through the real projector, then open this fixture as a v8 store.
    let mut events = Vec::new();
    let mut add = |sid: &str, kind: &str, data: Value| {
        events.push(NewEvent {
            id: format!("event-{}", events.len()),
            aggregate_id: sid.into(),
            kind: kind.into(),
            version: 1,
            data,
        });
    };
    for (sid, parent, cascade) in [
        ("root", None, false),
        ("marked", Some("root"), true),
        ("step", Some("root"), false),
        ("task", Some("root"), false),
        ("reused", Some("root"), false),
        ("ordinary", Some("step"), false),
    ] {
        add(
            sid,
            kind::SESSION_CREATED,
            json!({
                "title": "workflow results", "directory": "/tmp/p", "parent_id": parent,
                "cascade_read_only": cascade,
            }),
        );
    }
    add("root", "session.workflow.linked", json!({"run_id": "run"}));
    add(
        "run",
        "workflow.started",
        json!({"session_id": "root", "script": "retired script"}),
    );
    add(
        "run",
        "workflow.step.task",
        json!({"task_id": "wt-step", "session_id": "step"}),
    );
    add(
        "step",
        "prompt.queued",
        json!({"request_id": "task:wt-step:1", "text": "workflow input"}),
    );
    for (id, sid, workflow) in [
        ("wt-step", "step", false),
        ("wt-task", "task", true),
        ("wt-reused", "reused", true),
        ("regular", "ordinary", false),
    ] {
        add(
            "root",
            "task.updated",
            json!({"task": {"id": id, "session_id": sid, "workflow": workflow}}),
        );
    }
    add(
        "reused",
        "prompt.queued",
        json!({"request_id": "real-input", "text": "independent input"}),
    );
    add(
        "root",
        kind::MESSAGE_CREATED,
        json!({"id": "reply", "role": "assistant"}),
    );
    for (id, part_kind, data) in [
        (
            "text",
            "text",
            json!({"text": "Keep this ordinary text about workflow."}),
        ),
        (
            "tool:w",
            "tool",
            json!({"name": "workflow", "status": "running"}),
        ),
        (
            "tool:w",
            "tool",
            json!({"name": "workflow", "status": "completed", "output": "run"}),
        ),
        (
            "tool:r",
            "tool",
            json!({"name": "read", "status": "completed"}),
        ),
    ] {
        add(
            "root",
            kind::MESSAGE_PART_UPDATED,
            json!({"message_id": "reply", "id": id, "kind": part_kind, "data": data}),
        );
    }
    add(
        "root",
        "request.opened",
        json!({
            "request_id": "approval", "call_id": "cascade-turn", "type": "question",
            "questions": [{"question": "Run the read-only Cascade plan shown in the transcript?",
                           "options": ["Decline", "Approve once"]}],
        }),
    );
    add(
        "root",
        kind::MESSAGE_CREATED,
        json!({"id": "preview", "role": "assistant", "turn_id": "cascade-turn", "workflow_id": null}),
    );
    add(
        "root",
        "input.updated",
        json!({"request_id": "user-input", "firstStepID": "preview"}),
    );
    for (rid, tasks) in [
        ("workflow-note", json!([{"id": "run"}])),
        ("mixed-note", json!([{"id": "run"}, {"id": "regular"}])),
    ] {
        add(
            "root",
            kind::MESSAGE_CREATED,
            json!({"id": rid, "role": "user", "request_id": rid,
            "synthetic": true, "metadata": {"source": "task", "tasks": tasks}}),
        );
    }
    for tool in ["workflow", "shell"] {
        add(
            "root",
            kind::PERMISSION_GRANTED,
            json!({"tool": tool, "pattern": "*"}),
        );
    }
    let original = store.append(events)?;
    let old_head = store.reader()?.head()?;
    drop(store);
    let conn = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    conn.pragma_update(None, "user_version", 8)?;
    drop(conn);

    let store = Store::open(dir.path())?;
    let reader = store.reader()?;
    let head = old_head + 1;
    assert_eq!(
        reader.events_after(old_head, 100)?,
        Tail::Reset { floor: head, head }
    );
    for id in ["run", "marked", "step", "task"] {
        assert!(
            reader.aggregate(id)?.is_empty(),
            "old events survived for {id}"
        );
        assert!(
            reader.session(id)?.val.is_none(),
            "old projection survived for {id}"
        );
    }
    assert!(reader.session("reused")?.val.is_some());
    let ordinary = reader
        .session("ordinary")?
        .val
        .ok_or("missing ordinary session")?;
    assert_eq!(ordinary.parent_id, None);
    let root = reader.aggregate("root")?;
    for event in &root {
        let before = &original[(event.stream_seq - 1) as usize];
        assert_eq!(event.id, before.id);
        assert_eq!(event.aggregate_seq, before.aggregate_seq);
    }
    assert_eq!(root.iter().filter(|e| e.kind == "task.updated").count(), 1);
    assert_eq!(
        reader.grants(&["root"])?,
        vec![("shell".into(), "*".into())]
    );
    assert!(root.iter().all(|e| e.kind != "session.workflow.linked"
        && e.kind != "request.opened"
        && e.data["id"] != "tool:w"));
    assert_eq!(
        reader.events_with("input.updated")?[0].data,
        json!({"request_id": "user-input"})
    );
    let messages = reader.messages("root")?.val;
    assert_eq!(
        messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["reply", "mixed-note"]
    );
    assert_eq!(
        messages[0]
            .parts
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["text", "tool:r"]
    );
    assert_eq!(
        reader.final_text("root")?.as_deref(),
        Some("Keep this ordinary text about workflow.")
    );
    drop(reader);
    drop(store);
    let reopened = Store::open(dir.path())?.reader()?;
    assert_eq!(reopened.head()?, head);
    assert_eq!(reopened.messages("root")?.val, messages);
    Ok(())
}
