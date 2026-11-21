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

fn message(id: &str, role: &str, extra: Value) -> NewEvent {
    let mut data = json!({ "id": id, "role": role });
    if let (Some(d), Some(x)) = (data.as_object_mut(), extra.as_object()) {
        d.extend(x.clone());
    }
    event("s", id, kind::MESSAGE_CREATED, data)
}

fn text_part(mid: &str, id: &str, text: &str, synthetic: bool) -> NewEvent {
    let mut data = json!({ "text": text });
    if synthetic {
        data["synthetic"] = json!(true);
    }
    event(
        "s",
        format!("e-{mid}-{id}"),
        kind::MESSAGE_PART_UPDATED,
        json!({ "message_id": mid, "id": id, "kind": "text", "data": data }),
    )
}

fn tool_part(mid: &str) -> NewEvent {
    event(
        "s",
        format!("e-{mid}-tool"),
        kind::MESSAGE_PART_UPDATED,
        json!({ "message_id": mid, "id": "tool:c", "kind": "tool",
            "data": { "call_id": "c", "name": "grep", "status": "completed", "output": "x" } }),
    )
}

fn prompt(id: &str, rid: &str, text: &str) -> Vec<NewEvent> {
    vec![
        message(id, "user", json!({ "request_id": rid })),
        text_part(id, "text", text, false),
    ]
}

fn answer(id: &str, text: &str, tool: bool) -> Vec<NewEvent> {
    let mut evs = vec![message(id, "assistant", json!({}))];
    if !text.is_empty() {
        evs.push(text_part(id, "text", text, false));
    }
    if tool {
        evs.push(tool_part(id));
    }
    evs
}

fn continuation(id: &str) -> Vec<NewEvent> {
    vec![
        message(id, "user", json!({ "turn_id": "t" })),
        text_part(id, "text", "Output limit reached.", true),
    ]
}

fn session() -> NewEvent {
    event(
        "s",
        "created",
        kind::SESSION_CREATED,
        json!({"title":"t","directory":"/tmp"}),
    )
}

#[test]
fn final_text_joins_the_chunks_an_output_limit_split() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut evs = vec![session()];
    evs.extend(prompt("u", "r1", "write it"));
    evs.extend(answer("a1", "one ", false));
    evs.extend(continuation("c1"));
    evs.extend(answer("a2", "two ", false));
    evs.extend(continuation("c2"));
    evs.extend(answer("a3", "three", false));
    store.append(evs)?;
    assert_eq!(
        store.reader()?.final_text("s")?.as_deref(),
        Some("one two three")
    );
    Ok(())
}

#[test]
fn final_text_leaves_out_the_narration_before_tool_calls() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut evs = vec![session()];
    evs.extend(prompt("u", "r1", "look"));
    evs.extend(answer("a1", "Let me look.", true));
    evs.extend(answer("a2", "{\"n\":", false));
    evs.extend(continuation("c1"));
    evs.extend(answer("a3", "1}", false));
    store.append(evs)?;
    assert_eq!(
        store.reader()?.final_text("s")?.as_deref(),
        Some("{\"n\":1}")
    );

    store.append(vec![
        message("r", "user", json!({ "turn_id": "t" })),
        text_part("r", "reminder:0", "Files changed on disk.", true),
    ])?;
    store.append(answer("a4", "again", false))?;
    assert_eq!(
        store.reader()?.final_text("s")?.as_deref(),
        Some("again"),
        "a reminder is not a continuation"
    );
    Ok(())
}

#[test]
fn final_text_keeps_earlier_narration_out_of_a_continuation_after_a_textless_cut() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut evs = vec![session()];
    evs.extend(prompt("u", "r1", "look"));
    evs.extend(answer("a1", "Let me look.", true));
    evs.extend(answer("a2", "", false));
    evs.extend(continuation("c1"));
    evs.extend(answer("a3", "{\"n\":1}", false));
    store.append(evs)?;
    assert_eq!(
        store.reader()?.final_text("s")?.as_deref(),
        Some("{\"n\":1}")
    );
    Ok(())
}

#[test]
fn final_text_stays_within_the_last_prompt() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut evs = vec![session()];
    evs.extend(prompt("u1", "r1", "first"));
    evs.extend(answer("a1", "old answer", false));
    evs.extend(prompt("u2", "r2", "second"));
    evs.extend(answer("a2", "", true));
    store.append(evs)?;
    assert_eq!(
        store.reader()?.final_text("s")?,
        None,
        "the earlier prompt's answer is not this turn's"
    );

    let mut evs = answer("a3", "Here is the summary.", true);
    evs.extend(answer("a4", "", false));
    store.append(evs)?;
    assert_eq!(
        store.reader()?.final_text("s")?.as_deref(),
        Some("Here is the summary."),
        "a final step with no text leaves the turn's last text"
    );

    let mut evs = vec![
        message(
            "n",
            "user",
            json!({ "request_id": "r3", "synthetic": true, "metadata": { "source": "task" } }),
        ),
        text_part("n", "text", "<task-notification>", true),
    ];
    evs.extend(answer("a5", "noted", false));
    store.append(evs)?;
    assert_eq!(
        store.reader()?.final_text("s")?.as_deref(),
        Some("noted"),
        "a notification is no prompt and no continuation"
    );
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
