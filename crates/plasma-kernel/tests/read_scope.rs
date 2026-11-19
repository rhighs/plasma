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
    json!({
        "id": id, "parent_id": "parent", "session_id": "child", "agent": "build",
        "title": "t", "prompt": "p", "model": null, "background": false,
        "status": "completed", "attempt": 1, "result": null, "error": null,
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
