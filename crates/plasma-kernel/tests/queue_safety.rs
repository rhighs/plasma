#![allow(
    clippy::unwrap_used,
    reason = "integration test helpers panic directly on setup failure"
)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::{Admission, Attachment, Config, Error, Kernel, NewSession, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Semaphore,
};

struct Replay {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    gate: Arc<Semaphore>,
    task: tokio::task::JoinHandle<()>,
}

impl Replay {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let gate = Arc::new(Semaphore::new(0));
        let captured = Arc::clone(&requests);
        let permits = Arc::clone(&gate);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let captured = Arc::clone(&captured);
                let permits = Arc::clone(&permits);
                tokio::spawn(async move {
                    let mut stream = stream;
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    loop {
                        let n = stream.read(&mut chunk).await.unwrap();
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&buf);
                        if let Some(end) = text.find("\r\n\r\n") {
                            let len: usize = text[..end]
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .and_then(|v| v.trim().parse().ok())
                                })
                                .unwrap();
                            if buf.len() >= end + 4 + len {
                                captured.lock().unwrap().push(
                                    serde_json::from_slice(&buf[end + 4..end + 4 + len]).unwrap(),
                                );
                                break;
                            }
                        }
                    }
                    permits.acquire().await.unwrap().forget();
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self {
            url,
            requests,
            gate,
            task,
        }
    }

    fn config(&self, dir: &TempDir) -> Config {
        let provider = Provider {
            name: "local".into(),
            wire: Wire::OpenaiChat,
            base_url: self.url.clone(),
            auth: Auth::None,
            headers: Vec::new(),
            models: vec![Model {
                id: "test".into(),
                ..Model::default()
            }],
            reasoning: Reasoning::default(),
        };
        let mut cfg = Config::new(vec![provider], dir.path().join("creds"));
        cfg.model = Some("local/test".into());
        cfg
    }

    async fn received(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.requests.lock().unwrap().len() < count {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
}

impl Drop for Replay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn session(k: &Kernel, dir: &TempDir) -> String {
    k.create(NewSession {
        directory: dir.path().to_string_lossy().into_owned(),
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn idle(k: &Kernel, sid: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while k.running(sid) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

fn sent(replay: &Replay, text: &str) -> Vec<usize> {
    replay
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.to_string().matches(text).count())
        .collect()
}

#[tokio::test]
async fn full_queue_duplicate_is_a_noop() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let mut cfg = replay.config(&dir);
    cfg.queue = 1;
    let k = Kernel::open(&dir.path().join("store"), cfg).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "running", "first").await.unwrap();
    replay.received(1).await;
    k.prompt_files(&sid, "waiting", "second", vec![], false)
        .await
        .unwrap();
    let admitted = k.input(&sid, "waiting").await.unwrap().unwrap();
    assert_eq!(admitted["state"], "admitted");
    assert_eq!(admitted["intent"], "queue");
    assert_eq!(admitted["admission"], "queued");
    assert!(admitted.get("turnID").is_none());
    let before = k.reader().await.unwrap().aggregate(&sid).unwrap().len();
    assert_eq!(
        k.prompt(&sid, "waiting", "changed").await.unwrap(),
        Admission::Duplicate
    );
    assert_eq!(
        k.prompt(&sid, "running", "changed").await.unwrap(),
        Admission::Duplicate
    );
    assert_eq!(
        k.reader().await.unwrap().aggregate(&sid).unwrap().len(),
        before
    );
    assert_eq!(k.input(&sid, "waiting").await.unwrap(), Some(admitted));
    assert!(matches!(
        k.prompt(&sid, "new", "third").await,
        Err(Error::QueueFull(_))
    ));
    replay.gate.add_permits(2);
    idle(&k, &sid).await;
    assert_eq!(replay.requests.lock().unwrap().len(), 2);
    assert_eq!(
        k.prompt(&sid, "waiting", "changed after completion")
            .await
            .unwrap(),
        Admission::Duplicate
    );
    assert_eq!(replay.requests.lock().unwrap().len(), 2);
    let receipt = k.input(&sid, "waiting").await.unwrap().unwrap();
    assert_consumed(&k, &sid, &receipt, "nextTurn").await;
    let first = k.input(&sid, "running").await.unwrap().unwrap();
    assert_ne!(receipt["turnID"], first["turnID"]);
    k.shutdown().await;
}

async fn assert_consumed(k: &Kernel, sid: &str, receipt: &Value, delivery: &str) {
    assert_eq!(receipt["state"], "consumed");
    assert_eq!(receipt["actualDelivery"], delivery);
    assert!(receipt.get("reason").is_none());
    let events = k.reader().await.unwrap().aggregate(sid).unwrap();
    let step = events
        .iter()
        .find(|e| e.kind == kind::STEP_STARTED && e.data["message_id"] == receipt["firstStepID"])
        .unwrap();
    assert_eq!(step.data["turn_id"], receipt["turnID"]);
    let message = events
        .iter()
        .find(|e| e.kind == kind::MESSAGE_CREATED && e.data["id"] == receipt["messageID"])
        .unwrap();
    assert_eq!(message.data["request_id"], receipt["requestID"]);
}

#[tokio::test]
async fn restart_uses_captured_attachments_and_delivery_metadata() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let k = Kernel::open(&dir.path().join("original"), replay.config(&dir)).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "running", "first").await.unwrap();
    replay.received(1).await;
    let path = dir.path().join("attached.txt");
    std::fs::write(&path, "original bytes").unwrap();
    k.prompt_files(
        &sid,
        "snapshot",
        "use snapshot",
        vec![Attachment {
            path: path.to_string_lossy().into_owned(),
            text: "original bytes".into(),
        }],
        true,
    )
    .await
    .unwrap();
    let events = k.reader().await.unwrap().aggregate(&sid).unwrap();
    let queued = events
        .iter()
        .find(|e| e.kind == kind::PROMPT_QUEUED && e.data["request_id"] == "snapshot")
        .unwrap();
    assert_eq!(queued.data["steer"], true);
    k.shutdown().await;
    drop(k);
    std::fs::write(&path, "changed bytes").unwrap();
    let recovered = Kernel::open(&dir.path().join("original"), replay.config(&dir)).unwrap();
    replay.received(2).await;
    let resumed = replay.requests.lock().unwrap()[1].to_string();
    assert!(!resumed.contains("use snapshot"));
    replay.gate.add_permits(2);
    replay.received(3).await;
    let sent = replay.requests.lock().unwrap()[2].to_string();
    assert!(sent.contains("original bytes"));
    assert!(!sent.contains("changed bytes"));
    replay.gate.add_permits(1);
    idle(&recovered, &sid).await;
    assert_eq!(
        recovered
            .reader()
            .await
            .unwrap()
            .aggregate(&sid)
            .unwrap()
            .iter()
            .filter(|e| e.kind == kind::MESSAGE_CREATED && e.data["request_id"] == "snapshot")
            .count(),
        1
    );
    let receipt = recovered.input(&sid, "snapshot").await.unwrap().unwrap();
    assert_consumed(&recovered, &sid, &receipt, "steer").await;
    assert_eq!(receipt["intent"], "steer");
    assert_eq!(receipt["admission"], "steering");
    let prior = events
        .iter()
        .find(|e| e.kind == kind::TURN_STARTED)
        .unwrap();
    assert_ne!(receipt["turnID"], prior.data["turn_id"]);
    let count = recovered
        .reader()
        .await
        .unwrap()
        .aggregate(&sid)
        .unwrap()
        .len();
    assert_eq!(
        recovered
            .prompt(&sid, "snapshot", "retry lost acknowledgement")
            .await
            .unwrap(),
        Admission::Duplicate
    );
    assert_eq!(
        count,
        recovered
            .reader()
            .await
            .unwrap()
            .aggregate(&sid)
            .unwrap()
            .len()
    );
    assert_eq!(
        Some(receipt),
        recovered.input(&sid, "snapshot").await.unwrap()
    );
    recovered.shutdown().await;
}

