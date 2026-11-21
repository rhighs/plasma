use plasma_store::{Error, Message, NewEvent, Reader, Session, Store, Tail, kind};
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
fn a_newer_schema_is_rejected_without_touching_the_database() -> R {
    let supported: u32 = {
        let dir = tempfile::tempdir()?;
        drop(Store::open(dir.path())?);
        rusqlite::Connection::open(dir.path().join("kernel.db"))?.query_row(
            "PRAGMA user_version",
            [],
            |row| row.get(0),
        )?
    };
    for mode in ["delete", "wal"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("kernel.db");
        let conn = rusqlite::Connection::open(&path)?;
        conn.pragma_update_and_check(None, "journal_mode", mode, |row| row.get::<_, String>(0))?;
        conn.execute_batch(
            "CREATE TABLE sentinel (id INTEGER PRIMARY KEY, note TEXT);
             INSERT INTO sentinel (note) VALUES ('kept'), ('too');",
        )?;
        conn.pragma_update(None, "user_version", supported + 1)?;
        drop(conn);
        let before = std::fs::read(&path)?;

        assert!(
            matches!(
                Store::open(dir.path()),
                Err(Error::NewerSchema { found, supported: max }) if found == supported + 1 && max == supported
            ),
            "{mode}"
        );
        assert!(
            std::fs::read(&path)? == before,
            "{mode}: the database file changed"
        );
        let mut files = std::fs::read_dir(dir.path())?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<Vec<_>, _>>()?;
        files.sort();
        assert_eq!(files, ["kernel.db", "kernel.lock"], "{mode}");
        let conn = rusqlite::Connection::open(&path)?;
        let journal: String = conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        assert_eq!(journal, mode);
        let notes: Vec<String> = conn
            .prepare("SELECT note FROM sentinel ORDER BY id")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(notes, ["kept", "too"]);
    }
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

    let dup = store.append(vec![created("e2", "s2"), created("e1", "s3")]);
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
fn a_read_only_reader_needs_no_lock() -> R {
    let dir = tempfile::tempdir()?;
    assert!(Reader::open_read_only(dir.path()).is_err());
    let mut s = Store::open(dir.path())?;
    s.append(vec![created("e1", "s1")])?;
    let r = Reader::open_read_only(dir.path())?;
    assert!(matches!(Store::open(dir.path()), Err(Error::Locked(_))));
    s.append(vec![created("e2", "s2")])?;
    assert_eq!(r.sessions()?.val.len(), 2);
    drop(s);
    drop(r);
    let r = Reader::open_read_only(dir.path())?;
    assert_eq!(r.aggregate("s1")?.len(), 1);
    Ok(())
}

#[test]
fn events_with_reads_only_the_requested_kind_in_stream_order() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("e1", "s1"),
        ev("e2", "s1", "workflow.linked", json!({ "run_id": "r1" })),
        created("e3", "s2"),
        ev("e4", "s2", "workflow.linked", json!({ "run_id": "r2" })),
    ])?;

    let events = store.reader()?.events_with("workflow.linked")?;
    assert_eq!(
        events
            .iter()
            .map(|event| event.id.as_str())
            .collect::<Vec<_>>(),
        ["e2", "e4"]
    );
    Ok(())
}

