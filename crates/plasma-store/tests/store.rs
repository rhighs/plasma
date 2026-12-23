use std::io::Write;

use plasma_store::{
    Error, Message, NewEvent, Reader, Session, SessionRecovery, Store, Tail, input, kind,
};
use serde_json::{Value, json};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
type State = (Vec<Session>, Vec<(String, Vec<Message>)>);

fn ev(id: &str, agg: &str, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id.into(),
        aggregate_id: agg.into(),
        kind: kind.into(),
        version: 1,
        data,
    }
}

fn created(id: &str, sid: &str) -> NewEvent {
    ev(
        id,
        sid,
        kind::SESSION_CREATED,
        json!({ "title": sid, "directory": "/tmp/p" }),
    )
}

fn state(r: &Reader) -> R<State> {
    let sessions = r.sessions()?.val;
    let msgs = sessions
        .iter()
        .map(|s| Ok((s.id.clone(), r.messages(&s.id)?.val)))
        .collect::<Result<_, Error>>()?;
    Ok((sessions, msgs))
}

#[test]
fn sqlite_only_history_is_not_treated_as_an_empty_store() -> R {
    let dir = tempfile::tempdir()?;
    let history = dir.path().join("kernel.db");
    std::fs::write(&history, b"old sqlite history")?;

    let error = match Store::open(dir.path()) {
        Ok(_) => panic!("SQLite-only history must not be initialized as an empty store"),
        Err(error) => error,
    };
    assert!(matches!(error, Error::LegacySqlite(ref path) if path == &history));
    assert!(error.to_string().contains("kernel.db"));
    assert!(history.is_file());
    assert!(!dir.path().join("store").exists());
    let ro_error = match Reader::open_read_only(dir.path()) {
        Ok(_) => panic!("SQLite-only history must return LegacySqlite for read-only readers"),
        Err(error) => error,
    };
    assert!(matches!(ro_error, Error::LegacySqlite(ref path) if path == &history));
    assert!(history.is_file());
    Ok(())
}

#[test]
fn failed_batch_writes_nothing() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![created("e1", "s1")])?;
    let reader = store.reader()?;
    let head = reader.head()?;
    let before = state(&reader)?;

    let dup = store.append(vec![created("e2", "s2"), created("e1", "s1")]);
    assert!(matches!(dup, Err(Error::Duplicate(_))));
    let bad = store.append(vec![
        ev("e3", "s1", kind::SESSION_UPDATED, json!({})),
        ev("e4", "s4", kind::SESSION_CREATED, json!({})),
    ]);
    assert!(matches!(bad, Err(Error::Json(_))));

    assert_eq!(reader.head()?, head);
    assert_eq!(state(&reader)?, before);
    let next = store.append(vec![ev("e5", "s1", kind::SESSION_UPDATED, json!({}))])?;
    assert_eq!(next[0].aggregate_seq, 1);
    assert_eq!(next[0].stream_seq, head + 1);
    Ok(())
}

#[test]
fn sessions_sharing_event_and_message_ids_are_read_whole_in_either_order() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    for sid in ["a", "b"] {
        let mid = format!("msg-{sid}");
        store.append(vec![
            created(&format!("created-{sid}"), sid),
            ev(
                &format!("message-{sid}"),
                sid,
                kind::MESSAGE_CREATED,
                json!({ "id": mid, "role": "assistant" }),
            ),
            ev(
                &format!("part-{sid}"),
                sid,
                kind::MESSAGE_PART_UPDATED,
                json!({ "message_id": mid, "id": "text", "kind": "text", "data": { "text": sid } }),
            ),
        ])?;
    }
    drop(store);
    let path = plasma_store::aggregate_path(dir.path(), "b");
    let text = std::fs::read_to_string(&path)?;
    std::fs::write(&path, text.replace("-b\"", "-a\""))?;

    for order in [["a", "b"], ["b", "a"]] {
        let r = Reader::open_read_only(dir.path())?;
        for sid in order {
            r.messages(sid)?;
        }
        for sid in order {
            let evs = r.aggregate(sid)?;
            let ids: Vec<&str> = evs.iter().map(|e| e.id.as_str()).collect();
            assert_eq!(ids, ["created-a", "message-a", "part-a"], "{sid} {order:?}");
            let msgs = r.messages(sid)?.val;
            assert_eq!(msgs.len(), 1, "{sid} {order:?}");
            assert_eq!(msgs[0].id, "msg-a");
            assert_eq!(msgs[0].parts.len(), 1, "{sid} {order:?}");
            assert_eq!(msgs[0].parts[0].data["text"], sid);
        }
    }
    Ok(())
}

#[test]
fn append_after_a_crashed_write_keeps_stream_seqs_unique() -> R {
    let dir = tempfile::tempdir()?;
    let mut s1 = Store::open(dir.path())?;
    s1.append(vec![created("e1", "a")])?;
    let s2 = Store::open(dir.path())?;

    let path = plasma_store::aggregate_path(dir.path(), "a");
    let text = std::fs::read_to_string(&path)?;
    let mut orphan: Value = serde_json::from_str(text.lines().next().ok_or("no line")?)?;
    orphan["stream_seq"] = json!(2);
    orphan["id"] = json!("orphan");
    orphan["aggregate_seq"] = json!(1);
    orphan["kind"] = json!(kind::SESSION_UPDATED);
    orphan["data"] = json!({ "title": "crashed" });
    let mut file = std::fs::OpenOptions::new().append(true).open(&path)?;
    writeln!(file, "{orphan}")?;
    drop(file);

    let next = s1.append(vec![created("e2", "b")])?;
    assert_eq!(next[0].stream_seq, 3);

    let check = |r: &Reader| -> R {
        let Tail::Events(tail) = r.events_after(0, 100)? else {
            panic!("expected events");
        };
        let got: Vec<(i64, &str)> = tail.iter().map(|e| (e.stream_seq, e.id.as_str())).collect();
        assert_eq!(got, vec![(1, "e1"), (2, "orphan"), (3, "e2")]);
        assert_eq!(r.aggregate("a")?.len(), 2);
        assert_eq!(r.aggregate("b")?.len(), 1);
        Ok(())
    };
    check(&s1.reader()?)?;
    drop(s1);
    drop(s2);
    let mut store = Store::open(dir.path())?;
    check(&store.reader()?)?;
    let next = store.append(vec![created("e3", "c")])?;
    assert_eq!(next[0].stream_seq, 4);
    Ok(())
}