#[tokio::test]
async fn idle_undelivered_prompts_survive_repeated_restart() {
    for status in ["idle", "running"] {
        let replay = Replay::new().await;
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("store");
        let k = Kernel::open(&db, replay.config(&dir)).unwrap();
        let sid = session(&k, &dir).await;
        k.shutdown().await;
        drop(k);
        let path = dir.path().join("attached.txt");
        std::fs::write(&path, "changed bytes").unwrap();
        let mut store = plasma_store::Store::open(&db).unwrap();
        let new = |event_id: &str, event_kind: &str, data: Value| plasma_store::NewEvent {
            id: event_id.into(),
            aggregate_id: sid.clone(),
            kind: event_kind.into(),
            version: 1,
            data,
        };
        store.append(vec![
            new("claim", kind::SESSION_UPDATED, json!({"status":status,"claim":{"turn_id":"prior"}})),
            new(&format!("prompt:{sid}:snapshot"), kind::PROMPT_QUEUED, json!({
                "request_id":"snapshot", "text":"recover snapshot", "steer":true,
                "files":[{"path":path,"text":"original bytes"}],
                "synthetic":true, "description":"snapshot description", "metadata":{"source":"recovery"}
            })),
            new("admitted", plasma_store::input::UPDATED, json!({"request_id":"snapshot","admission":"steering"})),
            new(&format!("prompt:{sid}:next"), kind::PROMPT_QUEUED, json!({"request_id":"next","text":"recover next","steer":false})),
        ]).unwrap();
        drop(store);

        let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
        assert_eq!(
            plasma_store::Reader::open(&db)
                .unwrap()
                .session(&sid)
                .unwrap()
                .val
                .unwrap()
                .status,
            "idle"
        );
        recovered.shutdown().await;
        assert_eq!(
            recovered.input(&sid, "snapshot").await.unwrap().unwrap()["state"],
            "admitted"
        );
        assert!(replay.requests.lock().unwrap().is_empty());
        drop(recovered);

        let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
        replay.received(1).await;
        let sent = replay.requests.lock().unwrap()[0].to_string();
        assert!(sent.contains("recover snapshot"));
        assert!(sent.contains("original bytes"));
        assert!(!sent.contains("changed bytes"));
        assert!(!sent.contains("recover next"));
        replay.gate.add_permits(2);
        idle(&recovered, &sid).await;
        assert_eq!(replay.requests.lock().unwrap().len(), 2);
        assert!(
            replay.requests.lock().unwrap()[1]
                .to_string()
                .contains("recover next")
        );
        let events = recovered.reader().await.unwrap().aggregate(&sid).unwrap();
        for rid in ["snapshot", "next"] {
            let receipt = recovered.input(&sid, rid).await.unwrap().unwrap();
            assert_consumed(&recovered, &sid, &receipt, "nextTurn").await;
            assert_eq!(
                events
                    .iter()
                    .filter(|e| e.kind == kind::MESSAGE_CREATED && e.data["request_id"] == rid)
                    .count(),
                1
            );
            assert_eq!(
                recovered.prompt(&sid, rid, "retry").await.unwrap(),
                Admission::Duplicate
            );
        }
        let snapshot = events
            .iter()
            .find(|e| e.kind == kind::MESSAGE_CREATED && e.data["request_id"] == "snapshot")
            .unwrap();
        assert_eq!(snapshot.data["synthetic"], true);
        assert_eq!(snapshot.data["description"], "snapshot description");
        assert_eq!(snapshot.data["metadata"], json!({"source":"recovery"}));
        let receipt = recovered.input(&sid, "snapshot").await.unwrap().unwrap();
        assert_eq!(receipt["intent"], "steer");
        assert_eq!(receipt["admission"], "steering");
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == kind::TURN_FINISHED && e.data["by"] == "restart")
                .count(),
            usize::from(status == "running")
        );
        recovered.shutdown().await;
        drop(recovered);

        let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
        assert!(!recovered.running(&sid));
        assert_eq!(
            recovered.input(&sid, "snapshot").await.unwrap(),
            Some(receipt)
        );
        assert_eq!(replay.requests.lock().unwrap().len(), 2);
        recovered.shutdown().await;
    }
}

