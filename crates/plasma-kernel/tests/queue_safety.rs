#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use plasma_kernel::{
    Admission, Attachment, Config, Delivery, Error, Hook, Kernel, Lifecycle, NewSession, Outcome,
    kind,
};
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
        let captured = requests.clone();
        let permits = gate.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let captured = captured.clone();
                let permits = permits.clone();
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
        cfg.hooks.clear();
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

#[derive(Debug)]
struct DenyFirst;

impl Hook for DenyFirst {
    fn actor(&self) -> &str {
        "deny-first"
    }
    fn revision(&self) -> &str {
        "1"
    }
    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == "input.submitted").then_some(Delivery::Request)
    }
    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            let value = serde_json::to_string(&ev.params()).unwrap();
            Ok(if value.contains("forbidden-input") {
                Outcome::Deny("blocked".into())
            } else {
                Outcome::Noop
            })
        })
    }
}

#[derive(Debug)]
struct ContextFirst;

impl Hook for ContextFirst {
    fn actor(&self) -> &str {
        "context-first"
    }
    fn revision(&self) -> &str {
        "1"
    }
    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == "input.submitted").then_some(Delivery::Request)
    }
    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            let value = serde_json::to_string(&ev.params()).unwrap();
            Ok(if value.contains("forbidden-input") {
                Outcome::Context(vec!["forbidden-context".into()])
            } else {
                Outcome::Noop
            })
        })
    }
}

#[tokio::test]
async fn denied_then_allowed_keeps_audit_without_provider_history() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let mut cfg = replay.config(&dir);
    cfg.hooks.push(Arc::new(ContextFirst));
    cfg.hooks.push(Arc::new(DenyFirst));
    let k = Kernel::open(&dir.path().join("store"), cfg).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt_files(
        &sid,
        "denied",
        "forbidden-input",
        vec![Attachment {
            path: "secret.txt".into(),
            text: "forbidden-file".into(),
        }],
        false,
    )
    .await
    .unwrap();
    idle(&k, &sid).await;
    assert!(replay.requests.lock().unwrap().is_empty());
    let events = k.reader().await.unwrap().aggregate(&sid).unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == kind::MESSAGE_CREATED && e.data["request_id"] == "denied")
    );
    assert!(
        events
            .iter()
            .any(|e| e.kind == kind::TURN_FINISHED && e.data["reason"] == "denied")
    );
    let receipt = k.input(&sid, "denied").await.unwrap().unwrap();
    assert_eq!(receipt["state"], "rejected");
    assert_eq!(receipt["reason"]["type"], "policy");
    assert!(receipt.get("actualDelivery").is_none());
    assert!(receipt.get("firstStepID").is_none());
    let messages = k.reader().await.unwrap().messages(&sid).unwrap().val;
    assert!(messages.iter().any(|m| {
        m.data["denied"] == true
            && m.parts.iter().any(|p| p.data["text"] == "forbidden-input")
            && m.parts
                .iter()
                .any(|p| p.data["text"] == "forbidden-context")
    }));
    k.prompt(&sid, "allowed", "allowed-input").await.unwrap();
    replay.received(1).await;
    let sent = replay.requests.lock().unwrap()[0].to_string();
    assert!(sent.contains("allowed-input"));
    assert!(!sent.contains("forbidden-input"));
    assert!(!sent.contains("forbidden-file"));
    assert!(!sent.contains("forbidden-context"));
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    k.shutdown().await;
}

#[tokio::test]
async fn denied_steering_does_not_hide_earlier_accepted_input() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let mut cfg = replay.config(&dir);
    cfg.hooks.push(Arc::new(DenyFirst));
    let k = Kernel::open(&dir.path().join("store"), cfg).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "first", "earlier-accepted").await.unwrap();
    replay.received(1).await;
    k.prompt_files(
        &sid,
        "denied-steer",
        "forbidden-input",
        vec![Attachment {
            path: "secret.txt".into(),
            text: "forbidden-file".into(),
        }],
        true,
    )
    .await
    .unwrap();
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    k.prompt(&sid, "next", "later-accepted").await.unwrap();
    replay.received(2).await;
    let sent = replay.requests.lock().unwrap()[1].to_string();
    assert!(sent.contains("earlier-accepted"));
    assert!(sent.contains("later-accepted"));
    assert!(!sent.contains("forbidden-input"));
    assert!(!sent.contains("forbidden-file"));
    assert_eq!(
        k.reader()
            .await
            .unwrap()
            .aggregate(&sid)
            .unwrap()
            .iter()
            .filter(|e| e.kind == kind::MESSAGE_CREATED && e.data["request_id"] == "denied-steer")
            .count(),
        1
    );
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    k.shutdown().await;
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

        // On this current-thread runtime, shutdown aborts the recovered jobs
        // before they run, after recovery has committed the idle state.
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

