#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use plasma_store::{NewEvent, Store, kind};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

fn event(sid: &str, id: impl Into<String>, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id.into(),
        aggregate_id: sid.into(),
        kind: kind.into(),
        version: 1,
        data,
    }
}

fn file_part(sid: &str, id: &str, mid: &str, path: &str, mtime: u64) -> NewEvent {
    event(
        sid,
        format!("e-{id}"),
        kind::MESSAGE_PART_UPDATED,
        json!({
            "message_id": mid,
            "id": id,
            "kind": "tool",
            "data": { "call_id": id, "name": "read", "status": "completed",
                "output": "x", "file": { "path": path, "mtime": mtime } },
        }),
    )
}

#[test]
fn stamps_follow_the_newest_part_that_saw_each_file() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "s",
            "created",
            kind::SESSION_CREATED,
            json!({"title":"t","directory":"/tmp"}),
        ),
        event("s", "m0", kind::MESSAGE_CREATED, json!({"id":"m0","role":"user"})),
        event("s", "m1", kind::MESSAGE_CREATED, json!({"id":"m1","role":"assistant"})),
        file_part("s", "tool:a", "m1", "/w/a.txt", 10),
        file_part("s", "tool:b", "m1", "/w/b.txt", 5),
        event(
            "s",
            "reminder:0",
            kind::MESSAGE_PART_UPDATED,
            json!({
                "message_id": "m0",
                "id": "reminder:0",
                "kind": "text",
                "data": { "text": "changed", "synthetic": true, "file": { "path": "/w/a.txt", "mtime": 20 } },
            }),
        ),
    ])?;
    let reader = store.reader()?;
    assert_eq!(
        reader.stamps("s")?,
        BTreeMap::from([
            (PathBuf::from("/w/a.txt"), 20),
            (PathBuf::from("/w/b.txt"), 5),
        ])
    );
    store.append(vec![event(
        "s",
        "e2",
        kind::MESSAGE_PART_UPDATED,
        json!({
            "message_id": "m1",
            "id": "tool:a",
            "kind": "tool",
            "data": { "call_id": "a", "name": "read", "status": "completed",
                "output": "x", "file": { "path": "/w/a.txt", "mtime": 30 } },
        }),
    )])?;
    let reader = store.reader()?;
    assert_eq!(
        reader.stamps("s")?.get(Path::new("/w/a.txt")),
        Some(&30),
        "the newest part wins"
    );
    assert!(store.reader()?.stamps("other")?.is_empty());
    Ok(())
}

#[test]
fn a_deleted_session_leaves_no_stamps_and_a_rebuild_restores_the_rest() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "s",
            "created",
            kind::SESSION_CREATED,
            json!({"title":"t","directory":"/tmp"}),
        ),
        event(
            "s",
            "m1",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"assistant"}),
        ),
        file_part("s", "tool:a", "m1", "/w/a.txt", 10),
        event(
            "s2",
            "created2",
            kind::SESSION_CREATED,
            json!({"title":"t2","directory":"/tmp"}),
        ),
        event(
            "s2",
            "n1",
            kind::MESSAGE_CREATED,
            json!({"id":"n1","role":"assistant"}),
        ),
        file_part("s2", "tool:b", "n1", "/w/b.txt", 7),
    ])?;
    store.append(vec![event(
        "s",
        "gone",
        kind::SESSION_DELETED,
        json!({ "sessionID": "s" }),
    )])?;
    assert!(store.reader()?.stamps("s")?.is_empty());

    store.rebuild()?;
    assert!(store.reader()?.stamps("s")?.is_empty(), "still deleted");
    assert_eq!(
        store.reader()?.stamps("s2")?,
        BTreeMap::from([(PathBuf::from("/w/b.txt"), 7)])
    );
    Ok(())
}

#[test]
fn final_text_reads_the_newest_assistant_text() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let text = |mid: &str, id: &str, k: &str, t: &str| {
        event(
            "s",
            format!("e-{mid}-{id}"),
            kind::MESSAGE_PART_UPDATED,
            json!({ "message_id": mid, "id": id, "kind": k, "data": { "text": t } }),
        )
    };
    store.append(vec![
        event(
            "s",
            "created",
            kind::SESSION_CREATED,
            json!({"title":"t","directory":"/tmp"}),
        ),
        event(
            "s",
            "m0",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user"}),
        ),
        text("m0", "text", "text", "prompt"),
        event(
            "s",
            "m1",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"assistant"}),
        ),
        text("m1", "reasoning", "reasoning", "thinking"),
        text("m1", "text", "text", "first answer"),
        text("m1", "text:1", "text", "second answer"),
        event(
            "s",
            "m2",
            kind::MESSAGE_CREATED,
            json!({"id":"m2","role":"assistant"}),
        ),
        event(
            "s",
            "e-m2-tool",
            kind::MESSAGE_PART_UPDATED,
            json!({ "message_id": "m2", "id": "tool:c", "kind": "tool",
                "data": { "call_id": "c", "name": "grep", "status": "completed", "output": "x" } }),
        ),
    ])?;
    let reader = store.reader()?;
    assert_eq!(
        reader.final_text("s")?.as_deref(),
        Some("first answer"),
        "the newest assistant message with a text part, its first text part"
    );
    store.append(vec![text("m2", "text", "text", "")])?;
    assert_eq!(
        store.reader()?.final_text("s")?.as_deref(),
        Some(""),
        "an empty answer is still an answer"
    );
    assert_eq!(store.reader()?.final_text("other")?, None);
    Ok(())
}

#[test]
fn the_files_table_backfills_the_file_parts_an_older_store_holds() -> Test {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("kernel.db");
    let conn = rusqlite::Connection::open(&db)?;
    for m in [
        "0001_init.sql",
        "0002_grants.sql",
        "0003_session_metadata.sql",
        "0004_event_type.sql",
        "0005_agent_slug.sql",
    ] {
        let sql =
            std::fs::read_to_string(format!("{}/migrations/{m}", env!("CARGO_MANIFEST_DIR")))?;
        conn.execute_batch(&sql)?;
    }
    conn.execute_batch(
        "INSERT INTO sessions (id, parent_id, title, directory, model, agent, status, created, updated)
         VALUES ('s', NULL, 't', '/tmp', NULL, NULL, 'idle', 1, 1);
         INSERT INTO messages (id, session_id, ord, role, data, created)
         VALUES ('m1', 's', 1, 'assistant', '{}', 1);
         INSERT INTO message_parts (message_id, id, ord, kind, data)
         VALUES ('m1', 'tool:a', 1, 'tool',
             '{\"call_id\":\"a\",\"name\":\"read\",\"status\":\"completed\",\"file\":{\"path\":\"/w/a.txt\",\"mtime\":10}}');
         INSERT INTO message_parts (message_id, id, ord, kind, data)
         VALUES ('m1', 'tool:b', 2, 'tool',
             '{\"call_id\":\"b\",\"name\":\"write\",\"status\":\"completed\",\"file\":{\"path\":\"/w/a.txt\",\"mtime\":25}}');",
    )?;
    conn.pragma_update(None, "user_version", 5)?;
    drop(conn);

    let store = Store::open(dir.path())?;
    assert_eq!(
        store.reader()?.stamps("s")?,
        BTreeMap::from([(PathBuf::from("/w/a.txt"), 25)]),
        "the backfill keeps the newest part per path"
    );
    Ok(())
}
