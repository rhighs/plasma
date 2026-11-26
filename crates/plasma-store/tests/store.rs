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
fn concurrent_stores_and_read_only_readers_share_one_directory() -> R {
    let dir = tempfile::tempdir()?;
    assert!(Reader::open_read_only(dir.path()).is_err());
    let mut s1 = Store::open(dir.path())?;
    s1.append(vec![created("e1", "s1")])?;
    let r = Reader::open_read_only(dir.path())?;
    let mut s2 = Store::open(dir.path())?;
    s2.append(vec![created("e2", "s2")])?;
    assert_eq!(r.sessions()?.val.len(), 2);
    assert_eq!(s1.reader()?.sessions()?.val.len(), 1);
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
