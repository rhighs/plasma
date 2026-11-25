//! Store reads behind the server: they stay off the runtime's workers and
//! cost what the caller asks for, not what the store holds.

#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use plasma_kernel::{Config, Kernel};
use plasma_store::{NewEvent, Store, kind};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;

const AUTH: &str = "Basic cGxhc21hOnB3";

struct Boot {
    _tmp: tempfile::TempDir,
    addr: std::net::SocketAddr,
    stop: CancellationToken,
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

async fn boot(seed: impl FnOnce(&mut Store) -> Test) -> Result<Boot, Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let mut store = Store::open(&data)?;
    seed(&mut store)?;
    drop(store);
    let kernel = Kernel::open(&data, Config::new(Vec::new(), tmp.path().join("creds")))?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let stop = CancellationToken::new();
    let (clients, _) = tokio::sync::watch::channel(0);
    tokio::spawn(plasma_server::serve(
        kernel.clone(),
        listener,
        plasma_server::Opts {
            dir: tmp.path().to_string_lossy().into_owned(),
            password: "pw".into(),
            version: "test".into(),
            model: None,
            config: None,
            providers: tmp.path().join("cells"),
            oauth: plasma_provider::OAuth::default(),
            clients,
        },
        stop.clone(),
    ));
    Ok(Boot {
        _tmp: tmp,
        addr,
        stop,
        kernel,
    })
}

impl Boot {
    async fn shutdown(self) {
        self.stop.cancel();
        self.kernel.shutdown().await;
    }

    fn send(&self, path: &str) -> std::io::Result<TcpStream> {
        let mut s = TcpStream::connect(self.addr)?;
        s.set_read_timeout(Some(Duration::from_secs(60)))?;
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: x\r\nAuthorization: {AUTH}\r\nConnection: close\r\n\r\n"
        )?;
        Ok(s)
    }

    /// The body of one request, over a socket of its own so the test's reads do
    /// not depend on the runtime under test.
    fn get(&self, path: &str) -> Result<Value, Box<dyn std::error::Error>> {
        let mut out = String::new();
        self.send(path)?.read_to_string(&mut out)?;
        let (head, body) = out.split_once("\r\n\r\n").ok_or("no response")?;
        assert!(head.starts_with("HTTP/1.1 200"), "{path}: {head}");
        Ok(serde_json::from_str(body)?)
    }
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
    let mut idle = Duration::ZERO;
    for _ in 0..5 {
        let t = Instant::now();
        h.get("/api/info")?;
        idle = idle.max(t.elapsed());
    }
    let mut stream = h.send("/api/event?after=0")?;
    let begun = Instant::now();
    let mut slowest = Duration::ZERO;
    while begun.elapsed() < Duration::from_secs(2) {
        let t = Instant::now();
        h.get("/api/info")?;
        slowest = slowest.max(t.elapsed());
        std::thread::sleep(Duration::from_millis(20));
    }
    let bound = idle * 50 + Duration::from_secs(2);
    assert!(
        slowest < bound,
        "a request waited {slowest:?} (idle {idle:?}) behind the stream's store reads"
    );
    let mut seen = String::new();
    let mut buf = [0u8; 65536];
    let by = Instant::now() + Duration::from_secs(60);
    while !seen.contains("r39") {
        assert!(
            Instant::now() < by,
            "the stream never carried the last receipt"
        );
        let n = stream.read(&mut buf)?;
        assert!(n > 0, "the stream ended before the last receipt");
        seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    drop(stream);
    h.shutdown().await;
    Ok(())
}
