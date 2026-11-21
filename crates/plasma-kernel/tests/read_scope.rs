use plasma_kernel::kind as kernel_kind;
use plasma_kernel::{Config, Kernel};
use plasma_store::{NewEvent, Store};
use serde_json::{Value, json};

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Seeds `data` with a session whose log holds `related` events plus one
/// unrelated event, then corrupts the unrelated event's JSON. Reading the
/// session through an index must succeed; a full-history deserialize fails.
async fn kernel_with_corrupted_unrelated(
    related: Vec<NewEvent>,
) -> Test<(tempfile::TempDir, Kernel)> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let mut store = Store::open(&data)?;
    let mut evs = related;
    evs.push(NewEvent {
        id: "unrelated".into(),
        aggregate_id: "parent".into(),
        kind: "unrelated.event".into(),
        version: 1,
        data: json!({}),
    });
    store.append(evs)?;
    drop(store);
    let conn = rusqlite::Connection::open(data.join("kernel.db"))?;
    conn.execute("UPDATE events SET data = '{' WHERE id = 'unrelated'", [])?;
    drop(conn);
    let kernel = Kernel::open(&data, Config::new(Vec::new(), data.join("credentials")))?;
    kernel.shutdown().await;
    Ok((tmp, kernel))
}

fn task_snapshot(id: &str) -> NewEvent {
    NewEvent {
        id: format!("task:{id}"),
        aggregate_id: "parent".into(),
        kind: kernel_kind::TASK_UPDATED.into(),
        version: 1,
        data: json!({ "task": task_json(id) }),
    }
}

fn task_json(id: &str) -> Value {
    task_json_of(id, "agent", "completed")
}

fn task_json_of(id: &str, kind: &str, status: &str) -> Value {
    json!({
        "id": id, "parent_id": "parent", "session_id": "child", "agent": "build",
        "kind": kind, "title": "t", "prompt": "p", "model": null, "background": false,
        "status": status, "attempt": 1, "result": null, "error": null,
        "created": 0, "updated": 0, "started": null, "completed": null,
    })
}

#[tokio::test(flavor = "current_thread")]
async fn task_queries_do_not_deserialize_unrelated_session_history() -> Test {
    let (_tmp, kernel) = kernel_with_corrupted_unrelated(vec![task_snapshot("t1")]).await?;
    let tasks = kernel.tasks("parent").await?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].id, "t1");
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn workflow_listing_does_not_deserialize_unrelated_session_history() -> Test {
    let linked = NewEvent {
        id: "linked".into(),
        aggregate_id: "parent".into(),
        kind: kernel_kind::WORKFLOW_LINKED.into(),
        version: 1,
        data: json!({ "run_id": "run1" }),
    };
    let (_tmp, kernel) = kernel_with_corrupted_unrelated(vec![linked]).await?;
    assert!(kernel.workflows("parent").await?.is_empty());
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_task_lookup_does_not_deserialize_other_tasks() -> Test {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let mut store = Store::open(&data)?;
    store.append(vec![
        task_snapshot("t1"),
        task_snapshot("t2"),
        task_snapshot("t3"),
    ])?;
    drop(store);
    let kernel = Kernel::open(&data, Config::new(Vec::new(), data.join("credentials")))?;
    let conn = rusqlite::Connection::open(data.join("kernel.db"))?;
    conn.execute(
        "UPDATE events SET data = '{' WHERE id IN ('task:t2', 'task:t3')",
        [],
    )?;
    drop(conn);
    let task = kernel.task("t1").await?.ok_or("t1 is missing")?;
    assert_eq!(task.id, "t1");
    assert!(kernel.task("t4").await?.is_none());
    kernel.shutdown().await;
    Ok(())
}

#[test]
fn attached_tasks_decode_only_resumed_tasks() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut store = Store::open(tmp.path())?;
    let snapshot = |id: &str, kind: &str, status: &str| NewEvent {
        id: format!("task:{id}:{status}"),
        aggregate_id: "parent".into(),
        kind: kernel_kind::TASK_UPDATED.into(),
        version: 1,
        data: json!({ "task": task_json_of(id, kind, status) }),
    };
    store.append(vec![
        snapshot("a1", "agent", "completed"),
        snapshot("a2", "agent", "running"),
        snapshot("r1", "resumed", "running"),
        snapshot("r2", "resumed", "running"),
        snapshot("r2", "resumed", "completed"),
    ])?;
    let conn = rusqlite::Connection::open(tmp.path().join("kernel.db"))?;
    conn.execute(
        "UPDATE events SET data = '{' WHERE id IN ('task:a1:completed', 'task:a2:running')",
        [],
    )?;
    drop(conn);
    let attached = plasma_kernel::attached_tasks(&store.reader()?)?;
    let ids: Vec<_> = attached.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["r1"]);
    Ok(())
}