const PRE_PROMOTION_TEXT: &str = "original queued successor marker";

#[derive(Debug, Default)]
struct HoldSuccessor(tokio::sync::Notify);

impl Hook for HoldSuccessor {
    fn actor(&self) -> &str {
        "hold-successor"
    }

    fn revision(&self) -> &str {
        "1"
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == "input.submitted").then_some(Delivery::Request)
    }

    fn deadline(&self) -> Option<Duration> {
        Some(Duration::from_secs(60))
    }

    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            if let Lifecycle::InputSubmitted(p) = ev
                && p.content.iter().any(|block| {
                    matches!(block, aclp::events::ContentBlock::Text { text }
                        if text == PRE_PROMOTION_TEXT)
                })
            {
                self.0.notify_one();
                // Only aborting the old turn task should end this wait.
                std::future::pending::<()>().await;
            }
            Ok(Outcome::Noop)
        })
    }
}

#[tokio::test]
async fn restart_recovers_successor_before_durable_promotion() {
    const RID: &str = "queued-successor";

    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("store");
    let hook = Arc::new(HoldSuccessor::default());
    let mut cfg = replay.config(&dir);
    cfg.hooks.push(hook.clone());
    let k = Kernel::open(&db, cfg).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "predecessor", "first").await.unwrap();
    replay.received(1).await;
    let first = k.input(&sid, "predecessor").await.unwrap().unwrap();
    assert_consumed(&k, &sid, &first, "nextTurn").await;

    assert!(matches!(
        k.prompt_files(&sid, RID, PRE_PROMOTION_TEXT, vec![], false)
            .await
            .unwrap(),
        Admission::Queued(_)
    ));
    let admitted = k.input(&sid, RID).await.unwrap().unwrap();
    assert_eq!(admitted["state"], "admitted");
    assert_eq!(admitted["requestID"], RID);
    assert_eq!(admitted["sessionID"], sid);
    assert_eq!(admitted["intent"], "queue");
    assert_eq!(admitted["admission"], "queued");
    for field in ["actualDelivery", "turnID", "messageID", "firstStepID"] {
        assert!(admitted.get(field).is_none(), "unexpected {field}");
    }

    // The driver has already popped the successor. Gate only its durable
    // promotion, before the user-message append and turn.started.
    replay.gate.add_permits(1);
    assert!(
        tokio::time::timeout(Duration::from_secs(5), hook.0.notified())
            .await
            .is_ok(),
        "successor did not reach the promotion gate"
    );

    let reader = k.reader().await.unwrap();
    let events = reader.aggregate(&sid).unwrap();
    let finished = events
        .iter()
        .position(|e| e.kind == kind::TURN_FINISHED && e.data["turn_id"] == first["turnID"])
        .unwrap();
    assert_eq!(events[finished].data["reason"], "stop");
    assert!(
        events[finished + 1..]
            .iter()
            .any(|e| e.kind == kind::SESSION_UPDATED && e.data["status"] == "idle")
    );
    assert_eq!(reader.session(&sid).unwrap().val.unwrap().status, "idle");
    let queued: Vec<_> = events
        .iter()
        .filter(|e| e.kind == kind::PROMPT_QUEUED && e.data["request_id"] == RID)
        .collect();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].data["text"], PRE_PROMOTION_TEXT);
    assert!(!events.iter().any(|e| {
        matches!(e.kind.as_str(), kind::TURN_STARTED | kind::MESSAGE_CREATED)
            && e.data["request_id"] == RID
    }));
    assert_eq!(k.input(&sid, RID).await.unwrap().as_ref(), Some(&admitted));
    assert_eq!(replay.requests.lock().unwrap().len(), 1);
    drop(reader);

    // Shut down without releasing the guard or waiting for its deadline.
    assert!(
        tokio::time::timeout(Duration::from_secs(5), k.shutdown())
            .await
            .is_ok(),
        "kernel shutdown stalled at the promotion gate"
    );
    assert_eq!(k.input(&sid, RID).await.unwrap().as_ref(), Some(&admitted));
    assert_eq!(replay.requests.lock().unwrap().len(), 1);
    drop(k);

    let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
    replay.received(2).await;
    replay.gate.add_permits(1);
    idle(&recovered, &sid).await;

    let receipt = recovered.input(&sid, RID).await.unwrap().unwrap();
    for field in ["requestID", "sessionID", "revision", "intent", "admission"] {
        assert_eq!(receipt[field], admitted[field], "changed {field}");
    }
    assert_ne!(receipt["turnID"], first["turnID"]);
    assert_consumed(&recovered, &sid, &receipt, "nextTurn").await;
    let events = recovered.reader().await.unwrap().aggregate(&sid).unwrap();
    for kind in [
        kind::PROMPT_QUEUED,
        kind::TURN_STARTED,
        kind::MESSAGE_CREATED,
    ] {
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == kind && e.data["request_id"] == RID)
                .count(),
            1,
            "{kind}"
        );
    }
    let dispatches: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "step.provider.started")
        .map(|e| &e.data["message_id"])
        .collect();
    assert_eq!(
        dispatches,
        vec![&first["firstStepID"], &receipt["firstStepID"]]
    );
    {
        let requests = replay.requests.lock().unwrap();
        let marker_count = |request: &Value| {
            request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "user")
                .filter_map(|message| message["content"].as_str())
                .map(|text| text.matches(PRE_PROMOTION_TEXT).count())
                .sum::<usize>()
        };
        assert_eq!(requests.len(), 2);
        assert_eq!(marker_count(&requests[0]), 0);
        assert_eq!(marker_count(&requests[1]), 1);
    }
    recovered.shutdown().await;
    drop(recovered);

    let reopened = Kernel::open(&db, replay.config(&dir)).unwrap();
    assert!(!reopened.running(&sid));
    assert_eq!(reopened.input(&sid, RID).await.unwrap(), Some(receipt));
    assert_eq!(replay.requests.lock().unwrap().len(), 2);
    reopened.shutdown().await;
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

    // Leave the response gated so the interrupt takes the exit before steer drain.
    assert!(k.interrupt(&sid));
    replay.received(2).await;
    // No response has been released: consumption records local dispatch only.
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
    // Seed the denied audit message as well as the receipt: recovery uses
    // the message's request ID, not input.updated, to exclude this request.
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

    // No denial hook is installed on reopen: an accidental replay must not
    // be able to pass by getting rejected again.
    let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
    replay.received(1).await;
    let sent = replay.requests.lock().unwrap()[0].to_string();
    assert!(sent.contains(BARRIER_TEXT));
    assert!(!sent.contains(REJECTED_TEXT));
    replay.gate.add_permits(1);
    // The valid prompt was seeded second in the same session FIFO.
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

