use plasma_kernel::{Config, Kernel};
use plasma_store::{NewEvent, Store, kind};
use serde_json::json;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[tokio::test(flavor = "current_thread")]
async fn workflow_recovery_does_not_deserialize_unrelated_session_history() -> Test {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let mut store = Store::open(&data)?;
    store.append(vec![
        NewEvent {
            id: "created".into(),
            aggregate_id: "child".into(),
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "parent_id": "parent", "title": "child", "directory": tmp.path() }),
        },
        NewEvent {
            id: "unrelated".into(),
            aggregate_id: "child".into(),
            kind: "unrelated.event".into(),
            version: 1,
            data: json!({}),
        },
    ])?;
    drop(store);
    let conn = rusqlite::Connection::open(data.join("kernel.db"))?;
    conn.execute("UPDATE events SET data = '{' WHERE id = 'unrelated'", [])?;
    drop(conn);

    let kernel = Kernel::open(&data, Config::new(Vec::new(), data.join("credentials")))?;
    kernel.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn prompt_recovery_does_not_deserialize_unrelated_session_history() -> Test {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let mut store = Store::open(&data)?;
    store.append(vec![
        NewEvent {
            id: "created".into(),
            aggregate_id: "root".into(),
            kind: kind::SESSION_CREATED.into(),
            version: 1,
            data: json!({ "title": "root", "directory": tmp.path() }),
        },
        NewEvent {
            id: "unrelated".into(),
            aggregate_id: "root".into(),
            kind: "unrelated.event".into(),
            version: 1,
            data: json!({}),
        },
    ])?;
    drop(store);
    let conn = rusqlite::Connection::open(data.join("kernel.db"))?;
    conn.execute("UPDATE events SET data = '{' WHERE id = 'unrelated'", [])?;
    drop(conn);

    let kernel = Kernel::open(&data, Config::new(Vec::new(), data.join("credentials")))?;
    kernel.shutdown().await;
    Ok(())
}