#[test]
fn a_batch_that_fails_partway_leaves_nothing_and_can_be_retried() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![created("e1", "a")])?;
    let reader = store.reader()?;
    let before = state(&reader)?;
    let a_path = plasma_store::aggregate_path(dir.path(), "a");
    let a_len = std::fs::metadata(&a_path)?.len();
    let blocker = plasma_store::aggregate_path(dir.path(), "b");
    std::fs::create_dir(&blocker)?;

    let batch = || {
        vec![
            ev("e2", "a", kind::SESSION_UPDATED, json!({ "title": "x" })),
            created("e3", "b"),
        ]
    };
    assert!(matches!(store.append(batch()), Err(Error::Io(_))));
    assert_eq!(std::fs::metadata(&a_path)?.len(), a_len);
    assert_eq!(reader.head()?, 1);
    assert_eq!(state(&reader)?, before);

    std::fs::remove_dir(&blocker)?;
    let done = store.append(batch())?;
    let seqs: Vec<i64> = done.iter().map(|e| e.stream_seq).collect();
    assert_eq!(seqs, vec![2, 3]);
    assert_eq!(reader.aggregate("a")?.len(), 2);
    drop(reader);
    drop(store);
    let r = Reader::open_read_only(dir.path())?;
    assert_eq!(r.head()?, 3);
    assert_eq!(r.aggregate("a")?.len(), 2);
    assert_eq!(r.aggregate("b")?.len(), 1);
    Ok(())
}

#[test]
fn rebuild_matches_live_projection() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("e1", "s1"),
        created("e2", "s2"),
        ev(
            "e3",
            "s1",
            kind::SESSION_UPDATED,
            json!({ "model": "m", "status": "running", "slug": "reviewer" }),
        ),
        ev(
            "e4",
            "s1",
            kind::MESSAGE_CREATED,
            json!({ "id": "m1", "role": "user", "agent": "build" }),
        ),
        ev(
            "e5",
            "s1",
            kind::MESSAGE_PART_UPDATED,
            json!({ "message_id": "m1", "id": "p1", "kind": "text", "data": { "text": "hi" } }),
        ),
        ev(
            "e6",
            "s1",
            kind::MESSAGE_CREATED,
            json!({ "id": "m2", "role": "assistant" }),
        ),
        ev(
            "e7",
            "s1",
            kind::MESSAGE_PART_UPDATED,
            json!({ "message_id": "m2", "id": "p2", "kind": "text", "data": { "text": "a" } }),
        ),
        ev(
            "e8",
            "s1",
            kind::MESSAGE_PART_UPDATED,
            json!({ "message_id": "m2", "id": "p3", "kind": "tool", "data": {} }),
        ),
        ev(
            "e9",
            "s1",
            kind::MESSAGE_PART_UPDATED,
            json!({ "message_id": "m2", "id": "p2", "kind": "text", "data": { "text": "abc" } }),
        ),
        ev(
            "e10",
            "s2",
            kind::MESSAGE_CREATED,
            json!({ "id": "m3", "role": "user" }),
        ),
        ev(
            "e11",
            "s1",
            kind::SESSION_COMPACTED,
            json!({ "id": "c1", "summary": "goal: ship", "reason": "auto" }),
        ),
        ev("e12", "s2", kind::SESSION_DELETED, json!({})),
        ev("e13", "s9", "workflow.started", json!({ "anything": true })),
    ])?;
    let reader = store.reader()?;
    let live = state(&reader)?;
    assert_eq!(live.0.len(), 1);
    assert_eq!(live.0[0].slug.as_deref(), Some("reviewer"));
    let msgs = &live.1[0].1;
    assert_eq!(
        msgs.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["m1", "m2", "c1"]
    );
    assert_eq!(
        msgs[1]
            .parts
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["p2", "p3"]
    );
    assert_eq!(msgs[1].parts[0].data, json!({ "text": "abc" }));
    assert_eq!(msgs[2].role, "compaction");
    assert_eq!(msgs[2].parts[0].kind, "summary");
    assert_eq!(msgs[2].parts[0].data["text"], "goal: ship");

    store.rebuild()?;
    assert_eq!(state(&reader)?, live);

    drop(reader);
    drop(store);
    let store = Store::open(dir.path())?;
    assert_eq!(state(&store.reader()?)?, live);
    Ok(())
}

#[test]
fn a_cursor_ahead_of_the_head_resets() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("e1", "gone"),
        ev("e2", "gone", kind::SESSION_DELETED, json!({})),
        created("e3", "kept"),
    ])?;
    let reader = store.reader()?;
    let live = state(&reader)?;
    assert_eq!(reader.sessions()?.at, 3);
    assert_eq!(
        reader.events_after(4, 10)?,
        Tail::Reset { floor: 0, head: 3 }
    );
    let Tail::Events(tail) = reader.events_after(2, 10)? else {
        return Err("expected events".into());
    };
    assert_eq!(
        tail.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["e3"]
    );

    store.rebuild()?;
    assert_eq!(state(&reader)?, live);
    let next = store.append(vec![created("e4", "new")])?;
    assert_eq!(next[0].stream_seq, 4);
    Ok(())
}