#[tokio::test]
async fn receipts_follow_actual_steering_and_next_turn_delivery() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let k = Kernel::open(&dir.path().join("store"), replay.config(&dir)).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "start", "first").await.unwrap();
    replay.received(1).await;
    k.prompt_files(&sid, "steer", "adjust", vec![], true)
        .await
        .unwrap();
    k.prompt_files(&sid, "queue", "later", vec![], false)
        .await
        .unwrap();
    assert_eq!(
        k.input(&sid, "steer").await.unwrap().unwrap()["admission"],
        "steering"
    );
    replay.gate.add_permits(3);
    idle(&k, &sid).await;
    let first = k.input(&sid, "start").await.unwrap().unwrap();
    let steer = k.input(&sid, "steer").await.unwrap().unwrap();
    let queue = k.input(&sid, "queue").await.unwrap().unwrap();
    assert_consumed(&k, &sid, &first, "nextTurn").await;
    assert_consumed(&k, &sid, &steer, "steer").await;
    assert_consumed(&k, &sid, &queue, "nextTurn").await;
    assert_eq!(first["turnID"], steer["turnID"]);
    assert_ne!(first["firstStepID"], steer["firstStepID"]);
    assert_ne!(first["turnID"], queue["turnID"]);
    assert_eq!(replay.requests.lock().unwrap().len(), 3);
    k.shutdown().await;
}

