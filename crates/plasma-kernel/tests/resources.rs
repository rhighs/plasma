use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::resources::{Min, Settings};
use plasma_kernel::{Action, Config, Kernel, NewSession, Rule, Rules, Signal, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, oneshot};

type Test = Result<(), Box<dyn std::error::Error>>;

const NOTE: &str = "Low resources:";
const HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text(t: &str) -> Vec<String> {
    vec![
        chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
        chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}})),
        "data: [DONE]\n\n".into(),
    ]
}

fn tool(id: &str, name: &str, args: Value) -> Vec<String> {
    let args = args.to_string();
    vec![
        chunk(
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args}}]}}]}),
        ),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
        chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}})),
        "data: [DONE]\n\n".into(),
    ]
}

type Bodies = Arc<Mutex<Vec<Value>>>;

/// Serves one script per request, in order, and records each request body.
/// The first response waits for `hold`.
async fn serve(
    scripts: Vec<Vec<String>>,
    hold: Option<oneshot::Receiver<()>>,
) -> std::io::Result<(String, Bodies)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let bodies = Bodies::default();
    let seen = Arc::clone(&bodies);
    let mut scripts = std::collections::VecDeque::from(scripts);
    let mut hold = hold;
    tokio::spawn(async move {
        while let Some(script) = scripts.pop_front() {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 8192];
            let body = loop {
                let Ok(n) = sock.read(&mut tmp).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&tmp[..n]);
                let head = String::from_utf8_lossy(&buf).to_string();
                let Some(end) = head.find("\r\n\r\n") else {
                    continue;
                };
                let len = head[..end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if buf.len() >= end + 4 + len {
                    break buf[end + 4..end + 4 + len].to_vec();
                }
            };
            if let (Ok(v), Ok(mut b)) = (serde_json::from_slice::<Value>(&body), seen.lock()) {
                b.push(v);
            }
            if let Some(h) = hold.take() {
                let _ = h.await;
            }
            if sock.write_all(HEAD.as_bytes()).await.is_err() {
                return;
            }
            for c in script {
                if sock.write_all(c.as_bytes()).await.is_err() {
                    return;
                }
            }
            let _ = sock.shutdown().await;
        }
    });
    Ok((url, bodies))
}

struct Env {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    work: PathBuf,
    fake: PathBuf,
}

fn env() -> std::io::Result<Env> {
    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    std::fs::write(work.join("a.txt"), "one\n")?;
    Ok(Env {
        data: tmp.path().join("data"),
        fake: tmp.path().join("fake.json"),
        work,
        _tmp: tmp,
    })
}

const MIB: u64 = 1 << 20;

/// Free space of the fake volume in MiB; it holds 100 GiB.
fn put(e: &Env, free: u64) -> std::io::Result<()> {
    std::fs::write(
        &e.fake,
        json!({
            "disk": { "free": free * MIB, "total": 100u64 << 30, "place": "/vol" },
            "memory": { "available": 8u64 << 30, "total": 16u64 << 30 },
        })
        .to_string(),
    )
}

fn cfg(e: &Env, url: &str, enabled: bool) -> Result<Config, Box<dyn std::error::Error>> {
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: url.into(),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m1".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let mut c = Config::new(vec![provider], e.data.join("cred"));
    c.rules = Rules::new(vec![Rule::new("*", "*", Action::Allow)?]);
    c.model = Some("fake/m1".into());
    c.skill_load = |cwd: &Path| plasma_kernel::skills::scan(&cwd.join("home"), cwd);
    c.resources = Settings {
        enabled,
        disk: Some(Min::Bytes(1000 * MIB)),
        memory: Some(Min::Percent(10.0)),
        fake: Some(e.fake.clone()),
        ..Settings::default()
    };
    Ok(c)
}

async fn open(
    e: &Env,
    c: Config,
) -> Result<(Kernel, String, broadcast::Receiver<Signal>), Box<dyn std::error::Error>> {
    let k = Kernel::open(&e.data, c)?;
    let sid = session(&k, e).await?;
    let rx = k.subscribe();
    Ok((k, sid, rx))
}