#[test]
fn concurrent_stores_and_read_only_readers_share_one_directory() -> R {
    let dir = tempfile::tempdir()?;
    assert!(Reader::open_read_only(dir.path()).is_err());
    let mut s1 = Store::open(dir.path())?;
    s1.append(vec![created("e1", "s1")])?;
    let r = Reader::open_read_only(dir.path())?;
    let mut s2 = Store::open(dir.path())?;
    s2.append(vec![created("e2", "s2")])?;
    assert_eq!(r.sessions()?.val.len(), 2);
    assert_eq!(s1.reader()?.sessions()?.val.len(), 2);
    s1.append(vec![created("e3", "s3")])?;
    assert_eq!(r.sessions()?.val.len(), 3);
    assert_eq!(s1.reader()?.sessions()?.val.len(), 3);
    drop(s1);
    drop(s2);
    drop(r);
    let r = Reader::open_read_only(dir.path())?;
    assert_eq!(r.aggregate("s1")?.len(), 1);
    assert_eq!(r.aggregate("s2")?.len(), 1);
    assert_eq!(r.aggregate("s3")?.len(), 1);
    Ok(())
}

#[test]
fn store_reader_sees_sessions_and_events_written_by_another_store() -> R {
    let dir = tempfile::tempdir()?;
    let mut a = Store::open(dir.path())?;
    a.append(vec![created("e1", "s1")])?;
    let r = a.reader()?;
    assert_eq!(r.aggregate("s1")?.len(), 1);
    let mut b = Store::open(dir.path())?;
    b.append(vec![created("e2", "s2")])?;
    b.append(vec![ev("e3", "s1", "prompt.queued", json!({}))])?;
    b.append(vec![ev("e4", "s2", "prompt.queued", json!({}))])?;
    let ids: Vec<String> = r.sessions()?.val.into_iter().map(|s| s.id).collect();
    assert_eq!(ids, ["s1", "s2"]);
    assert_eq!(r.aggregate("s1")?.len(), 2);
    assert_eq!(r.aggregate("s2")?.len(), 2);
    assert_eq!(r.head()?, 4);
    a.append(vec![ev("e5", "s2", "prompt.queued", json!({}))])?;
    assert_eq!(r.aggregate("s2")?.len(), 3);
    Ok(())
}

#[test]
fn owner_of_kind_finds_the_aggregate_inside_an_event_id() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("e1", "ses_a"),
        ev("prompt:ses_a:p1", "ses_a", "prompt.queued", json!({})),
        ev("prompt:ses_a:p10", "ses_a", "prompt.queued", json!({})),
    ])?;
    let r = store.reader()?;
    assert_eq!(
        r.owner_of_kind("prompt.queued", "prompt:", ":p1")?
            .as_deref(),
        Some("ses_a")
    );
    assert_eq!(r.owner_of_kind("prompt.queued", "prompt:", ":p2")?, None);
    assert_eq!(r.owner_of_kind("prompt.queued", "other:", ":p1")?, None);
    assert_eq!(r.owner_of_kind("other.kind", "prompt:", ":p1")?, None);
    Ok(())
}

#[test]
fn session_metadata_is_replaced_whole_and_survives_other_updates() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("e1", "s1"),
        ev(
            "e2",
            "s1",
            kind::SESSION_UPDATED,
            json!({ "metadata": { "goal": { "text": "ship", "status": "active" }, "pinned": true } }),
        ),
        ev(
            "e3",
            "s1",
            kind::SESSION_UPDATED,
            json!({ "title": "renamed" }),
        ),
    ])?;
    let want = json!({ "goal": { "text": "ship", "status": "active" }, "pinned": true });
    let got = store.reader()?.session("s1")?.val.ok_or("no session")?;
    assert_eq!(got.metadata, Some(want));
    assert_eq!(got.title, "renamed");
    store.append(vec![ev(
        "e4",
        "s1",
        kind::SESSION_UPDATED,
        json!({ "metadata": {} }),
    )])?;
    let got = store.reader()?.session("s1")?.val.ok_or("no session")?;
    assert_eq!(got.metadata, Some(json!({})));
    Ok(())
}

#[test]
fn a_session_stored_with_the_build_agent_has_no_agent_type() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        ev(
            "e1",
            "s1",
            kind::SESSION_CREATED,
            json!({ "title": "s1", "directory": "/tmp/p", "agent": "build" }),
        ),
        ev(
            "e2",
            "s2",
            kind::SESSION_CREATED,
            json!({ "title": "s2", "directory": "/tmp/p", "agent": "reviewer" }),
        ),
    ])?;
    let r = store.reader()?;
    let agent =
        |id: &str| -> R<Option<String>> { Ok(r.session(id)?.val.ok_or("no session")?.agent) };
    assert_eq!(agent("s1")?, None);
    assert_eq!(agent("s2")?.as_deref(), Some("reviewer"));
    Ok(())
}