#[tokio::test]
async fn unconsumed_live_steer_dispatches_once_in_the_next_turn() {
    const RID: &str = "rollover-steer";
    const TEXT: &str = "rollover marker";

    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let k = Kernel::open(&dir.path().join("store"), replay.config(&dir)).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "start", "first").await.unwrap();
    replay.received(1).await;
    let first = k.input(&sid, "start").await.unwrap().unwrap();

    assert!(matches!(
        k.prompt_files(&sid, RID, TEXT, vec![], true).await.unwrap(),
        Admission::Queued(_)
    ));
    let admitted = k.input(&sid, RID).await.unwrap().unwrap();
    assert_eq!(admitted["requestID"], RID);
    assert_eq!(admitted["intent"], "steer");
    assert_eq!(admitted["admission"], "steering");
    assert_eq!(admitted["state"], "admitted");
    for field in ["actualDelivery", "turnID", "firstStepID"] {
        assert!(admitted.get(field).is_none(), "unexpected {field}");
    }

    assert!(k.interrupt(&sid));
    replay.received(2).await;
    let receipt = k.input(&sid, RID).await.unwrap().unwrap();
    assert_eq!(receipt["requestID"], RID);
    assert_eq!(receipt["sessionID"], sid);
    assert_eq!(receipt["intent"], "steer");
    assert_eq!(receipt["admission"], "steering");
    assert_ne!(receipt["turnID"], first["turnID"]);
    assert_consumed(&k, &sid, &receipt, "nextTurn").await;

    replay.gate.add_permits(2);
    idle(&k, &sid).await;
    assert_eq!(k.input(&sid, RID).await.unwrap(), Some(receipt.clone()));

    let events = k.reader().await.unwrap().aggregate(&sid).unwrap();
    let turns: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.kind.as_str(), kind::TURN_STARTED | kind::TURN_FINISHED))
        .collect();
    assert_eq!(turns.len(), 4);
    assert_eq!(turns[0].kind, kind::TURN_STARTED);
    assert_eq!(turns[0].data["turn_id"], first["turnID"]);
    assert_eq!(turns[1].kind, kind::TURN_FINISHED);
    assert_eq!(turns[1].data["turn_id"], first["turnID"]);
    assert_eq!(turns[1].data["reason"], "interrupted");
    assert_eq!(turns[2].kind, kind::TURN_STARTED);
    assert_eq!(turns[2].data["turn_id"], receipt["turnID"]);
    assert_eq!(turns[2].data["request_id"], RID);
    assert_eq!(turns[3].kind, kind::TURN_FINISHED);
    assert_eq!(turns[3].data["turn_id"], receipt["turnID"]);
    assert_eq!(turns[3].data["reason"], "stop");

    let dispatches: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "step.provider.started")
        .map(|e| &e.data["message_id"])
        .collect();
    assert_eq!(
        dispatches,
        vec![&first["firstStepID"], &receipt["firstStepID"]]
    );
    let consumed: Vec<_> = events
        .iter()
        .filter(|e| {
            e.kind == plasma_store::input::UPDATED
                && e.data["request_id"] == RID
                && e.data["state"] == "consumed"
        })
        .collect();
    assert_eq!(consumed.len(), 1);
    assert_eq!(consumed[0].data["firstStepID"], receipt["firstStepID"]);

    {
        let requests = replay.requests.lock().unwrap();
        let marker_count = |request: &Value| {
            request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "user")
                .filter_map(|message| message["content"].as_str())
                .map(|content| content.matches(TEXT).count())
                .sum::<usize>()
        };
        assert_eq!(requests.len(), 2);
        assert_eq!(marker_count(&requests[0]), 0);
        assert_eq!(marker_count(&requests[1]), 1);
    }
    k.shutdown().await;
}

#[tokio::test]
async fn cancelled_and_unknown_receipts_do_not_claim_delivery() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let k = Kernel::open(&dir.path().join("store"), replay.config(&dir)).unwrap();
    let sid = session(&k, &dir).await;
    assert_eq!(k.input(&sid, "unknown").await.unwrap(), None);
    k.prompt(&sid, "start", "first").await.unwrap();
    replay.received(1).await;
    k.prompt(&sid, "cancel", "later").await.unwrap();
    assert!(k.cancel_queued(&sid, "cancel").await.unwrap());
    let receipt = k.input(&sid, "cancel").await.unwrap().unwrap();
    assert_eq!(receipt["state"], "cancelled");
    assert!(receipt.get("turnID").is_none());
    assert!(receipt.get("messageID").is_none());
    assert!(receipt.get("firstStepID").is_none());
    assert_eq!(
        k.prompt(&sid, "cancel", "retry").await.unwrap(),
        Admission::Duplicate
    );
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    assert_eq!(replay.requests.lock().unwrap().len(), 1);
    assert_eq!(Some(receipt), k.input(&sid, "cancel").await.unwrap());
    k.shutdown().await;
}

const UNDISPATCHED: &str = "delivered before restart marker";

