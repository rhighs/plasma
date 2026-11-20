#![allow(clippy::unwrap_used)]

use plasma_store::{NewEvent, Store, kind};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

fn event(id: impl Into<String>, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id.into(),
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    }
}

#[test]
fn colliding_public_ids_traverse_each_message_once() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title":"pagination", "directory":"/tmp"}),
        ),
        event(
            "oldest",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user","request_id":"r0"}),
        ),
        event(
            "user",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"user","request_id":"shared"}),
        ),
        event(
            "assistant",
            kind::MESSAGE_CREATED,
            json!({"id":"shared","role":"assistant"}),
        ),
        event(
            "namespace",
            kind::MESSAGE_CREATED,
            json!({"id":"m2","role":"user","request_id":"message:m1"}),
        ),
    ])?;
    let db = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    db.execute("UPDATE messages SET created = 10", [])?;
    let reader = store.reader()?;
    for (asc, expected) in [
        (false, ["m2", "shared", "m1", "m0"]),
        (true, ["m0", "m1", "shared", "m2"]),
    ] {
        let mut cursor = None;
        let mut seen = Vec::new();
        for _ in 0..4 {
            let page = reader
                .message_page("s", asc, cursor.as_deref(), 1)?
                .val
                .unwrap();
            assert_eq!(page.messages.len(), 1);
            seen.push(page.messages[0].id.clone());
            cursor = page.next;
        }
        assert_eq!(seen, expected);
        assert!(cursor.is_none());
    }
    assert!(
        reader
            .message_page("s", false, Some("shared"), 1)?
            .val
            .is_none()
    );
    assert_eq!(
        reader
            .message_page("s", true, Some("r0"), 1)?
            .val
            .unwrap()
            .messages[0]
            .id,
        "m1"
    );
    Ok(())
}

#[test]
fn page_selects_before_hydrating_and_keeps_a_snapshot_head() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut events = vec![event(
        "session",
        kind::SESSION_CREATED,
        json!({"title":"pagination", "directory":"/tmp"}),
    )];
    for i in 0..1000 {
        events.push(event(
            format!("created{i}"),
            kind::MESSAGE_CREATED,
            json!({"id":format!("m{i}"),"role":"user","request_id":format!("r{i}")}),
        ));
        events.push(event(format!("part{i}"), kind::MESSAGE_PART_UPDATED,
            json!({"message_id":format!("m{i}"),"id":format!("p{i}"),"kind":"text","data":{"text":"界".repeat(3000)}})));
        events.push(event(
            format!("step{i}"),
            "step.finished",
            json!({"message_id":format!("m{i}"),"usage":{"input":i},"payload":"x".repeat(8000)}),
        ));
    }
    store.append(events)?;
    let reader = store.reader()?;
    let all_parts: usize = reader
        .messages("s")?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .map(|p| p.data.to_string().len())
        .sum();
    let all_events: usize = reader
        .aggregate("s")?
        .iter()
        .map(|e| e.data.to_string().len())
        .sum();
    let db = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    db.execute("UPDATE messages SET created = 10", [])?;
    db.execute(
        "UPDATE message_parts SET data = 'invalid json' WHERE message_id = 'm0'",
        [],
    )?;
    let reader = store.reader()?;
    let page = reader.message_page("s", false, None, 1)?;
    assert_eq!(page.at, reader.head()?);
    let page = page.val.unwrap();
    assert_eq!(page.next.as_deref(), Some("r999"));
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].id, "m999");
    assert_eq!(page.messages[0].parts.len(), 1);
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].id, "step999");
    let page_parts: usize = page
        .messages
        .iter()
        .flat_map(|m| &m.parts)
        .map(|p| p.data.to_string().len())
        .sum();
    let page_events: usize = page.events.iter().map(|e| e.data.to_string().len()).sum();
    assert_eq!(all_parts, page_parts * 1000);
    assert!(all_events > page_events * 1000);
    eprintln!(
        "hydrated JSON bytes: full parts={all_parts}, events={all_events}; page=1 parts={page_parts}, events={page_events}"
    );
    let page = reader
        .message_page("s", false, Some("r999"), 2)?
        .val
        .unwrap();
    assert_eq!(
        page.messages
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["m997", "m998"]
    );
    assert_eq!(page.next.as_deref(), Some("r997"));
    assert!(
        reader
            .message_page("s", false, Some("m999"), 1)?
            .val
            .is_none()
    );
    assert!(
        reader
            .message_page("s", true, Some("r999"), 1)?
            .val
            .unwrap()
            .messages
            .is_empty()
    );
    assert!(
        reader
            .message_page("s", false, Some("r0"), 1)?
            .val
            .unwrap()
            .next
            .is_none()
    );
    assert!(reader.message_page("s", true, None, 1).is_err());
    assert!(
        reader
            .message_page("other", false, None, 1)?
            .val
            .unwrap()
            .messages
            .is_empty()
    );
    Ok(())
}