#[test]
fn recovery_flags_stay_accurate_across_appends_reopen_and_rebuild() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("c-idle", "idle"),
        ev("m-idle", "idle", kind::MESSAGE_CREATED, json!({ "id": "m0", "role": "user", "request_id": "r0" })),
        ev("q-idle", "idle", "prompt.queued", json!({ "request_id": "r0", "text": "done" })),
        created("c-queue", "queue"),
        ev("q-1", "queue", "prompt.queued", json!({ "request_id": "r1", "text": "pending" })),
        created("c-clear", "cleared"),
        ev("q-c1", "cleared", "prompt.queued", json!({ "request_id": "rc1", "text": "old" })),
        ev("q-c2", "cleared", "queue.cleared", json!({})),
        created("c-cancel", "cancelled"),
        ev("q-x1", "cancelled", "prompt.queued", json!({ "request_id": "rx1", "text": "bye" })),
        ev("q-x2", "cancelled", "prompt.cancelled", json!({ "request_id": "rx1" })),
        created("c-input", "inputs"),
        ev("q-i1", "inputs", "prompt.queued", json!({ "request_id": "ri1", "text": "hi" })),
        ev("m-i1", "inputs", kind::MESSAGE_CREATED, json!({ "id": "mi1", "role": "user", "request_id": "ri1" })),
        ev("u-i1", "inputs", input::UPDATED, json!({ "request_id": "ri1", "state": "delivered", "turnID": "t1" })),
        created("c-task", "tasks"),
        ev("t-open", "tasks", "task.updated", json!({ "task": { "id": "t1", "status": "running", "background": true, "attempt": 1 } })),
        created("c-unnotified", "unnotified"),
        ev("t-done", "unnotified", "task.updated", json!({ "task": { "id": "t2", "status": "completed", "background": true, "attempt": 1 } })),
        created("c-notified", "notified"),
        ev("t-done2", "notified", "task.updated", json!({ "task": { "id": "t3", "status": "completed", "background": true, "attempt": 1 } })),
        ev("q-n2", "notified", "prompt.queued", json!({ "request_id": "inbox_1", "text": "note", "metadata": { "tasks": [{ "id": "t3", "attempt": 1 }] } })),
        ev("m-n2", "notified", kind::MESSAGE_CREATED, json!({ "id": "mn2", "role": "user", "request_id": "inbox_1" })),
        created("c-restart", "restarted"),
        ev("tf-r", "restarted", "turn.finished", json!({ "turn_id": "t1", "by": "restart", "retryable": true })),
        created("c-r2", "normal"),
        ev("tf-n1", "normal", "turn.finished", json!({ "turn_id": "t1", "by": "restart", "retryable": true })),
        ev("ts-n2", "normal", "turn.started", json!({ "turn_id": "t2" })),
        ev("tf-n2", "normal", "turn.finished", json!({ "turn_id": "t2", "reason": "stop" })),
    ])?;

    let expected = |r: &Reader| -> R {
        let rec = r.recovery()?;
        assert_eq!(rec.get("idle").copied(), Some(SessionRecovery::default()));
        assert_eq!(
            rec.get("cleared").copied(),
            Some(SessionRecovery::default())
        );
        assert_eq!(
            rec.get("cancelled").copied(),
            Some(SessionRecovery::default())
        );
        assert_eq!(
            rec.get("notified").copied(),
            Some(SessionRecovery::default())
        );
        assert_eq!(rec.get("normal").copied(), Some(SessionRecovery::default()));
        assert_eq!(
            rec.get("queue").copied(),
            Some(SessionRecovery {
                has_pending_queue: true,
                ..SessionRecovery::default()
            })
        );
        assert_eq!(
            rec.get("inputs").copied(),
            Some(SessionRecovery {
                has_pending_inputs: true,
                ..SessionRecovery::default()
            })
        );
        assert_eq!(
            rec.get("tasks").copied(),
            Some(SessionRecovery {
                has_open_tasks: true,
                ..SessionRecovery::default()
            })
        );
        assert_eq!(
            rec.get("unnotified").copied(),
            Some(SessionRecovery {
                has_unnotified_tasks: true,
                ..SessionRecovery::default()
            })
        );
        assert_eq!(
            rec.get("restarted").copied(),
            Some(SessionRecovery {
                last_turn_restarted: true,
                ..SessionRecovery::default()
            })
        );
        Ok(())
    };

    expected(&store.reader()?)?;
    store.rebuild()?;
    expected(&store.reader()?)?;
    drop(store);

    let reopened = Store::open(dir.path())?;
    assert_eq!(reopened.loaded_sessions_count(), 0);
    expected(&reopened.reader()?)?;
    assert_eq!(reopened.loaded_sessions_count(), 0);
    Ok(())
}

#[test]
fn legacy_index_without_version_rebuilds_recovery_flags_once() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("c1", "s1"),
        ev(
            "q1",
            "s1",
            "prompt.queued",
            json!({ "request_id": "r1", "text": "pending" }),
        ),
        created("c2", "s2"),
        ev(
            "q2",
            "s2",
            "prompt.queued",
            json!({ "request_id": "r2", "text": "done" }),
        ),
        ev(
            "m2",
            "s2",
            kind::MESSAGE_CREATED,
            json!({ "id": "m2", "role": "user", "request_id": "r2" }),
        ),
    ])?;
    drop(store);

    let index_path = dir.path().join("store/index.json");
    let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(&index_path)?)?;
    let obj = raw.as_object_mut().ok_or("index object")?;
    obj.remove("version");
    obj.remove("recovery");
    std::fs::write(&index_path, serde_json::to_vec(&raw)?)?;

    let upgraded = Store::open(dir.path())?;
    let rec = upgraded.reader()?.recovery()?;
    assert!(rec["s1"].has_pending_queue);
    assert_eq!(rec["s2"], SessionRecovery::default());
    drop(upgraded);

    let reopened = Store::open(dir.path())?;
    assert_eq!(reopened.loaded_sessions_count(), 0);
    let rec = reopened.reader()?.recovery()?;
    assert!(rec["s1"].has_pending_queue);
    assert_eq!(rec["s2"], SessionRecovery::default());
    assert_eq!(reopened.loaded_sessions_count(), 0);
    Ok(())
}