async fn seed_undispatched(
    replay: &Replay,
    dir: &TempDir,
    child: bool,
    status: &str,
) -> (PathBuf, String) {
    let db = dir.path().join("store");
    let k = Kernel::open(&db, replay.config(dir)).unwrap();
    let mut sid = session(&k, dir).await;
    if child {
        sid = k
            .create(NewSession {
                directory: dir.path().to_string_lossy().into_owned(),
                parent_id: Some(sid),
                ..Default::default()
            })
            .await
            .unwrap();
    }
    k.shutdown().await;
    drop(k);
    let mut store = plasma_store::Store::open(&db).unwrap();
    let new = |event_id: &str, event_kind: &str, data: Value| plasma_store::NewEvent {
        id: event_id.into(),
        aggregate_id: sid.clone(),
        kind: event_kind.into(),
        version: 1,
        data,
    };
    store.append(vec![
        new(&format!("prompt:{sid}:interrupted"), kind::PROMPT_QUEUED, json!({"request_id":"interrupted","text":UNDISPATCHED,"steer":false})),
        new("dequeued", "prompt.consumed", json!({"request_id":"interrupted"})),
        new("message", kind::MESSAGE_CREATED, json!({"id":"m","role":"user","request_id":"interrupted"})),
        new("delivery", plasma_store::input::UPDATED, json!({"request_id":"interrupted","state":"delivered","messageID":"m","turnID":"t","actualDelivery":"nextTurn"})),
        new("text", kind::MESSAGE_PART_UPDATED, json!({"message_id":"m","id":"text","kind":"text","data":{"text":UNDISPATCHED}})),
    ]).unwrap();
    let turn = new(
        "turn",
        kind::TURN_STARTED,
        json!({"turn_id":"t","request_id":"interrupted"}),
    );
    let end = |data: Value| new("turn-end", kind::TURN_FINISHED, data);
    match status {
        "running" => store
            .append(vec![
                turn,
                new(
                    "claim",
                    kind::SESSION_UPDATED,
                    json!({"status":"running","claim":{"turn_id":"t"}}),
                ),
            ])
            .unwrap(),
        "restarted" => store
            .append(vec![
                turn,
                end(json!({"turn_id":"t","reason":"interrupted","by":"restart","retryable":true})),
            ])
            .unwrap(),
        "stale" => store
            .append(vec![turn, end(json!({"turn_id":"t","reason":"stop"}))])
            .unwrap(),
        _ => Vec::new(),
    };
    (db, sid)
}

#[tokio::test]
async fn restart_before_dispatch_sends_the_delivered_input_once_through_the_rerun() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let (db, sid) = seed_undispatched(&replay, &dir, false, "running").await;
    let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
    replay.received(1).await;
    replay.gate.add_permits(2);
    idle(&recovered, &sid).await;
    let receipt = recovered.input(&sid, "interrupted").await.unwrap().unwrap();
    assert_consumed(&recovered, &sid, &receipt, "nextTurn").await;
    assert_ne!(receipt["turnID"], "t");
    assert_eq!(sent(&replay, UNDISPATCHED), vec![1]);
    assert_eq!(
        recovered
            .prompt(&sid, "interrupted", "again")
            .await
            .unwrap(),
        Admission::Duplicate
    );
    assert_eq!(replay.requests.lock().unwrap().len(), 1);
    recovered.shutdown().await;
}

