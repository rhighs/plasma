use plasma_store::{NewEvent, Store, kind};
use serde_json::json;

type R = Result<(), Box<dyn std::error::Error>>;

/// `Reader::aggregate_of` must probe the `(type, aggregate_id)` index. Left
/// to the planner, SQLite prefers the `(aggregate_id, aggregate_seq)` unique
/// index and fetches every row of the aggregate to filter `type` in C — for
/// a large session that is a full walk of its history per call, on hot paths
/// such as the per-step cascade check. A plan test is the only device that
/// catches this: the planner's choice depends on store size, and the kind
/// filter inside SQLite keeps a malformed unrelated event from ever reaching
/// Rust, so behavioral tests stay green while the walk remains.
#[test]
fn aggregate_of_probes_the_type_index() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        NewEvent {
            id: "created".into(),
            aggregate_id: "s".into(),
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "s", "directory": "/tmp" }),
        },
        NewEvent {
            id: "updated".into(),
            aggregate_id: "s".into(),
            kind: kind::SESSION_UPDATED.into(),
            version: 1,
            data: json!({}),
        },
    ])?;
    drop(store);
    let conn = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    let mut stmt = conn.prepare(&format!(
        "EXPLAIN QUERY PLAN {}",
        plasma_store::AGGREGATE_OF_SQL
    ))?;
    let plan: Vec<String> = stmt
        .query_map(["s", r#"["session.updated"]"#], |r| r.get(3))?
        .filter_map(|p| p.ok())
        .collect();
    let plan = plan.join(" ; ");
    assert!(
        plan.contains("events_type"),
        "aggregate_of must probe the (type, aggregate_id) index, got: {plan}"
    );
    Ok(())
}