#[test]
fn has_in_checks_one_aggregate_without_loading_other_sessions() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("c1", "s1"),
        ev("p1", "s1", "prompt.queued", json!({ "request_id": "r1" })),
        created("c2", "s2"),
        ev("p2", "s2", "prompt.queued", json!({ "request_id": "r2" })),
    ])?;
    drop(store);

    let reopened = Store::open(dir.path())?;
    assert_eq!(reopened.loaded_sessions_count(), 0);
    let reader = reopened.reader()?;
    assert!(reader.has_in("s1", "p1")?);
    assert_eq!(reopened.loaded_sessions_count(), 1);
    assert!(!reader.has_in("s1", "missing")?);
    assert_eq!(reopened.loaded_sessions_count(), 1);
    assert!(!reader.has_in("s1", "p2")?);
    assert_eq!(reopened.loaded_sessions_count(), 1);
    assert!(reader.has_in("s2", "p2")?);
    assert_eq!(reopened.loaded_sessions_count(), 2);
    Ok(())
}

#[test]
fn sync_index_evicts_stale_loaded_aggregates_for_shared_readers() -> R {
    let dir = tempfile::tempdir()?;
    let mut s1 = Store::open(dir.path())?;
    s1.append(vec![
        created("c1", "s1"),
        ev(
            "ev_m1",
            "s1",
            kind::MESSAGE_CREATED,
            json!({ "id": "m1", "role": "user" }),
        ),
    ])?;
    let r1 = s1.reader()?;
    assert_eq!(
        r1.messages("s1")?
            .val
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["m1"]
    );
    assert!(!r1.has_in("s1", "never_existed")?);

    let mut s2 = Store::open(dir.path())?;
    s2.append(vec![
        ev(
            "ev_m2",
            "s1",
            kind::MESSAGE_CREATED,
            json!({ "id": "m2", "role": "assistant" }),
        ),
        created("c_other", "s_other"),
    ])?;

    s1.append(vec![created("c3", "s3")])?;

    assert_eq!(
        r1.messages("s1")?
            .val
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["m1", "m2"]
    );
    assert!(r1.has_in("s1", "ev_m2")?);
    assert!(r1.has_in("s_other", "c_other")?);
    let Tail::Events(tail) = r1.events_after(0, 100)? else {
        return Err("expected events".into());
    };
    let ids: Vec<&str> = tail.iter().map(|e| e.id.as_str()).collect();
    assert!(ids.contains(&"ev_m2"));
    assert!(ids.contains(&"c_other"));
    Ok(())
}

#[test]
fn is_session_active_tracks_exclusive_session_lock_without_creating_lock_file() -> R {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let other = Store::open(dir.path())?;
    let lock_file = dir.path().join("store/sessions/s1.lock");

    assert!(!store.is_session_active("s1"));
    assert!(!lock_file.exists());

    let guard = Store::claim_session_at(dir.path(), "s1")?.ok_or("expected session lock")?;
    assert!(store.is_session_active("s1"));
    assert!(other.is_session_active("s1"));
    assert!(Store::claim_session_at(dir.path(), "s1")?.is_none());

    drop(guard);
    assert!(!store.is_session_active("s1"));
    assert!(!other.is_session_active("s1"));
    Ok(())
}

#[test]
fn task_owner_lock_marks_session_active_independently_of_turn_lock() -> R {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let other = Store::open(dir.path())?;

    assert!(!store.is_session_active("s1"));
    let task_guard = Store::claim_tasks_at(dir.path(), "s1")?.ok_or("expected task lock")?;
    assert!(store.is_session_active("s1"));
    assert!(other.is_session_active("s1"));

    let turn_guard = Store::claim_session_at(dir.path(), "s1")?.ok_or("expected turn lock")?;
    drop(turn_guard);
    assert!(
        other.is_session_active("s1"),
        "idle parent with live tasks must still read active"
    );

    drop(task_guard);
    assert!(!other.is_session_active("s1"));
    Ok(())
}

#[test]
fn resumed_completed_tasks_do_not_mark_has_unnotified_tasks() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        ev(
            "e1",
            "s1",
            kind::SESSION_CREATED,
            json!({ "title": "root", "directory": "/tmp" }),
        ),
        ev(
            "e2",
            "s1",
            "task.updated",
            json!({
                "task": {
                    "id": "t_resumed",
                    "kind": "resumed",
                    "background": true,
                    "status": "completed",
                    "attempt": 1
                }
            }),
        ),
    ])?;
    let rec = store.reader()?.recovery()?;
    let s1 = rec.get("s1").copied().unwrap_or_default();
    assert!(
        !s1.has_unnotified_tasks,
        "completed resumed tasks must not mark has_unnotified_tasks"
    );
    Ok(())
}

fn catalog_bytes(dir: &std::path::Path) -> (Option<std::time::SystemTime>, u64, u64) {
    let idx = std::fs::metadata(dir.join("store/index.json")).ok();
    let log = std::fs::metadata(dir.join("store/index.log")).map_or(0, |m| m.len());
    (
        idx.as_ref().and_then(|m| m.modified().ok()),
        idx.map_or(0, |m| m.len()),
        log,
    )
}