#[test]
fn owner_finds_the_aggregate_inside_an_event_id() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("e1", "ses_a"),
        ev("prompt:ses_a:p1", "ses_a", "prompt.queued", json!({})),
        ev("prompt:ses_a:p10", "ses_a", "prompt.queued", json!({})),
    ])?;
    let r = store.reader()?;
    assert_eq!(r.owner("prompt:", ":p1")?.as_deref(), Some("ses_a"));
    assert_eq!(r.owner("prompt:", ":p2")?, None);
    assert_eq!(r.owner("other:", ":p1")?, None);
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
    assert_eq!(got.metadata, Some(want.clone()));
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
fn incident_limits_durable_metadata_and_omits_payloads() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let sid = "10000000-0000-4000-8000-000000000000";
    let mid = "msg_00000000000000001";
    let mut events = vec![
        created("root", sid),
        ev(
            "running",
            sid,
            kind::SESSION_UPDATED,
            json!({"status": "running"}),
        ),
        ev(
            "turn",
            sid,
            "turn.started",
            json!({"turn_id": "turn_00000000000000001"}),
        ),
        ev(
            "step",
            sid,
            "step.started",
            json!({"step": 1, "message_id": mid}),
        ),
        ev(
            "message",
            sid,
            kind::MESSAGE_CREATED,
            json!({"id": mid, "role": "assistant"}),
        ),
        ev(
            "retry",
            sid,
            "step.retrying",
            json!({"model_call_id": mid, "attempt": 2, "of": 3, "next_at": 100, "error": "PRIVATE_FIXTURE"}),
        ),
    ];
    store.append(std::mem::take(&mut events))?;
    let phase_reader = Reader::open_read_only(dir.path())?;
    let phase = || -> R<String> {
        let snapshot = phase_reader.incident(sid)?.val.ok_or("missing incident")?;
        Ok(snapshot["session"]["active_turn"]["recorded_phase"]
            .as_str()
            .ok_or("missing phase")?
            .to_owned())
    };
    assert_eq!(phase()?, "step_open");
    store.append(vec![ev(
        "provider-begin",
        sid,
        "step.provider.started",
        json!({"message_id": mid}),
    )])?;
    assert_eq!(phase()?, "provider_in_flight");
    store.append(vec![ev(
        "provider-end",
        sid,
        "step.provider.finished",
        json!({"message_id": mid}),
    )])?;
    assert_eq!(phase()?, "step_open");
    for i in 0..33 {
        events.push(ev(
            &format!("message-{i}"),
            sid,
            kind::MESSAGE_CREATED,
            json!({"id": format!("msg_{:017x}", i + 2), "role": "user", "text": "PRIVATE_FIXTURE"}),
        ));
    }
    for i in 0..17 {
        let child = format!("00000000-0000-4000-8000-{i:012x}");
        events.push(ev(
            &format!("child-{i}"),
            &child,
            kind::SESSION_CREATED,
            json!({"parent_id": sid, "title": "PRIVATE_FIXTURE", "directory": "/tmp"}),
        ));
        events.push(ev(&format!("tool-{i}"), sid, kind::MESSAGE_PART_UPDATED,
            json!({"message_id": mid, "id": format!("tool-{i}"), "kind": "tool", "data": {"status": "running", "input": "PRIVATE_FIXTURE"}})));
    }
    events.extend([
        ev(
            "permission",
            sid,
            "request.opened",
            json!({"request_id": "one", "type": "permission", "subject": "PRIVATE_FIXTURE"}),
        ),
        ev(
            "question",
            sid,
            "request.opened",
            json!({"request_id": "two", "type": "question", "questions": ["PRIVATE_FIXTURE"]}),
        ),
        ev(
            "answer",
            sid,
            "request.resolved",
            json!({"request_id": "two", "reply": "PRIVATE_FIXTURE"}),
        ),
    ]);
    store.append(events)?;
    let reader = Reader::open_read_only(dir.path())?;
    let snapshot = reader.incident("last")?;
    assert_eq!(snapshot.at, reader.head()?);
    let incident = snapshot.val.ok_or("missing incident")?;
    assert_eq!(incident["session"]["id"], sid);
    assert_eq!(incident["children"].as_array().map(Vec::len), Some(16));
    assert_eq!(incident["children_truncated"], true);
    assert_eq!(
        incident["transcript"]["messages"].as_array().map(Vec::len),
        Some(32)
    );
    assert_eq!(incident["transcript"]["truncated"], true);
    let step = &incident["session"]["active_turn"]["step"];
    assert_eq!(step["last_recorded_retry"]["attempt"], 2);
    assert_eq!(
        incident["session"]["active_turn"]["recorded_phase"],
        "tool_running"
    );
    assert_eq!(step["unfinished_tool_parts"], 16);
    assert_eq!(step["unfinished_tool_parts_truncated"], true);
    assert_eq!(
        incident["session"]["active_turn"]["recorded_pending_requests"],
        json!({"permissions": 1, "questions": 0})
    );
    assert!(!incident.to_string().contains("PRIVATE_FIXTURE"));
    assert!(reader.incident("unknown")?.val.is_none());
    Ok(())
}

#[test]
fn latest_with_skips_deleted_sessions_before_the_limit() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("c1", "live"),
        ev("l1", "live", "x.linked", json!({})),
        created("c2", "gone"),
        ev("l2", "gone", "x.linked", json!({})),
        ev("d2", "gone", kind::SESSION_DELETED, json!({})),
    ])?;
    let got = store.reader()?.latest_with("x.linked", 1)?;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].aggregate_id, "live");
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