async fn session(k: &Kernel, e: &Env) -> Result<String, plasma_kernel::Error> {
    k.create(NewSession {
        title: "t".into(),
        directory: e.work.display().to_string(),
        ..NewSession::default()
    })
    .await
}

async fn until(
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
    want: &str,
) -> Result<Signal, Box<dyn std::error::Error>> {
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(s) => {
                    let (k, id) = match &s {
                        Signal::Durable(e) => (e.kind.as_str(), e.aggregate_id.as_str()),
                        Signal::Live {
                            kind, session_id, ..
                        } => (*kind, session_id.as_str()),
                    };
                    if k == want && (sid.is_empty() || id == sid) {
                        return Ok(s);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => return Err(e),
            }
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await??)
}

async fn turn(
    k: &Kernel,
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
    rid: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    k.prompt(sid, rid, "go").await?;
    until(rx, sid, kind::TURN_FINISHED).await?;
    Ok(())
}

fn notes(bodies: &Bodies) -> Vec<usize> {
    bodies
        .lock()
        .map(|b| {
            b.iter()
                .map(|v| v.to_string().matches(NOTE).count())
                .collect()
        })
        .unwrap_or_default()
}

async fn recorded(k: &Kernel, sid: &str) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    Ok(k.reader()
        .await?
        .messages(sid)?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.id.starts_with("resources:"))
        .map(|p| p.data.clone())
        .collect())
}