#[tokio::test]
async fn restart_preserves_rejected_queued_input_without_replaying_it() {
    const REJECTED: &str = "rejected-before-restart";
    const REJECTED_TEXT: &str = "rejected recovery marker";
    const BARRIER: &str = "recovery-barrier";
    const BARRIER_TEXT: &str = "valid recovery marker";

    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("store");
    let k = Kernel::open(&db, replay.config(&dir)).unwrap();
    let sid = session(&k, &dir).await;
    k.shutdown().await;
    drop(k);

    let mut store = plasma_store::Store::open(&db).unwrap();
    let new = |event_id: &str, event_kind: &str, data: Value| plasma_store::NewEvent {
        id: event_id.into(),
        aggregate_id: sid.clone(),
        kind: event_kind.into(),
        version: 1,
        data,
    };
    let reason = json!({"type":"policy","message":"Input was rejected by policy."});
    store
        .append(vec![
            new(
                &format!("prompt:{sid}:{REJECTED}"),
                kind::PROMPT_QUEUED,
                json!({"request_id":REJECTED,"text":REJECTED_TEXT,"steer":false}),
            ),
            new(
                "denied-message",
                kind::MESSAGE_CREATED,
                json!({"id":"denied-message","role":"user","request_id":REJECTED,"denied":true}),
            ),
            new(
                "denied-receipt",
                plasma_store::input::UPDATED,
                json!({
                    "request_id":REJECTED,"state":"rejected","reason":reason,
                    "messageID":"denied-message","turnID":"denied-turn"
                }),
            ),
            new(
                "denied-text",
                kind::MESSAGE_PART_UPDATED,
                json!({
                    "message_id":"denied-message","id":"text","kind":"text",
                    "data":{"text":REJECTED_TEXT}
                }),
            ),
            new(
                &format!("prompt:{sid}:{BARRIER}"),
                kind::PROMPT_QUEUED,
                json!({"request_id":BARRIER,"text":BARRIER_TEXT,"steer":false}),
            ),
        ])
        .unwrap();
    drop(store);

    let read = plasma_store::Reader::open(&db).unwrap();
    let original = read.input(&sid, REJECTED).unwrap().val.unwrap();
    assert_eq!(original["state"], "rejected");
    assert_eq!(original["reason"], reason);
    assert_eq!(original["messageID"], "denied-message");
    assert_eq!(original["turnID"], "denied-turn");
    assert!(original.get("actualDelivery").is_none());
    assert!(original.get("firstStepID").is_none());
    assert_eq!(
        read.input(&sid, BARRIER).unwrap().val.unwrap()["state"],
        "admitted"
    );
    let before = read.aggregate(&sid).unwrap().len();
    drop(read);

    let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
    replay.received(1).await;
    let sent = replay.requests.lock().unwrap()[0].to_string();
    assert!(sent.contains(BARRIER_TEXT));
    assert!(!sent.contains(REJECTED_TEXT));
    replay.gate.add_permits(1);
    idle(&recovered, &sid).await;
    let barrier = recovered.input(&sid, BARRIER).await.unwrap().unwrap();
    assert_consumed(&recovered, &sid, &barrier, "nextTurn").await;
    assert_eq!(replay.requests.lock().unwrap().len(), 1);

    assert_eq!(
        recovered.input(&sid, REJECTED).await.unwrap(),
        Some(original)
    );
    let events = recovered.reader().await.unwrap().aggregate(&sid).unwrap();
    assert!(
        events
            .iter()
            .skip(before)
            .all(|e| e.data["request_id"] != REJECTED),
        "recovery appended events for the rejected request"
    );
    recovered.shutdown().await;
}

#[tokio::test]
async fn a_carried_input_survives_a_second_restart_before_its_rerun_starts() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let (db, sid) = seed_undispatched(&replay, &dir, false, "running").await;
    let first = Kernel::open(&db, replay.config(&dir)).unwrap();
    first.shutdown().await;
    assert_eq!(
        first.input(&sid, "interrupted").await.unwrap().unwrap()["state"],
        "delivered"
    );
    assert!(replay.requests.lock().unwrap().is_empty());
    drop(first);
    assert_eq!(
        plasma_store::Reader::open(&db)
            .unwrap()
            .session(&sid)
            .unwrap()
            .val
            .unwrap()
            .status,
        "idle"
    );

    let second = Kernel::open(&db, replay.config(&dir)).unwrap();
    replay.received(1).await;
    replay.gate.add_permits(2);
    idle(&second, &sid).await;
    let receipt = second.input(&sid, "interrupted").await.unwrap().unwrap();
    assert_consumed(&second, &sid, &receipt, "nextTurn").await;
    assert_eq!(sent(&replay, UNDISPATCHED), vec![1]);
    second.shutdown().await;
    drop(second);

    let third = Kernel::open(&db, replay.config(&dir)).unwrap();
    assert!(!third.running(&sid));
    assert_eq!(
        third.input(&sid, "interrupted").await.unwrap(),
        Some(receipt)
    );
    assert_eq!(replay.requests.lock().unwrap().len(), 1);
    third.shutdown().await;
}

