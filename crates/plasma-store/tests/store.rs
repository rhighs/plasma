use std::sync::{Arc, Mutex};
use std::thread;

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
fn append_replays_in_order() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let out = store.append(vec![
        created("e1", "s1"),
        ev(
            "e2",
            "s1",
            kind::SESSION_UPDATED,
            json!({ "title": "renamed" }),
        ),
        ev(
            "e3",
            "s1",
            kind::SESSION_UPDATED,
            json!({ "status": "running" }),
        ),
    ])?;
    let replay = store.reader()?.aggregate("s1")?;
    assert_eq!(replay, out);
    assert_eq!(
        replay.iter().map(|e| e.aggregate_seq).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert!(replay.windows(2).all(|w| w[0].stream_seq < w[1].stream_seq));
    Ok(())
}

#[test]
fn concurrent_appends_take_distinct_slots() -> R {
    let dir = tempfile::tempdir()?;
    let store = Arc::new(Mutex::new(Store::open(dir.path())?));
    store
        .lock()
        .map_err(|_| "poisoned")?
        .append(vec![created("c", "s1")])?;
    let handles: Vec<_> = (0..8)
        .map(|t| {
            let store = Arc::clone(&store);
            thread::spawn(move || -> Result<(), String> {
                for i in 0..10 {
                    let e = ev(&format!("t{t}-{i}"), "s1", kind::SESSION_UPDATED, json!({}));
                    store
                        .lock()
                        .map_err(|e| e.to_string())?
                        .append(vec![e])
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            })
        })
        .collect();
    for h in handles {
        h.join().map_err(|_| "thread panicked")??;
    }
    let reader = store.lock().map_err(|_| "poisoned")?.reader()?;
    let seqs: Vec<i64> = reader
        .aggregate("s1")?
        .iter()
        .map(|e| e.aggregate_seq)
        .collect();
    assert_eq!(seqs, (0..81).collect::<Vec<_>>());
    Ok(())
}

#[test]
fn duplicate_event_id_is_rejected() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![created("e1", "s1")])?;
    let err = store.append(vec![created("e1", "s2")]);
    assert!(matches!(err, Err(Error::Duplicate(id)) if id == "e1"));
    Ok(())
}

#[test]
fn second_open_is_locked_until_drop() -> R {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    assert!(matches!(Store::open(dir.path()), Err(Error::Locked(_))));
    drop(store);
    Store::open(dir.path())?;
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
            json!({ "model": "m", "status": "running" }),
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
        ev("e11", "s2", kind::SESSION_DELETED, json!({})),
        ev("e12", "s9", "workflow.started", json!({ "anything": true })),
    ])?;
    let reader = store.reader()?;
    let live = state(&reader)?;
    assert_eq!(live.0.len(), 1);
    let msgs = &live.1[0].1;
    assert_eq!(
        msgs.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["m1", "m2"]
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

    store.rebuild()?;
    assert_eq!(state(&reader)?, live);

    drop(reader);
    drop(store);
    let store = Store::open(dir.path())?;
    assert_eq!(state(&store.reader()?)?, live);
    Ok(())
}

#[test]
fn snapshot_reports_its_watermark() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![created("e1", "s1"), created("e2", "s2")])?;
    let reader = store.reader()?;
    let snap = reader.sessions()?;
    assert_eq!(snap.at, 2);
    assert_eq!(snap.val.len(), 2);

    let later = store.append(vec![created("e3", "s3")])?;
    assert_eq!(reader.events_after(snap.at, 100)?, Tail::Events(later));
    assert_eq!(
        reader.events_after(reader.head()?, 100)?,
        Tail::Events(vec![])
    );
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
fn a_compaction_projects_a_checkpoint_message_in_order() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        created("e1", "s1"),
        ev(
            "e2",
            "s1",
            kind::MESSAGE_CREATED,
            json!({ "id": "m1", "role": "user" }),
        ),
        ev(
            "e3",
            "s1",
            kind::SESSION_COMPACTED,
            json!({ "id": "c1", "summary": "goal: ship", "reason": "auto" }),
        ),
    ])?;
    let msgs = store.reader()?.messages("s1")?.val;
    let ids: Vec<(&str, &str)> = msgs
        .iter()
        .map(|m| (m.id.as_str(), m.role.as_str()))
        .collect();
    assert_eq!(ids, [("m1", "user"), ("c1", "compaction")]);
    assert_eq!(msgs[1].data["reason"], "auto");
    assert_eq!(msgs[1].parts.len(), 1);
    assert_eq!(msgs[1].parts[0].kind, "summary");
    assert_eq!(msgs[1].parts[0].data["text"], "goal: ship");
    let live = state(&store.reader()?)?;
    store.rebuild()?;
    assert_eq!(state(&store.reader()?)?, live);
    Ok(())
}

#[test]
fn session_metadata_is_replaced_whole_and_survives_other_updates_and_a_rebuild() -> R {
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

    store.rebuild()?;
    let got = store.reader()?.session("s1")?.val.ok_or("no session")?;
    assert_eq!(got.metadata, Some(want));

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