#[derive(Debug)]
struct DenyModel;

impl Hook for DenyModel {
    fn actor(&self) -> &str {
        "deny-model"
    }
    fn revision(&self) -> &str {
        "1"
    }
    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == "model.requested").then_some(Delivery::Request)
    }
    fn call<'a>(&'a self, _: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async { Ok(Outcome::Deny("test denial".into())) })
    }
}

#[tokio::test]
async fn model_policy_denial_never_claims_provider_consumption() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let mut cfg = replay.config(&dir);
    cfg.hooks.push(Arc::new(DenyModel));
    let k = Kernel::open(&dir.path().join("store"), cfg).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "denied-model", "input").await.unwrap();
    idle(&k, &sid).await;
    let receipt = k.input(&sid, "denied-model").await.unwrap().unwrap();
    assert_eq!(receipt["state"], "rejected");
    assert!(receipt.get("messageID").is_some());
    assert!(receipt.get("turnID").is_some());
    assert!(receipt.get("firstStepID").is_none());
    assert!(replay.requests.lock().unwrap().is_empty());
    k.shutdown().await;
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
async fn a_corrupt_input_row_in_one_session_does_not_stop_the_others_recovering() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let (db, sid) = seed_undispatched(&replay, &dir, false, "running").await;
    let k = Kernel::open(&db, replay.config(&dir)).unwrap();
    let broken = session(&k, &dir).await;
    k.shutdown().await;
    drop(k);
    let mut store = plasma_store::Store::open(&db).unwrap();
    store
        .append(vec![plasma_store::NewEvent {
            id: "broken-input".into(),
            aggregate_id: broken.clone(),
            kind: plasma_store::input::UPDATED.into(),
            version: 1,
            data: json!({"request_id":"x","admission":"queued"}),
        }])
        .unwrap();
    drop(store);
    let conn = rusqlite::Connection::open(db.join("kernel.db")).unwrap();
    assert_eq!(
        conn.execute("UPDATE events SET data = '{' WHERE id = 'broken-input'", [])
            .unwrap(),
        1
    );
    drop(conn);

    let recovered = Kernel::open(&db, replay.config(&dir)).unwrap();
    replay.received(1).await;
    replay.gate.add_permits(2);
    idle(&recovered, &sid).await;
    let receipt = recovered.input(&sid, "interrupted").await.unwrap().unwrap();
    assert_consumed(&recovered, &sid, &receipt, "nextTurn").await;
    assert_eq!(sent(&replay, UNDISPATCHED), vec![1]);
    assert!(
        recovered
            .reader()
            .await
            .unwrap()
            .delivered(&broken)
            .is_err()
    );
    recovered.shutdown().await;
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

