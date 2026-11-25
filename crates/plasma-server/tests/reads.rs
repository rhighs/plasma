//! Store reads behind the server: they stay off the runtime's workers and
//! cost what the caller asks for, not what the store holds.

#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use plasma_kernel::{Config, Kernel};
use plasma_server::{Local, Opts};
use plasma_store::{NewEvent, Store, kind};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error + Send + Sync>>;

struct Boot {
    _tmp: tempfile::TempDir,
    local: Local,
    kernel: Kernel,
}

fn ev(id: &str, sid: &str, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id.into(),
        aggregate_id: sid.into(),
        kind: kind.into(),
        version: 1,
        data,
    }
}

fn session(sid: &str) -> NewEvent {
    ev(
        &format!("created-{sid}"),
        sid,
        kind::SESSION_CREATED,
        json!({"title": sid, "directory": "/tmp"}),
    )
}

async fn boot(
    seed: impl FnOnce(&mut Store) -> Test,
) -> Result<Boot, Box<dyn std::error::Error + Send + Sync>> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let mut store = Store::open(&data)?;
    seed(&mut store)?;
    drop(store);
    let kernel = Kernel::open(&data, Config::new(Vec::new(), tmp.path().join("creds")))?;
    let local = Local::new(
        kernel.clone(),
        Opts {
            dir: tmp.path().to_string_lossy().into_owned(),
            version: "test".into(),
            model: None,
            config: None,
            providers: tmp.path().join("cells"),
            oauth: Default::default(),
        },
    );
    Ok(Boot {
        _tmp: tmp,
        local,
        kernel,
    })
}

/// A session whose log holds one large message, which every receipt read has
/// to scan past, and `n` prompts whose receipts each trigger such a read.
fn heavy(store: &mut Store, n: usize) -> Test {
    let pad: Vec<Value> = (0..500_000).map(|i| json!({"k": i})).collect();
    let mut evs = vec![
        session("s"),
        ev(
            "heavy",
            "s",
            kind::MESSAGE_CREATED,
            json!({"id": "mh", "role": "assistant", "pad": pad}),
        ),
    ];
    for i in 0..n {
        evs.push(ev(
            &format!("q{i}"),
            "s",
            plasma_kernel::kind::PROMPT_QUEUED,
            json!({"request_id": format!("r{i}"), "text": "t", "steer": true}),
        ));
    }
    store.append(evs)?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_stream_backlog_does_not_stall_other_requests() -> Test {
    let h = boot(|s| heavy(s, 40)).await?;
    let client = h.local.client();
    let mut events = h.local.events();
    events.subscribe_after(0).await?;
    let reader = tokio::spawn(async move {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let event = events.next().await?;
                if event.event_type == "session.input.updated" && event.data["requestID"] == "r39" {
                    return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(());
                }
            }
        })
        .await?
    });
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until && !reader.is_finished() {
        tokio::time::timeout(Duration::from_secs(2), client.server_info()).await??;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    reader.await??;
    h.kernel.shutdown().await;
    Ok(())
}