#[test]
#[ignore = "measurement: cargo test -p plasma-store --test store measure_append -- --ignored --nocapture"]
fn measure_append_catalog_cost_at_many_sessions() -> R {
    let n: usize = std::env::var("PLASMA_MEASURE_SESSIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000);
    let one = append_p50(1)?;
    let many = append_p50(n)?;
    assert!(many <= one * 2, "p50 at 1 session {one:?}, at {n} {many:?}");
    Ok(())
}

fn append_p50(n: usize) -> R<std::time::Duration> {
    let appends = 200u32;
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let seed: Vec<NewEvent> = (0..n)
        .map(|i| created(&format!("c{i}"), &format!("s{i}")))
        .collect();
    store.append(seed)?;
    let mut idx_bytes = 0u64;
    let mut idx_rewrites = 0u32;
    let mut log_bytes = 0u64;
    let mut took = Vec::new();
    for i in 0..appends {
        let before = catalog_bytes(dir.path());
        let started = std::time::Instant::now();
        store.append(vec![ev(
            &format!("m{i}"),
            "s0",
            kind::MESSAGE_CREATED,
            json!({ "id": format!("m{i}"), "role": "user" }),
        )])?;
        took.push(started.elapsed());
        let after = catalog_bytes(dir.path());
        if after.0 != before.0 || after.1 != before.1 {
            idx_rewrites += 1;
            idx_bytes += after.1;
        }
        log_bytes += after.2.saturating_sub(before.2);
    }
    took.sort_unstable();
    let p50 = took[took.len() / 2];
    println!(
        "sessions={n} appends={appends} append_p50={p50:?} index_json_rewrites={idx_rewrites} index_json_bytes_per_append={} journal_bytes_per_append={}",
        idx_bytes / u64::from(appends),
        log_bytes / u64::from(appends)
    );
    Ok(p50)
}

fn journal_len(dir: &std::path::Path) -> u64 {
    std::fs::metadata(dir.join("store/index.log")).map_or(0, |m| m.len())
}

fn ids(sessions: &[Session]) -> Vec<&str> {
    sessions.iter().map(|s| s.id.as_str()).collect()
}

fn journal_growth_per_append(sessions: usize) -> R<u64> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(
        (0..sessions)
            .map(|i| created(&format!("c{i}"), &format!("s{i}")))
            .collect(),
    )?;
    let index = std::fs::read(dir.path().join("store/index.json"))?;
    let before = journal_len(dir.path());
    let appends = 10;
    for i in 0..appends {
        store.append(vec![ev(
            &format!("m{i}"),
            "s0",
            kind::MESSAGE_CREATED,
            json!({ "id": format!("m{i}"), "role": "user" }),
        )])?;
    }
    assert_eq!(std::fs::read(dir.path().join("store/index.json"))?, index);
    Ok((journal_len(dir.path()) - before) / appends)
}

#[test]
fn appends_journal_only_touched_sessions_without_rewriting_the_index() -> R {
    let few = journal_growth_per_append(5)?;
    let many = journal_growth_per_append(500)?;
    assert!(few > 0);
    assert!(many <= few + 16, "few={few} many={many}");
    Ok(())
}

#[test]
fn other_stores_and_readers_see_journaled_sessions_deletions_and_head() -> R {
    let dir = tempfile::tempdir()?;
    let mut a = Store::open(dir.path())?;
    a.append(vec![created("c1", "s1")])?;
    let mut b = Store::open(dir.path())?;
    let r = Reader::open_read_only(dir.path())?;
    let shared = a.reader()?;
    let index = std::fs::read(dir.path().join("store/index.json"))?;

    b.append(vec![created("c2", "s2")])?;
    assert_eq!(ids(&r.sessions()?.val), ["s1", "s2"]);
    assert_eq!(r.head()?, 2);

    b.append(vec![ev("d1", "s1", kind::SESSION_DELETED, json!({}))])?;
    assert_eq!(ids(&r.sessions()?.val), ["s2"]);
    assert_eq!(r.head()?, 3);

    assert_eq!(a.append(vec![created("c3", "s3")])?[0].stream_seq, 4);
    assert_eq!(ids(&shared.sessions()?.val), ["s2", "s3"]);
    assert!(shared.aggregate("s1")?.is_empty());
    assert_eq!(shared.head()?, 4);
    assert_eq!(ids(&r.sessions()?.val), ["s2", "s3"]);
    b.append(vec![created("c4", "s4")])?;
    assert_eq!(ids(&b.reader()?.sessions()?.val), ["s2", "s3", "s4"]);
    assert_eq!(std::fs::read(dir.path().join("store/index.json"))?, index);
    Ok(())
}