#[derive(Debug, Default)]
struct DenyFirstModel(AtomicUsize);

impl Hook for DenyFirstModel {
    fn actor(&self) -> &str {
        "deny-first-model"
    }

    fn revision(&self) -> &str {
        "1"
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == "model.requested").then_some(Delivery::Request)
    }

    fn call<'a>(&'a self, _: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            Ok(if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                Outcome::Deny("first dispatch denied".into())
            } else {
                Outcome::Noop
            })
        })
    }
}

#[tokio::test]
async fn rerun_that_cannot_dispatch_rejects_the_carried_input_out_of_history() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let (db, sid) = seed_undispatched(&replay, &dir, false, "running").await;
    let mut cfg = replay.config(&dir);
    cfg.hooks.push(Arc::new(DenyFirstModel::default()));
    let recovered = Kernel::open(&db, cfg).unwrap();
    let rejected = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let receipt = recovered.input(&sid, "interrupted").await.unwrap().unwrap();
            if receipt["state"] == "rejected" {
                break receipt;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(rejected["reason"]["type"], "turnEnded");
    assert!(rejected.get("firstStepID").is_none());
    idle(&recovered, &sid).await;
    assert!(replay.requests.lock().unwrap().is_empty());

    recovered.prompt(&sid, "retry", UNDISPATCHED).await.unwrap();
    replay.received(1).await;
    replay.gate.add_permits(2);
    idle(&recovered, &sid).await;
    assert_eq!(sent(&replay, UNDISPATCHED), vec![1]);
    let retry = recovered.input(&sid, "retry").await.unwrap().unwrap();
    assert_consumed(&recovered, &sid, &retry, "nextTurn").await;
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

#[derive(Debug, Default)]
struct HoldSecondStep {
    calls: AtomicUsize,
    reached: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl Hook for HoldSecondStep {
    fn actor(&self) -> &str {
        "hold-second-step"
    }

    fn revision(&self) -> &str {
        "1"
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == "model.requested").then_some(Delivery::Request)
    }

    fn deadline(&self) -> Option<Duration> {
        Some(Duration::from_secs(60))
    }

    fn call<'a>(&'a self, _: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 1 {
                self.reached.notify_one();
                self.release.notified().await;
            }
            Ok(Outcome::Noop)
        })
    }
}

const STEERED: &str = "steered before interrupt marker";

async fn steered_then_interrupted(
    replay: &Replay,
    dir: &TempDir,
    synthetic: bool,
) -> (Kernel, String) {
    let hook = Arc::new(HoldSecondStep::default());
    let mut cfg = replay.config(dir);
    cfg.hooks.push(hook.clone());
    let k = Kernel::open(&dir.path().join("store"), cfg).unwrap();
    let sid = session(&k, dir).await;
    k.prompt(&sid, "start", "first").await.unwrap();
    replay.received(1).await;
    if synthetic {
        k.synthetic(
            &sid,
            "steer",
            STEERED,
            Some("task finished".into()),
            None,
            true,
        )
        .await
        .unwrap();
    } else {
        k.prompt(&sid, "steer", STEERED).await.unwrap();
    }
    replay.gate.add_permits(1);
    tokio::time::timeout(Duration::from_secs(5), hook.reached.notified())
        .await
        .unwrap();
    let steered = k.input(&sid, "steer").await.unwrap().unwrap();
    assert_eq!(steered["state"], "delivered");
    assert!(k.interrupt(&sid));
    hook.release.notify_one();
    idle(&k, &sid).await;
    (k, sid)
}

#[tokio::test]
async fn interrupt_between_steer_and_dispatch_rejects_out_of_history_and_retry_sends_once() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let (k, sid) = steered_then_interrupted(&replay, &dir, false).await;

    let rejected = k.input(&sid, "steer").await.unwrap().unwrap();
    assert_eq!(rejected["state"], "rejected");
    assert_eq!(rejected["reason"]["type"], "turnEnded");
    assert!(rejected.get("firstStepID").is_none());
    assert_eq!(sent(&replay, STEERED), vec![0]);

    k.prompt(&sid, "retry", STEERED).await.unwrap();
    replay.received(2).await;
    replay.gate.add_permits(2);
    idle(&k, &sid).await;
    assert_eq!(sent(&replay, STEERED), vec![0, 1]);
    let retry = k.input(&sid, "retry").await.unwrap().unwrap();
    assert_consumed(&k, &sid, &retry, "nextTurn").await;
    k.shutdown().await;
}

