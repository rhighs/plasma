#![allow(clippy::unwrap_used)]

use std::path::Path;

use plasma_store::{
    NewEvent, Reader, Store, TRANSCRIPT_ANCHOR_SQL, TRANSCRIPT_EVENTS_SQL, TRANSCRIPT_PAGE_SQL,
    kind,
};
use rusqlite::{Connection, StatementStatus, params};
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

fn fixture(n: usize) -> Vec<NewEvent> {
    let mut evs = vec![event(
        "s",
        kind::SESSION_CREATED,
        json!({"title":"t","directory":"/tmp"}),
    )];
    for i in 0..n {
        evs.push(event(
            format!("cu{i}"),
            kind::MESSAGE_CREATED,
            json!({"id":format!("m{i}"),"role":"user","request_id":format!("r{i}"),"pad":"x".repeat(512)}),
        ));
        if i % 3 == 0 {
            evs.push(event(
                format!("h{i}"),
                "hook.decision",
                json!({"source":"aclp","outcome":{"type":"allow"}}),
            ));
        }
        if i % 5 == 0 {
            evs.push(event(
                format!("hx{i}"),
                "hook.decision",
                json!({"source":"other","outcome":{"type":"allow"}}),
            ));
        }
        evs.push(event(
            format!("ca{i}"),
            kind::MESSAGE_CREATED,
            json!({"id":format!("a{i}"),"role":"assistant"}),
        ));
        evs.push(event(
            format!("sf{i}"),
            "step.finished",
            json!({"message_id":format!("a{i}"),"usage":{"input":i},"pad":"x".repeat(2048)}),
        ));
        if i % 7 == 0 {
            evs.push(event(
                format!("f{i}"),
                "step.failed",
                json!({"message_id":null,"error":"x"}),
            ));
        }
        if i % 11 == 0 {
            evs.push(event(
                format!("ab{i}"),
                "step.failed",
                json!({"message_id":null,"aborted":true}),
            ));
        }
    }
    evs
}

fn dump(dir: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let conn = Connection::open(dir.join("kernel.db"))?;
    let mut stmt = conn.prepare(
        "SELECT session_id || '|' || kind || '|' || id || '|' || rev || '|' || synthetic || '|' || tie || '|' || public_id
         FROM transcript ORDER BY session_id, kind, id",
    )?;
    Ok(stmt
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

type Walk = Vec<(Vec<String>, Vec<String>, Option<String>)>;

fn walk(reader: &Reader, asc: bool, limit: usize) -> Walk {
    let mut cursor: Option<String> = None;
    let mut out = Vec::new();
    loop {
        let page = reader
            .message_page("s", asc, cursor.as_deref(), limit)
            .unwrap()
            .val
            .unwrap();
        out.push((
            page.messages.iter().map(|m| m.id.clone()).collect(),
            page.events.iter().map(|e| e.id.clone()).collect(),
            page.next.clone(),
        ));
        cursor = page.next;
        if cursor.is_none() {
            return out;
        }
    }
}

fn walks(reader: &Reader) -> Vec<Walk> {
    let mut all = Vec::new();
    for asc in [false, true] {
        for limit in [1, 3, 7, 500] {
            all.push(walk(reader, asc, limit));
        }
    }
    all
}

fn downgrade(dir: &Path) -> Test {
    let conn = Connection::open(dir.join("kernel.db"))?;
    conn.execute_batch("DROP TABLE transcript; DROP INDEX events_step; PRAGMA user_version = 7;")?;
    Ok(())
}

#[test]
fn the_migration_the_projection_and_a_rebuild_agree_and_the_old_page_reads_the_same() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut evs = fixture(100);
    evs.extend([
        event(
            "cx",
            kind::MESSAGE_CREATED,
            json!({"id":"x","role":"assistant","request_id":"rx"}),
        ),
        event(
            "cn",
            kind::MESSAGE_CREATED,
            json!({"id":"n","role":"user","request_id":7}),
        ),
        event(
            "d1",
            kind::MESSAGE_CREATED,
            json!({"id":"d1","role":"user","request_id":"dup"}),
        ),
        event(
            "d2",
            kind::MESSAGE_CREATED,
            json!({"id":"d2","role":"user","request_id":"dup"}),
        ),
        event(
            "cc",
            kind::MESSAGE_CREATED,
            json!({"id":"c","role":"user","request_id":"message:a3"}),
        ),
        event(
            "cm",
            kind::MESSAGE_CREATED,
            json!({"id":"y","role":"user","request_id":"a4"}),
        ),
    ]);
    store.append(evs)?;
    let live = dump(dir.path())?;
    assert!(live.len() > 200);
    drop(store);

    downgrade(dir.path())?;
    let mut store = Store::open(dir.path())?;
    assert_eq!(dump(dir.path())?, live, "backfill");
    store.rebuild()?;
    assert_eq!(dump(dir.path())?, live, "rebuild");
    drop(store);

    let conn = Connection::open(dir.path().join("kernel.db"))?;
    conn.execute_batch(
        "UPDATE messages SET created = ord / 5; UPDATE events SET created = stream_seq / 5;",
    )?;
    drop(conn);
    downgrade(dir.path())?;
    let old = walks(&Reader::open_read_only(dir.path())?);
    let store = Store::open(dir.path())?;
    let new = walks(&store.reader()?);
    assert_eq!(new, old);
    assert!(new.iter().any(|w| w.len() > 50));
    Ok(())
}

#[test]
fn a_cursor_names_a_request_only_for_a_user_message_with_a_text_request_id() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "s",
            kind::SESSION_CREATED,
            json!({"title":"t","directory":"/tmp"}),
        ),
        event(
            "ca",
            kind::MESSAGE_CREATED,
            json!({"id":"a","role":"assistant","request_id":"x"}),
        ),
        event(
            "cu",
            kind::MESSAGE_CREATED,
            json!({"id":"u","role":"user","request_id":7}),
        ),
        event(
            "cv",
            kind::MESSAGE_CREATED,
            json!({"id":"v","role":"user","request_id":"rv"}),
        ),
    ])?;
    let reader = store.reader()?;
    let w = walk(&reader, false, 1);
    let next: Vec<_> = w.iter().map(|p| p.2.as_deref()).collect();
    assert_eq!(next, [Some("rv"), Some("u"), None]);
    assert!(reader.message_page("s", false, Some("x"), 1)?.val.is_none());
    assert!(reader.message_page("s", false, Some("7"), 1)?.val.is_none());
    Ok(())
}