#[test]
fn a_torn_journal_tail_is_tolerated_and_nothing_is_lost_across_reopen() -> R {
    let dir = tempfile::tempdir()?;
    let mut a = Store::open(dir.path())?;
    let mut b = Store::open(dir.path())?;
    a.append(vec![created("c1", "s1")])?;
    let torn_at = journal_len(dir.path());
    std::fs::OpenOptions::new()
        .append(true)
        .open(dir.path().join("store/index.log"))?
        .write_all(br#"{"head":99,"floor":0,"aggs":["#)?;

    let r = Reader::open_read_only(dir.path())?;
    assert_eq!(ids(&r.sessions()?.val), ["s1"]);
    assert_eq!(r.head()?, 1);

    b.append(vec![created("c2", "s2")])?;
    assert!(journal_len(dir.path()) > torn_at);
    assert_eq!(ids(&r.sessions()?.val), ["s1", "s2"]);
    a.append(vec![created("c3", "s3")])?;
    assert_eq!(ids(&a.reader()?.sessions()?.val), ["s1", "s2", "s3"]);
    let live = state(&r)?;
    drop((a, b, r));

    let mut reopened = Store::open(dir.path())?;
    assert_eq!(journal_len(dir.path()), 0);
    assert_eq!(state(&reopened.reader()?)?, live);
    reopened.rebuild()?;
    assert_eq!(state(&reopened.reader()?)?, live);
    assert_eq!(state(&Reader::open_read_only(dir.path())?)?, live);
    Ok(())
}

#[test]
fn a_large_journal_compacts_into_the_index() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![created("c1", "s1")])?;
    let title = "t".repeat(200_000);
    for i in 0..8 {
        store.append(vec![ev(
            &format!("u{i}"),
            "s1",
            kind::SESSION_UPDATED,
            json!({ "title": format!("{i}{title}") }),
        )])?;
    }
    assert!(journal_len(dir.path()) < 1 << 20);
    let index: Value = serde_json::from_str(&std::fs::read_to_string(
        dir.path().join("store/index.json"),
    )?)?;
    assert!(index["head"].as_i64() >= Some(6));
    let r = Reader::open_read_only(dir.path())?;
    let title7 = format!("7{title}");
    assert_eq!(r.session("s1")?.val.map(|s| s.title), Some(title7.clone()));
    drop(store);
    let reopened = Store::open(dir.path())?;
    assert_eq!(
        reopened.reader()?.session("s1")?.val.map(|s| s.title),
        Some(title7)
    );
    Ok(())
}

#[test]
fn a_store_whose_journal_is_ignored_recovers_from_session_files() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![created("c1", "s1"), created("c2", "s2")])?;
    store.append(vec![
        ev("d1", "s1", kind::SESSION_DELETED, json!({})),
        created("c3", "s3"),
    ])?;
    let live = state(&store.reader()?)?;
    std::fs::remove_file(dir.path().join("store/index.log"))?;
    drop(store);

    let mut reopened = Store::open(dir.path())?;
    assert_eq!(state(&reopened.reader()?)?, live);
    assert_eq!(reopened.append(vec![created("c4", "s4")])?[0].stream_seq, 5);
    Ok(())
}

#[test]
fn events_where_scans_unloaded_sessions_without_loading_them() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("c1", "s1"),
        ev(
            "t1",
            "s1",
            "task.updated",
            json!({ "task": { "id": "a", "kind": "resumed" } }),
        ),
        ev(
            "t2",
            "s1",
            "task.updated",
            json!({ "task": { "id": "b", "kind": "shell" } }),
        ),
        created("c2", "s2"),
        ev(
            "t3",
            "s2",
            "task.updated",
            json!({ "task": { "id": "c", "kind": "resumed" } }),
        ),
        ev("p2", "s2", "prompt.queued", json!({ "request_id": "r2" })),
    ])?;
    drop(store);

    let reopened = Store::open(dir.path())?;
    let r = reopened.reader()?;
    let hits = r.events_where("task.updated", "$.task.kind", "resumed")?;
    let ids: Vec<&str> = hits.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["t1", "t3"]);
    let scanned = r.scan_of("s2", &["task.updated", "prompt.queued"])?;
    let ids: Vec<&str> = scanned.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["t3", "p2"]);
    assert_eq!(reopened.loaded_sessions_count(), 0);

    let all = r.aggregate("s1")?;
    let ids: Vec<&str> = all.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["c1", "t1", "t2"]);
    assert_eq!(reopened.loaded_sessions_count(), 1);
    let hits = r.events_where("task.updated", "$.task.kind", "resumed")?;
    let ids: Vec<&str> = hits.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["t1", "t3"]);
    assert_eq!(r.scan_of("s1", &["task.updated"])?.len(), 2);
    Ok(())
}

fn append_raw(path: &std::path::Path, bytes: &[u8]) -> R {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)?
        .write_all(bytes)?;
    Ok(())
}

fn listed(store: &Store) -> R<Vec<String>> {
    let sessions = store.reader()?.sessions()?.val;
    Ok(sessions.into_iter().map(|s| s.id).collect())
}

#[test]
fn only_an_unclean_write_makes_the_next_append_scan_the_sessions_folder() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut other = Store::open(dir.path())?;
    store.append(vec![created("e1", "a")])?;
    let line = std::fs::read_to_string(plasma_store::aggregate_path(dir.path(), "a"))?;
    let mut orphan: Value = serde_json::from_str(&line)?;
    orphan["stream_seq"] = json!(10);
    orphan["id"] = json!("orphan");
    orphan["aggregate_id"] = json!("lost");
    std::fs::write(
        plasma_store::aggregate_path(dir.path(), "lost"),
        format!("{orphan}\n"),
    )?;

    assert_eq!(store.append(vec![created("e2", "b")])?[0].stream_seq, 2);
    assert_eq!(listed(&store)?, ["a", "b"]);

    let lock = dir.path().join("store/.write.lock");
    assert_eq!(std::fs::metadata(&lock)?.len(), 0);
    std::fs::write(&lock, "1")?;
    assert_eq!(store.append(vec![created("e3", "c")])?[0].stream_seq, 11);
    assert_eq!(std::fs::metadata(&lock)?.len(), 0);
    assert_eq!(other.append(vec![created("e4", "d")])?[0].stream_seq, 12);
    for store in [&store, &other] {
        let mut ids = listed(store)?;
        ids.sort();
        assert_eq!(ids, ["a", "b", "c", "d", "lost"]);
    }
    Ok(())
}