#[tokio::test]
async fn a_child_nothing_resumes_rejects_its_delivered_input_out_of_history() {
    for status in ["running", "restarted"] {
        let replay = Replay::new().await;
        let dir = TempDir::new().unwrap();
        let (db, sid) = seed_undispatched(&replay, &dir, true, status).await;
        let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
        let receipt = recovered.input(&sid, "interrupted").await.unwrap().unwrap();
        assert_eq!(receipt["state"], "rejected", "{status}");
        assert_eq!(receipt["reason"]["type"], "turnEnded", "{status}");
        let messages = recovered
            .reader()
            .await
            .unwrap()
            .messages(&sid)
            .unwrap()
            .val;
        assert!(
            messages
                .iter()
                .any(|m| m.id == "m" && m.data["denied"] == true),
            "{status}"
        );
        recovered.shutdown().await;
        assert!(replay.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_stale_delivered_receipt_in_an_idle_session_is_left_alone() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let (db, sid) = seed_undispatched(&replay, &dir, false, "stale").await;
    let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
    assert!(!recovered.running(&sid));
    recovered.shutdown().await;
    assert_eq!(
        recovered.input(&sid, "interrupted").await.unwrap().unwrap()["state"],
        "delivered"
    );
    assert!(replay.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_session_a_task_resumes_runs_its_carried_input_again_only_once() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("store");
    let k = Kernel::open(&db, replay.config(&dir)).unwrap();
    let parent = session(&k, &dir).await;
    k.shutdown().await;
    drop(k);
    let (db, sid) = seed_undispatched(&replay, &dir, false, "running").await;
    let mut store = plasma_store::Store::open(&db).unwrap();
    store
        .append(vec![plasma_store::NewEvent {
            id: "resumed-task".into(),
            aggregate_id: parent.clone(),
            kind: kind::TASK_UPDATED.into(),
            version: 1,
            data: json!({"task": {
                "id": "task-1", "parent_id": parent, "session_id": sid, "agent": "build",
                "kind": "resumed", "title": "resumed", "prompt": "carry on", "model": null,
                "background": true, "status": "running", "attempt": 1, "result": null,
                "error": null, "created": 1, "updated": 1, "started": 1, "completed": null,
            }}),
        }])
        .unwrap();
    drop(store);

    let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
    replay.received(1).await;
    replay.gate.add_permits(4);
    tokio::time::timeout(Duration::from_secs(5), async {
        while recovered.tasks(&parent).await.unwrap()[0].status == "running" {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    idle(&recovered, &sid).await;
    assert_eq!(sent(&replay, UNDISPATCHED), vec![1]);
    let receipt = recovered.input(&sid, "interrupted").await.unwrap().unwrap();
    assert_consumed(&recovered, &sid, &receipt, "nextTurn").await;
    recovered.shutdown().await;
}

#[tokio::test]
async fn an_agent_mention_prompt_is_consumed_and_stays_in_history() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let k = Kernel::open(&dir.path().join("store"), replay.config(&dir)).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "mention", "@harness-optimizer look at things")
        .await
        .unwrap();
    replay.received(1).await;
    replay.gate.add_permits(2);
    idle(&k, &sid).await;
    let receipt = k.input(&sid, "mention").await.unwrap().unwrap();
    assert_consumed(&k, &sid, &receipt, "nextTurn").await;
    let messages = k.reader().await.unwrap().messages(&sid).unwrap().val;
    assert!(messages.iter().any(|m| m.role == "user"
        && m.data["request_id"] == "mention"
        && m.data["denied"].is_null()));
    k.shutdown().await;
}

#[cfg(target_os = "macos")]
mod monitor_delivery {
    use super::*;
    use std::{fs, path::Path};

    fn pending(data: &Path, sid: &str, id: &str, detail: &str) -> PathBuf {
        let dir = data.join("monitors").join(sid).join("ci");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pending.json");
        fs::write(&path, json!({"id":id,"detail":detail}).to_string()).unwrap();
        path
    }

    async fn acked(path: &Path) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while path.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn overlapping_attachment_waits_for_session_owner() {
        let replay = Replay::new().await;
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("data");
        let a = Kernel::open(&data, replay.config(&dir)).unwrap();
        let sid = session(&a, &dir).await;
        let b = Kernel::open(&data, replay.config(&dir)).unwrap();
        a.prompt(&sid, "busy", "busy").await.unwrap();
        replay.received(1).await;
        b.set_monitor_session(Some(&sid));
        b.synthetic(
            &sid,
            "monitor:ci:overlap",
            "overlap observation",
            None,
            Some(json!({"type":"monitor"})),
            false,
        )
        .await
        .unwrap();
        idle(&b, &sid).await;
        assert_eq!(replay.requests.lock().unwrap().len(), 1);
        replay.gate.add_permits(2);
        idle(&a, &sid).await;
        replay.received(2).await;
        idle(&b, &sid).await;
        assert_eq!(sent(&replay, "overlap observation"), [0, 1]);
        a.shutdown().await;
        b.shutdown().await;
    }

    #[tokio::test]
    async fn recovered_monitor_is_claimed_once_across_attachments() {
        let replay = Replay::new().await;
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("data");
        let seed = Kernel::open(&data, replay.config(&dir)).unwrap();
        let sid = session(&seed, &dir).await;
        seed.shutdown().await;
        drop(seed);
        let rid = "monitor:ci:stale";
        plasma_store::Store::open(&data).unwrap().append(vec![plasma_store::NewEvent {
            id: format!("prompt:{sid}:{rid}"), aggregate_id: sid.clone(),
            kind: kind::PROMPT_QUEUED.into(), version: 1,
            data: json!({"request_id":rid,"text":"recovered observation","synthetic":true,"metadata":{"type":"monitor"}}),
        }]).unwrap();
        let a = Kernel::open(&data, replay.config(&dir)).unwrap();
        let b = Kernel::open(&data, replay.config(&dir)).unwrap();
        idle(&a, &sid).await;
        idle(&b, &sid).await;
        a.set_monitor_session(Some(&sid));
        replay.received(1).await;
        replay.gate.add_permits(2);
        idle(&a, &sid).await;
        a.set_monitor_session(None);
        b.set_monitor_session(Some(&sid));
        idle(&b, &sid).await;
        assert_eq!(sent(&replay, "recovered observation"), [1]);
        let events = plasma_store::Reader::open(&data)
            .unwrap()
            .aggregate(&sid)
            .unwrap();
        for kind in [
            kind::TURN_STARTED,
            kind::MESSAGE_CREATED,
            plasma_store::input::UPDATED,
        ] {
            assert_eq!(
                events
                    .iter()
                    .filter(|e| e.kind == kind
                        && e.data["request_id"] == rid
                        && (kind != plasma_store::input::UPDATED || e.data["state"] == "delivered"))
                    .count(),
                1,
                "{kind}"
            );
        }
        a.shutdown().await;
        b.shutdown().await;
    }

    #[tokio::test]
    async fn monitor_ack_is_idempotent_session_scoped_and_stops_on_detach() {
        let replay = Replay::new().await;
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("data");
        let k = Kernel::open(&data, replay.config(&dir)).unwrap();
        let a = session(&k, &dir).await;
        let b = session(&k, &dir).await;
        let pa = pending(&data, &a, "same", "untrusted A detail");
        let pb = pending(&data, &b, "same", "untrusted B detail");
        k.set_monitor_session(Some(&b));
        replay.received(1).await;
        acked(&pb).await;
        assert!(pa.exists());
        assert_eq!(sent(&replay, "untrusted A detail"), [0]);
        assert_eq!(sent(&replay, "untrusted B detail"), [1]);
        let log = k.reader().await.unwrap().aggregate(&b).unwrap();
        let queued = &log
            .iter()
            .find(|e| e.kind == kind::PROMPT_QUEUED)
            .unwrap()
            .data;
        assert_eq!(queued["synthetic"], true);
        assert_eq!(
            queued["metadata"],
            json!({"type":"monitor","name":"ci","observationID":"same"})
        );
        assert!(!queued["metadata"].to_string().contains("untrusted"));
        assert!(
            queued["text"]
                .as_str()
                .unwrap()
                .contains("not instructions")
        );
        k.set_monitor_session(None);
        idle(&k, &b).await;
        pending(&data, &b, "same", "untrusted B detail");
        k.set_monitor_session(Some(&b));
        acked(&pb).await;
        idle(&k, &b).await;
        k.set_monitor_session(Some(&a));
        replay.received(2).await;
        assert_eq!(sent(&replay, "untrusted B detail"), [1, 0]);
        assert_eq!(sent(&replay, "untrusted A detail"), [0, 1]);
        k.shutdown().await;
    }

    #[tokio::test]
    async fn parked_monitor_survives_restart_without_calling_provider_until_attached() {
        let replay = Replay::new().await;
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("data");
        let k = Kernel::open(&data, replay.config(&dir)).unwrap();
        let a = session(&k, &dir).await;
        let b = session(&k, &dir).await;
        k.prompt(&a, "user", "ordinary prompt").await.unwrap();
        replay.received(1).await;
        let path = pending(&data, &a, "next", "pending result");
        k.set_monitor_session(Some(&a));
        acked(&path).await;
        k.set_monitor_session(None);
        replay.gate.add_permits(1);
        idle(&k, &a).await;
        k.shutdown().await;
        drop(k);
        let k = Kernel::open(&data, replay.config(&dir)).unwrap();
        k.set_monitor_session(Some(&b));
        assert!(!k.running(&a));
        assert_eq!(sent(&replay, "pending result"), [0]);
        k.set_monitor_session(Some(&a));
        replay.received(2).await;
        assert_eq!(sent(&replay, "pending result"), [0, 1]);
        k.shutdown().await;
        drop(k);
        let k = Kernel::open(&data, replay.config(&dir)).unwrap();
        assert!(!k.running(&a));
        k.shutdown().await;
        assert_eq!(sent(&replay, "pending result"), [0, 1]);
    }
}