#[tokio::test]
async fn a_low_disk_is_told_once_to_a_running_turn_across_steps() -> Test {
    let e = env()?;
    put(&e, 5000)?;
    let (hold, release) = oneshot::channel();
    let (url, bodies) = serve(
        vec![
            tool("c1", "read", json!({"path": "a.txt"})),
            tool("c2", "read", json!({"path": "a.txt"})),
            tool("c3", "read", json!({"path": "a.txt"})),
            text("done"),
        ],
        Some(release),
    )
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, true)?).await?;
    k.resources_tick().await;
    k.prompt(&sid, "r1", "go").await?;
    while bodies.lock().map_or(0, |b| b.len()) == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    put(&e, 900)?;
    k.resources_tick().await;
    let _ = hold.send(());
    until(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(notes(&bodies), [0, 1, 1, 1]);
    let parts = recorded(&k, &sid).await?;
    assert_eq!(parts.len(), 1);
    let text = parts[0]["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("disk: 0.9 GiB free of 100 GiB on /vol (1%)"),
        "{text}"
    );
    assert!(
        text.ends_with("and ask the user before deleting anything else."),
        "{text}"
    );
    assert_eq!(parts[0]["synthetic"], true);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_worse_reading_and_a_new_episode_are_told_again() -> Test {
    let e = env()?;
    put(&e, 5000)?;
    let (url, bodies) = serve((0..7).map(|_| text("ok")).collect(), None).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, true)?).await?;
    for (i, free) in [5000, 900, 800, 450, 1100, 2000, 900]
        .into_iter()
        .enumerate()
    {
        put(&e, free)?;
        k.resources_tick().await;
        turn(&k, &mut rx, &sid, &format!("r{i}")).await?;
    }
    assert_eq!(notes(&bodies), [0, 1, 1, 2, 2, 2, 3]);
    assert_eq!(recorded(&k, &sid).await?.len(), 3);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_disabled_monitor_never_tells() -> Test {
    let e = env()?;
    put(&e, 10)?;
    let (url, bodies) = serve(vec![text("ok")], None).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, false)?).await?;
    assert!(k.resources_interval().is_none());
    k.resources_tick().await;
    turn(&k, &mut rx, &sid, "r1").await?;
    assert_eq!(notes(&bodies), [0]);
    assert!(recorded(&k, &sid).await?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_turn_that_starts_while_low_is_told_once() -> Test {
    let e = env()?;
    put(&e, 900)?;
    let (url, bodies) = serve((0..3).map(|_| text("ok")).collect(), None).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, true)?).await?;
    k.resources_tick().await;
    turn(&k, &mut rx, &sid, "r1").await?;
    turn(&k, &mut rx, &sid, "r2").await?;
    let other = session(&k, &e).await?;
    turn(&k, &mut rx, &other, "r3").await?;
    assert_eq!(notes(&bodies), [1, 1, 1]);
    assert_eq!(recorded(&k, &sid).await?.len(), 1);
    assert_eq!(recorded(&k, &other).await?.len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_subagent_is_told_too() -> Test {
    let e = env()?;
    put(&e, 900)?;
    let (url, bodies) = serve(
        vec![
            tool("c1", "agent", json!({"description": "d", "prompt": "look"})),
            text("child done"),
            text("parent done"),
        ],
        None,
    )
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, true)?).await?;
    k.resources_tick().await;
    turn(&k, &mut rx, &sid, "r1").await?;
    assert_eq!(notes(&bodies), [1, 1, 1]);
    let bodies = bodies.lock().map(|b| b.clone()).unwrap_or_default();
    assert!(bodies[1].to_string().contains("look"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_low_set_is_published_live_and_clears_on_recovery() -> Test {
    let e = env()?;
    let (url, _bodies) = serve(Vec::new(), None).await?;
    let k = Kernel::open(&e.data, cfg(&e, &url, true)?)?;
    let mut rx = k.subscribe();
    put(&e, 900)?;
    k.resources_tick().await;
    let Signal::Live { data, .. } = until(&mut rx, "", kind::RESOURCES).await? else {
        return Err("durable".into());
    };
    assert_eq!(data["low"][0]["kind"], "disk");
    assert_eq!(data["low"][0]["text"], "disk low: 0.9 GiB free");
    assert_eq!(k.resources_low(), data);
    put(&e, 5000)?;
    k.resources_tick().await;
    let Signal::Live { data, .. } = until(&mut rx, "", kind::RESOURCES).await? else {
        return Err("durable".into());
    };
    assert_eq!(data["low"], json!([]));
    assert_eq!(k.resources_low()["low"], json!([]));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn the_note_survives_a_restart_in_rebuilt_history() -> Test {
    let e = env()?;
    put(&e, 900)?;
    let (url, bodies) = serve(vec![text("one"), text("two")], None).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, true)?).await?;
    k.resources_tick().await;
    turn(&k, &mut rx, &sid, "r1").await?;
    k.shutdown().await;
    drop(k);

    let k = Kernel::open(&e.data, cfg(&e, &url, false)?)?;
    assert_eq!(recorded(&k, &sid).await?.len(), 1);
    let mut rx = k.subscribe();
    turn(&k, &mut rx, &sid, "r2").await?;
    assert_eq!(notes(&bodies), [1, 1]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restart_does_not_repeat_a_note_until_the_amount_halves() -> Test {
    let e = env()?;
    put(&e, 900)?;
    let (url, bodies) = serve(vec![text("one"), text("two"), text("three")], None).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, true)?).await?;
    k.resources_tick().await;
    turn(&k, &mut rx, &sid, "r1").await?;
    k.shutdown().await;
    drop(k);

    let k = Kernel::open(&e.data, cfg(&e, &url, true)?)?;
    let mut rx = k.subscribe();
    k.resources_tick().await;
    turn(&k, &mut rx, &sid, "r2").await?;
    put(&e, 400)?;
    k.resources_tick().await;
    turn(&k, &mut rx, &sid, "r3").await?;
    assert_eq!(notes(&bodies), [1, 1, 2]);
    assert_eq!(recorded(&k, &sid).await?.len(), 2);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_volume_not_sampled_yet_is_read_at_the_first_step() -> Test {
    let e = env()?;
    put(&e, 900)?;
    let (url, bodies) = serve(vec![text("one")], None).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e, &url, true)?).await?;
    turn(&k, &mut rx, &sid, "r1").await?;
    assert_eq!(notes(&bodies), [1]);
    assert_eq!(k.resources_low()["low"][0]["kind"], "disk");
    k.shutdown().await;
    Ok(())
}