#[test]
fn a_turn_failure_without_a_message_rides_the_page_that_reaches_it() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title":"t", "directory":"/tmp"}),
        ),
        event(
            "u0",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user","request_id":"r0"}),
        ),
        event(
            "f0",
            "step.failed",
            json!({"turn_id":"t0","step":1,"message_id":null,"error":"old failure"}),
        ),
        event(
            "a1",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"assistant"}),
        ),
        event(
            "f1",
            "step.failed",
            json!({"turn_id":"t1","step":1,"message_id":null,"error":"provider login failed","retryable":true}),
        ),
        event(
            "f2",
            "step.failed",
            json!({"turn_id":"t2","step":1,"message_id":null,"error":"Step interrupted","aborted":true,"by":"restart"}),
        ),
    ])?;
    let db = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    db.execute(
        "UPDATE messages SET created = CASE id WHEN 'm0' THEN 10 ELSE 20 END",
        [],
    )?;
    db.execute("UPDATE events SET created = 15 WHERE id = 'f0'", [])?;
    db.execute("UPDATE events SET created = 30 WHERE id IN ('f1','f2')", [])?;
    let reader = store.reader()?;

    let page = reader.message_page("s", false, None, 1)?.val.unwrap();
    assert_eq!(
        page.messages
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["m1"]
    );
    let failed: Vec<_> = page
        .events
        .iter()
        .filter(|e| e.kind == "step.failed")
        .map(|e| e.data["error"].clone())
        .collect();
    assert_eq!(
        failed,
        [json!("provider login failed")],
        "the newest failure rides the newest page; the interrupt a restart recorded stays quiet"
    );

    let page = reader.message_page("s", false, None, 20)?.val.unwrap();
    let older = page
        .events
        .iter()
        .filter(|e| e.kind == "step.failed" && e.id == "f0")
        .count();
    assert_eq!(older, 1, "an older failure rides the page covering it");
    Ok(())
}

#[test]
fn a_subagent_turn_failure_shows_on_an_empty_page() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "s",
            kind::SESSION_CREATED,
            json!({"title":"child","directory":"/tmp"}),
        ),
        event(
            "f",
            "step.failed",
            json!({"turn_id":"t","step":1,"message_id":null,"error":"provider login failed"}),
        ),
    ])?;
    let reader = store.reader()?;
    let page = reader.message_page("s", false, None, 20)?.val.unwrap();
    assert!(page.messages.is_empty());
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].data["error"], "provider login failed");
    Ok(())
}

#[test]
fn equal_timestamp_hooks_page_newest_first_like_messages() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let hook = |id: &str| {
        event(
            id,
            "hook.decision",
            json!({"source":"aclp","outcome":{"type":"allow"}}),
        )
    };
    store.append(vec![
        event(
            "s",
            kind::SESSION_CREATED,
            json!({"title":"pagination", "directory":"/tmp"}),
        ),
        event(
            "c0",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user","request_id":"r0"}),
        ),
        hook("hook1"),
        event(
            "c1",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"assistant"}),
        ),
        hook("hook2"),
    ])?;
    let db = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    db.execute("UPDATE messages SET created = 10", [])?;
    db.execute("UPDATE events SET created = 10", [])?;
    let reader = store.reader()?;
    for (asc, expected) in [
        (false, ["m1", "m0", "hook2", "hook1"]),
        (true, ["hook1", "hook2", "m0", "m1"]),
    ] {
        let mut cursor = None;
        let mut seen = Vec::new();
        for _ in 0..4 {
            let page = reader
                .message_page("s", asc, cursor.as_deref(), 1)?
                .val
                .unwrap();
            seen.extend(page.messages.iter().map(|m| m.id.clone()));
            seen.extend(
                page.events
                    .iter()
                    .filter(|e| e.kind == "hook.decision")
                    .map(|e| e.id.clone()),
            );
            cursor = page.next;
        }
        assert_eq!(seen, expected, "asc={asc}");
        assert!(cursor.is_none());
    }
    Ok(())
}