fn cost(conn: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> (usize, i32, i32) {
    let mut stmt = conn.prepare(sql).unwrap();
    let rows = stmt
        .query_map(args, |_| Ok(()))
        .unwrap()
        .filter_map(|r| r.ok())
        .count();
    (
        rows,
        stmt.get_status(StatementStatus::VmStep),
        stmt.get_status(StatementStatus::FullscanStep),
    )
}

#[test]
fn a_page_costs_the_same_in_a_short_and_a_long_session() -> Test {
    let mut costs = Vec::new();
    for n in [100, 3000] {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        store.append(fixture(n))?;
        drop(store);
        let conn = Connection::open(dir.path().join("kernel.db"))?;
        let anchor = format!("m{}", n / 2);
        let (rev, syn, tie): (i64, i64, i64) = conn.query_row(
            "SELECT rev, synthetic, tie FROM transcript WHERE session_id = 's' AND kind = 'message' AND id = ?1",
            [&anchor],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut got = Vec::new();
        for (i, sql) in TRANSCRIPT_PAGE_SQL.iter().enumerate() {
            let c = if i < 2 {
                cost(&conn, sql, params!["s", 21])
            } else {
                cost(&conn, sql, params!["s", 21, rev, syn, tie])
            };
            assert_eq!(c.0, 21, "{sql}");
            assert_eq!(c.2, 0, "full scan: {sql}");
            got.push(c.1);
        }
        let c = cost(
            &conn,
            TRANSCRIPT_ANCHOR_SQL,
            params!["s", "x", "message", anchor],
        );
        assert_eq!((c.0, c.2), (1, 0));
        got.push(c.1);
        let ids = serde_json::to_string(&(0..20).map(|i| format!("a{i}")).collect::<Vec<_>>())?;
        let c = cost(
            &conn,
            TRANSCRIPT_EVENTS_SQL,
            params!["s", r#"["f0","h0"]"#, ids],
        );
        assert_eq!((c.0, c.2), (22, 0));
        got.push(c.1);
        eprintln!("n={n} vm steps per statement: {got:?}");
        costs.push(got);
    }
    for (small, large) in costs[0].iter().zip(&costs[1]) {
        assert!(
            *large <= *small + *small / 4,
            "cost grew with the session: {costs:?}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "measures the schema-8 backfill on a 50k-message store"]
fn the_backfill_of_a_large_store_is_fast() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(fixture(25_000))?;
    drop(store);
    let messages: i64 = Connection::open(dir.path().join("kernel.db"))?.query_row(
        "SELECT count(*) FROM messages",
        [],
        |r| r.get(0),
    )?;
    downgrade(dir.path())?;
    let t = std::time::Instant::now();
    let store = Store::open(dir.path())?;
    let took = t.elapsed();
    let wal = std::fs::metadata(dir.path().join("kernel.db-wal"))?.len();
    eprintln!("backfill of {messages} messages: {took:?}, wal {wal} bytes");
    assert!(dump(dir.path())?.len() as i64 >= messages);
    drop(store);
    Ok(())
}