#[tokio::test]
async fn interrupt_between_steer_and_dispatch_keeps_a_synthetic_input_for_the_model() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let (k, sid) = steered_then_interrupted(&replay, &dir, true).await;

    let rejected = k.input(&sid, "steer").await.unwrap().unwrap();
    assert_eq!(rejected["state"], "rejected");
    assert_eq!(sent(&replay, STEERED), vec![0]);

    k.prompt(&sid, "next", "later").await.unwrap();
    replay.received(2).await;
    replay.gate.add_permits(2);
    idle(&k, &sid).await;
    assert_eq!(sent(&replay, STEERED), vec![0, 1]);
    let messages = k.reader().await.unwrap().messages(&sid).unwrap().val;
    assert!(
        messages
            .iter()
            .any(|m| m.data["request_id"] == "steer" && m.data["denied"].is_null())
    );
    k.shutdown().await;
}

#[tokio::test]
async fn denied_steer_batch_does_not_leave_its_accepted_sibling_in_history() {
    const TEXT: &str = "accepted sibling marker";

    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let mut cfg = replay.config(&dir);
    cfg.hooks.push(Arc::new(DenyFirst));
    let k = Kernel::open(&dir.path().join("store"), cfg).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "start", "first").await.unwrap();
    replay.received(1).await;
    k.prompt(&sid, "accepted", TEXT).await.unwrap();
    k.prompt(&sid, "denied", "forbidden-input").await.unwrap();
    replay.gate.add_permits(1);
    idle(&k, &sid).await;

    let accepted = k.input(&sid, "accepted").await.unwrap().unwrap();
    assert_eq!(accepted["state"], "rejected");
    assert_eq!(accepted["reason"]["type"], "turnEnded");
    let denied = k.input(&sid, "denied").await.unwrap().unwrap();
    assert_eq!(denied["state"], "rejected");
    assert_eq!(denied["reason"]["type"], "policy");

    k.prompt(&sid, "next", "later").await.unwrap();
    replay.received(2).await;
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    assert_eq!(sent(&replay, TEXT), vec![0, 0]);
    assert_eq!(sent(&replay, "forbidden-input"), vec![0, 0]);

    k.prompt(&sid, "retry", TEXT).await.unwrap();
    replay.received(3).await;
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    assert_eq!(sent(&replay, TEXT), vec![0, 0, 1]);
    k.shutdown().await;
}

#[tokio::test]
async fn a_denied_steer_between_accepted_ones_rejects_all_three_out_of_history() {
    const A: &str = "first accepted sibling marker";
    const C: &str = "last accepted sibling marker";

    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let mut cfg = replay.config(&dir);
    cfg.hooks.push(Arc::new(DenyFirst));
    let k = Kernel::open(&dir.path().join("store"), cfg).unwrap();
    let sid = session(&k, &dir).await;
    k.prompt(&sid, "start", "first").await.unwrap();
    replay.received(1).await;
    k.prompt(&sid, "a", A).await.unwrap();
    k.prompt(&sid, "denied", "forbidden-input").await.unwrap();
    k.prompt(&sid, "c", C).await.unwrap();
    replay.gate.add_permits(1);
    idle(&k, &sid).await;

    for (rid, reason) in [("a", "turnEnded"), ("denied", "policy"), ("c", "turnEnded")] {
        let receipt = k.input(&sid, rid).await.unwrap().unwrap();
        assert_eq!(receipt["state"], "rejected", "{rid}");
        assert_eq!(receipt["reason"]["type"], reason, "{rid}");
        assert!(receipt.get("firstStepID").is_none(), "{rid}");
    }
    assert_eq!(replay.requests.lock().unwrap().len(), 1);

    k.prompt(&sid, "next", "later").await.unwrap();
    replay.received(2).await;
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    for text in [A, C, "forbidden-input"] {
        assert_eq!(sent(&replay, text), vec![0, 0], "{text}");
    }

    k.prompt(&sid, "retry-a", A).await.unwrap();
    replay.received(3).await;
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    k.prompt(&sid, "retry-c", C).await.unwrap();
    replay.received(4).await;
    replay.gate.add_permits(1);
    idle(&k, &sid).await;
    assert_eq!(sent(&replay, A), vec![0, 0, 1, 1]);
    assert_eq!(sent(&replay, C), vec![0, 0, 0, 1]);
    k.shutdown().await;
}