#[test]
fn an_append_is_saved_when_the_index_cannot_be_rewritten() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![created("c1", "s1")])?;
    let blocker = dir
        .path()
        .join(format!("store/.index.{}.tmp", std::process::id()));
    std::fs::create_dir(&blocker)?;

    let title = "t".repeat(200_000);
    let rename = |i: usize| {
        vec![ev(
            &format!("u{i}"),
            "s1",
            kind::SESSION_UPDATED,
            json!({ "title": format!("{i}{title}") }),
        )]
    };
    for i in 0..7 {
        store.append(rename(i))?;
    }
    assert!(journal_len(dir.path()) > 1 << 20);
    assert!(store.take_warnings()[0].contains("could not save the session index"));
    assert!(matches!(store.append(rename(6)), Err(Error::Duplicate(_))));

    let second = Store::open(dir.path())?;
    assert_eq!(second.reader()?.aggregate("s1")?.len(), 8);
    assert_eq!(second.take_warnings().len(), 1);

    std::fs::remove_dir(&blocker)?;
    store.append(rename(7))?;
    assert_eq!(journal_len(dir.path()), 0);
    assert!(store.take_warnings().is_empty());
    assert_eq!(second.reader()?.aggregate("s1")?.len(), 9);
    Ok(())
}

#[test]
fn an_append_is_saved_when_the_journal_cannot_be_written() -> R {
    let dir = tempfile::tempdir()?;
    let mut a = Store::open(dir.path())?;
    a.append(vec![created("e1", "s1")])?;
    let mut b = Store::open(dir.path())?;
    b.append(vec![created("e2", "s2")])?;

    let journal = dir.path().join("store/index.log");
    let writable = std::fs::metadata(&journal)?.permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(&journal, read_only)?;
    let first = a.append(vec![created("e3", "s3")])?;
    let next = b.append(vec![created("e4", "s4")])?;
    std::fs::set_permissions(&journal, writable)?;

    assert_eq!((first[0].stream_seq, next[0].stream_seq), (3, 4));
    assert!(a.take_warnings()[0].contains("could not save the session index"));
    assert_eq!(listed(&b)?, ["s1", "s2", "s3", "s4"]);
    a.append(vec![created("e5", "s5")])?;
    assert_eq!(listed(&a)?, ["s1", "s2", "s3", "s4", "s5"]);
    assert!(a.take_warnings().is_empty());
    Ok(())
}

#[test]
fn a_damaged_index_file_is_rebuilt_from_the_session_files() -> R {
    for name in ["index.json", "index.log"] {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        store.append(vec![created("e1", "s1")])?;
        let mut store = Store::open(dir.path())?;
        store.append(vec![created("e2", "s2")])?;
        let running = Reader::open_read_only(dir.path())?;
        drop(store);

        let path = dir.path().join("store").join(name);
        if name == "index.json" {
            std::fs::write(&path, vec![0; std::fs::read(&path)?.len()])?;
        } else {
            append_raw(&path, b"{broken}\n")?;
        }
        let damaged = std::fs::read(&path)?;
        assert_eq!(ids(&running.sessions()?.val), ["s1", "s2"], "{name}");
        let fresh = Reader::open_read_only(dir.path())?;
        assert_eq!(ids(&fresh.sessions()?.val), ["s1", "s2"], "{name}");
        assert_eq!(std::fs::read(&path)?, damaged, "{name}");

        let store = Store::open(dir.path())?;
        assert_eq!(listed(&store)?, ["s1", "s2"], "{name}");
        let warnings = store.take_warnings();
        assert_eq!(warnings.len(), 1, "{name}");
        assert!(warnings[0].contains(&path.display().to_string()), "{name}");

        let mut again = Store::open(dir.path())?;
        assert!(again.take_warnings().is_empty(), "{name}");
        assert_eq!(listed(&again)?, ["s1", "s2"], "{name}");
        assert_eq!(again.append(vec![created("e3", "s3")])?[0].stream_seq, 3);
    }
    Ok(())
}

#[test]
fn a_damaged_session_is_skipped_and_its_file_is_left_alone() -> R {
    for bad in [&b"{broken}\n"[..], b"\xff\n"] {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        store.append(vec![created("e1", "s1"), created("e2", "s2")])?;
        let before = Reader::open_read_only(dir.path())?;
        drop(store);
        let path = plasma_store::aggregate_path(dir.path(), "s1");
        append_raw(&path, bad)?;
        let bytes = std::fs::read(&path)?;

        assert!(matches!(before.aggregate("s1"), Err(Error::Damaged(p, _)) if p == path));
        assert_eq!(before.aggregate("s2")?.len(), 1);
        let mut store = Store::open(dir.path())?;
        assert_eq!(listed(&store)?, ["s2"]);
        let warnings = store.take_warnings();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(&path.display().to_string()));

        let update = |id: &str, sid: &str| vec![ev(id, sid, kind::SESSION_UPDATED, json!({}))];
        assert!(matches!(
            store.append(update("e3", "s1")),
            Err(Error::Damaged(p, _)) if p == path
        ));
        assert_eq!(store.append(update("e4", "s2"))?[0].stream_seq, 3);
        assert!(matches!(
            store.reader()?.aggregate("s1"),
            Err(Error::Damaged(..))
        ));
        assert!(!store.reader()?.readable("s1")?);
        let fresh = Reader::open_read_only(dir.path())?;
        assert_eq!(ids(&fresh.sessions()?.val), ["s2"]);
        drop(store);

        drop(Store::open(dir.path())?);
        let index = std::fs::metadata(dir.path().join("store/index.json"))?.modified()?;
        let again = Store::open(dir.path())?;
        assert_eq!(again.take_warnings(), warnings);
        assert_eq!(
            std::fs::metadata(dir.path().join("store/index.json"))?.modified()?,
            index
        );
        assert_eq!(std::fs::read(&path)?, bytes);
    }
    Ok(())
}
