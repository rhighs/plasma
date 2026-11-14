#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use plasma_kernel::{
    Admission, Attachment, Config, Delivery, Error, Hook, Kernel, Lifecycle, NewSession, Outcome,
    kind,
};
use plasma_provider::{Auth, Cell, Model, Reasoning, Wire};
use serde_json::Value;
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
        let cell = Cell {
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
        let mut cfg = Config::new(vec![cell], dir.path().join("creds"));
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
    k.prompt(&sid, "waiting", "second").await.unwrap();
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
    k.shutdown().await;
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

#[tokio::test]
async fn denied_then_allowed_keeps_audit_without_provider_history() {
    let replay = Replay::new().await;
    let dir = TempDir::new().unwrap();
    let mut cfg = replay.config(&dir);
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
    let messages = k.reader().await.unwrap().messages(&sid).unwrap().val;
    assert!(
        messages.iter().any(|m| m.data["denied"] == true
            && m.parts.iter().any(|p| p.data["text"] == "forbidden-input"))
    );
    k.prompt(&sid, "allowed", "allowed-input").await.unwrap();
    replay.received(1).await;
    let sent = replay.requests.lock().unwrap()[0].to_string();
    assert!(sent.contains("allowed-input"));
    assert!(!sent.contains("forbidden-input"));
    assert!(!sent.contains("forbidden-file"));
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
    let sent = replay.requests.lock().unwrap()[1].to_string();
    assert!(sent.contains("original bytes"));
    assert!(!sent.contains("changed bytes"));
    replay.gate.add_permits(2);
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
    recovered.shutdown().await;
}
