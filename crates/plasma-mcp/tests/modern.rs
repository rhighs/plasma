use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use plasma_mcp::{CallError, ServerCfg, Servers, Transport};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

#[path = "support/logic.rs"]
mod logic;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const MODERN: &str = "2026-07-28";

fn client() -> R<reqwest::Client> {
    Ok(plasma_provider::http_client()?)
}

fn stdio(env: &Value) -> ServerCfg {
    ServerCfg {
        name: "fake".to_owned(),
        transport: Transport::Stdio {
            command: env!("CARGO_BIN_EXE_plasma-mcp-fake").to_owned(),
            args: Vec::new(),
            env: vec![("FAKE_MCP".to_owned(), env.to_string())],
            cwd: None,
        },
        tools: None,
        timeout: Duration::from_secs(20),
    }
}

async fn start(cfg: ServerCfg) -> R<Servers> {
    let s = Servers::start(vec![cfg], &client()?, std::env::temp_dir());
    s.settled(Duration::from_secs(30)).await;
    Ok(s)
}

async fn call(s: &Servers, name: &str, args: Value) -> Result<String, CallError> {
    s.call(name, args, &CancellationToken::new()).await
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) -> R {
    for _ in 0..200 {
        if ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("timed out waiting for {what}").into())
}

fn lines(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn count(log: &std::path::Path, method: &str) -> usize {
    lines(log).iter().filter(|m| m["method"] == method).count()
}

struct Logged {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
}

fn logged() -> R<Logged> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("req");
    Ok(Logged { _dir: dir, path })
}

fn env(log: &Logged, more: Value) -> Value {
    let mut e = more;
    e["reqlog"] = json!(log.path.to_string_lossy());
    e
}

#[tokio::test]
async fn a_2026_stdio_server_is_discovered_and_every_request_carries_meta() -> R {
    let log = logged()?;
    let s = start(stdio(&env(&log, json!({ "modern": true })))).await?;
    assert_eq!(s.tools().len(), 8);
    assert_eq!(s.status()[0].protocol, MODERN);
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({ "text": "hi" })).await?,
        "echo:hi"
    );
    let sent = lines(&log.path);
    let reqs: Vec<&Value> = sent.iter().filter(|m| m["method"].is_string()).collect();
    assert_eq!(reqs[0]["method"], "server/discover");
    for m in &reqs {
        let meta = &m["params"]["_meta"];
        assert_eq!(
            meta["io.modelcontextprotocol/protocolVersion"], MODERN,
            "{m}"
        );
        assert_eq!(
            meta["io.modelcontextprotocol/clientCapabilities"],
            json!({}),
            "{m}"
        );
        assert_eq!(
            meta["io.modelcontextprotocol/clientInfo"]["name"], "plasma",
            "{m}"
        );
    }
    for gone in ["initialize", "notifications/initialized", "ping"] {
        assert_eq!(count(&log.path, gone), 0, "{gone}");
    }
    Ok(())
}

#[tokio::test]
async fn a_legacy_stdio_server_falls_back_on_the_same_process() -> R {
    let log = logged()?;
    let s = start(stdio(&env(&log, json!({})))).await?;
    assert_eq!(s.tools().len(), 8);
    assert_eq!(s.status()[0].protocol, "2025-11-25");
    let sent = lines(&log.path);
    let methods: Vec<&str> = sent.iter().filter_map(|m| m["method"].as_str()).collect();
    assert_eq!(&methods[..2], ["server/discover", "initialize"]);
    assert_eq!(sent.iter().filter(|m| m["started"].is_number()).count(), 1);
    let init = sent
        .iter()
        .find(|m| m["method"] == "initialize")
        .ok_or("no initialize")?;
    assert!(init["params"].get("_meta").is_none());
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({ "text": "hi" })).await?,
        "echo:hi"
    );
    Ok(())
}

#[tokio::test]
async fn a_legacy_server_that_stays_silent_is_probed_then_initialised() -> R {
    let mut cfg = stdio(&json!({ "silent": true }));
    cfg.timeout = Duration::from_secs(2);
    let s = start(cfg).await?;
    assert_eq!(s.status()[0].protocol, "2025-11-25");
    assert_eq!(s.tools().len(), 8);
    Ok(())
}

#[tokio::test]
async fn a_dual_era_server_that_lists_only_legacy_versions_gets_initialize() -> R {
    let s = start(stdio(&json!({ "dual": true, "versions": ["2025-11-25"] }))).await?;
    assert_eq!(s.status()[0].protocol, "2025-11-25");
    assert_eq!(s.tools().len(), 8);
    Ok(())
}

#[tokio::test]
async fn a_server_with_only_unknown_versions_fails_naming_them() -> R {
    let s = start(stdio(
        &json!({ "modern": true, "versions": ["2027-01-01"] }),
    ))
    .await?;
    let st = s.status();
    assert_eq!(st[0].state, "failed");
    let why = st[0].error.clone().unwrap_or_default();
    assert!(
        why.contains("2027-01-01") && why.contains("plasma speaks"),
        "{why}"
    );
    assert!(why.contains(MODERN), "{why}");
    Ok(())
}

#[tokio::test]
async fn a_result_without_a_result_type_is_complete() -> R {
    let s = start(stdio(&json!({ "modern": true, "no_result_type": true }))).await?;
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({ "text": "x" })).await?,
        "echo:x"
    );
    Ok(())
}

#[tokio::test]
async fn an_input_required_result_is_a_clear_tool_error() -> R {
    let s = start(stdio(&json!({ "modern": true, "ask": true }))).await?;
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({ "text": "ask" })).await,
        Err(CallError::Failed(
            "server asked for elicitation and sampling input, which plasma does not support".into()
        ))
    );
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({ "text": "ok" })).await?,
        "echo:ok"
    );
    Ok(())
}

#[tokio::test]
async fn subscriptions_listen_delivers_list_changes_over_stdio() -> R {
    let log = logged()?;
    let s = start(stdio(&env(&log, json!({ "modern": true })))).await?;
    until("the listen request", || {
        count(&log.path, "subscriptions/listen") == 1
    })
    .await?;
    let sent = lines(&log.path);
    let listen = sent
        .iter()
        .find(|m| m["method"] == "subscriptions/listen")
        .ok_or("no listen")?;
    assert_eq!(
        listen["params"]["notifications"],
        json!({ "toolsListChanged": true })
    );
    call(&s, "mcp__fake__echo", json!({ "text": "shrink" })).await?;
    until("the tool list to shrink", || s.tools().len() == 2).await
}

#[tokio::test]
async fn a_dropped_listen_stream_is_reopened_and_the_tools_relisted() -> R {
    let log = logged()?;
    let s = start(stdio(&env(&log, json!({ "modern": true })))).await?;
    until("the listen request", || {
        count(&log.path, "subscriptions/listen") == 1
    })
    .await?;
    call(&s, "mcp__fake__echo", json!({ "text": "dropsub" })).await?;
    until("a second listen request", || {
        count(&log.path, "subscriptions/listen") == 2
    })
    .await?;
    until("the missed change to be listed", || s.tools().len() == 3).await
}

struct Seen {
    method: String,
    headers: HashMap<String, String>,
    body: Value,
}

struct Http {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Http {
    fn posts(&self, method: &str) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|r| r.body["method"] == method)
            .map(|r| Seen {
                method: r.method.clone(),
                headers: r.headers.clone(),
                body: r.body.clone(),
            })
            .collect()
    }

    fn all(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|r| Seen {
                method: r.method.clone(),
                headers: r.headers.clone(),
                body: r.body.clone(),
            })
            .collect()
    }
}

#[derive(Clone, Default)]
struct Mode {
    mirror: bool,
    bad_mirror: bool,
    late_mirror: bool,
    drop_listen: bool,
    token: Option<String>,
    versions: Option<Vec<String>>,
    ask: bool,
}

async fn read_req(sock: &mut TcpStream) -> Option<Seen> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        let n = sock.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.lines();
    let method = lines.next()?.split(' ').next()?.to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    while buf.len() < end + len {
        let n = sock.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = serde_json::from_slice(&buf[end..end + len]).unwrap_or(Value::Null);
    Some(Seen {
        method,
        headers,
        body,
    })
}

async fn reply(sock: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &str) {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(body);
    let _ = sock.write_all(out.as_bytes()).await;
}

fn mismatch(why: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32020, "message": why } }).to_string()
}

async fn serve(mode: Mode) -> R<Http> {
    let ln = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", ln.local_addr()?);
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let (push, _) = broadcast::channel::<String>(16);
    let sc = Arc::new(Mutex::new(logic::Scenario {
        modern: true,
        mirror: mode.mirror,
        bad_mirror: mode.bad_mirror,
        versions: mode.versions.clone(),
        ask: mode.ask,
        ..logic::Scenario::default()
    }));
    let late = Arc::new(AtomicBool::new(mode.late_mirror));
    let (log, tx) = (Arc::clone(&seen), push);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = ln.accept().await else {
                return;
            };
            let (mode, seen, sc, tx, late) = (
                mode.clone(),
                Arc::clone(&log),
                Arc::clone(&sc),
                tx.clone(),
                Arc::clone(&late),
            );
            tokio::spawn(async move {
                let Some(req) = read_req(&mut sock).await else {
                    return;
                };
                let (method, headers, body) =
                    (req.method.clone(), req.headers.clone(), req.body.clone());
                seen.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(req);
                if let Some(t) = &mode.token
                    && headers.get("authorization").map(String::as_str) != Some(t.as_str())
                {
                    return reply(&mut sock, "401 Unauthorized", &[], "no").await;
                }
                if method != "POST" {
                    return reply(&mut sock, "405 Method Not Allowed", &[], "").await;
                }
                let m = body["method"].as_str().unwrap_or("");
                let want = body["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"]
                    .as_str()
                    .unwrap_or("");
                let json = [("content-type", "application/json")];
                if headers.get("mcp-protocol-version").map(String::as_str) != Some(want)
                    || headers.get("mcp-method").map(String::as_str) != Some(m)
                    || (m == "tools/call"
                        && headers.get("mcp-name").map(String::as_str)
                            != body["params"]["name"].as_str())
                {
                    return reply(
                        &mut sock,
                        "400 Bad Request",
                        &json,
                        &mismatch("header mismatch"),
                    )
                    .await;
                }
                if m == "subscriptions/listen" {
                    let ack = json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/subscriptions/acknowledged",
                        "params": { "_meta": { "io.modelcontextprotocol/subscriptionId": body["id"] } }
                    });
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: ok\n\ndata: {ack}\n\n"
                    );
                    let mut rx = tx.subscribe();
                    let _ = sock.write_all(head.as_bytes()).await;
                    if mode.drop_listen {
                        return;
                    }
                    while let Ok(n) = rx.recv().await {
                        if sock
                            .write_all(format!("data: {n}\n\n").as_bytes())
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    return;
                }
                let args = &body["params"]["arguments"];
                if m == "tools/call" && late.swap(false, Ordering::AcqRel) {
                    sc.lock().unwrap_or_else(PoisonError::into_inner).mirror = true;
                    return reply(&mut sock, "400 Bad Request", &json, &mismatch("stale tool"))
                        .await;
                }
                let strict = sc.lock().unwrap_or_else(PoisonError::into_inner).mirror;
                if strict
                    && m == "tools/call"
                    && body["params"]["name"] == "echo"
                    && args["text"].is_string()
                    && !headers.contains_key("mcp-param-text")
                {
                    return reply(
                        &mut sock,
                        "400 Bad Request",
                        &json,
                        &mismatch("missing Mcp-Param-Text"),
                    )
                    .await;
                }
                let out = {
                    let mut g = sc.lock().unwrap_or_else(PoisonError::into_inner);
                    logic::handle(&mut g, &body)
                };
                if out.delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(out.delay_ms)).await;
                }
                let (resp, notes): (Vec<Value>, Vec<Value>) = out
                    .send
                    .into_iter()
                    .partition(|v| v.get("method").is_none());
                for n in notes {
                    let _ = tx.send(n.to_string());
                }
                let first = resp.first().cloned().unwrap_or(Value::Null);
                let status = if first["error"]["code"] == -32022 {
                    "400 Bad Request"
                } else {
                    "200 OK"
                };
                reply(&mut sock, status, &json, &first.to_string()).await;
            });
        }
    });
    Ok(Http { url, seen })
}

fn http_cfg(url: &str, token: Option<&str>) -> ServerCfg {
    ServerCfg {
        name: "web".into(),
        transport: Transport::Http {
            url: url.to_owned(),
            headers: token
                .map(|t| vec![("Authorization".to_owned(), t.to_owned())])
                .unwrap_or_default(),
        },
        tools: None,
        timeout: Duration::from_secs(20),
    }
}

#[tokio::test]
async fn a_2026_http_server_gets_the_standard_headers_and_no_session() -> R {
    let h = serve(Mode::default()).await?;
    let s = start(http_cfg(&h.url, None)).await?;
    assert_eq!(s.tools().len(), 8);
    assert_eq!(s.status()[0].protocol, MODERN);
    assert_eq!(
        call(&s, "mcp__web__echo", json!({ "text": "yo" })).await?,
        "echo:yo"
    );
    s.shutdown().await;
    let seen = h.all();
    assert!(!seen.is_empty());
    for r in &seen {
        assert_eq!(r.method, "POST", "no GET stream and no DELETE");
        assert_eq!(
            r.headers.get("mcp-protocol-version").map(String::as_str),
            Some(MODERN)
        );
        assert_eq!(
            r.headers.get("mcp-method"),
            r.body["method"].as_str().map(str::to_owned).as_ref()
        );
        assert!(!r.headers.contains_key("mcp-session-id"));
        assert!(r.headers["accept"].contains("text/event-stream"));
        assert!(
            r.body["method"]
                .as_str()
                .is_some_and(|m| !m.starts_with("notifications/"))
        );
        assert_eq!(
            r.body["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"],
            json!({})
        );
    }
    let call = h.posts("tools/call");
    assert_eq!(
        call[0].headers.get("mcp-name").map(String::as_str),
        Some("echo")
    );
    assert!(h.posts("initialize").is_empty());
    Ok(())
}

#[tokio::test]
async fn cancelling_an_http_call_closes_the_stream_and_sends_no_notification() -> R {
    let h = serve(Mode::default()).await?;
    let s = start(http_cfg(&h.url, None)).await?;
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        c.cancel();
    });
    let res = s
        .call("mcp__web__slow", json!({ "ms": 3000 }), &cancel)
        .await;
    assert_eq!(res, Err(CallError::Cancelled));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(h.posts("notifications/cancelled").is_empty());
    Ok(())
}

#[tokio::test]
async fn x_mcp_header_parameters_are_mirrored_into_headers() -> R {
    let h = serve(Mode {
        mirror: true,
        bad_mirror: true,
        ..Mode::default()
    })
    .await?;
    let s = start(http_cfg(&h.url, None)).await?;
    assert_eq!(
        s.tools().len(),
        7,
        "the tool with a number-typed header is left out"
    );
    assert!(s.tools().iter().all(|t| t.name != "mcp__web__image"));
    call(&s, "mcp__web__echo", json!({ "text": "héllo", "ms": 7 })).await?;
    call(&s, "mcp__web__echo", json!({ "text": "plain" })).await?;
    let c = h.posts("tools/call");
    assert_eq!(
        c[0].headers.get("mcp-param-text").map(String::as_str),
        Some("=?base64?aMOpbGxv?=")
    );
    assert_eq!(
        c[0].headers.get("mcp-param-ms").map(String::as_str),
        Some("7")
    );
    assert_eq!(
        c[1].headers.get("mcp-param-text").map(String::as_str),
        Some("plain")
    );
    assert!(!c[1].headers.contains_key("mcp-param-ms"));
    Ok(())
}

#[tokio::test]
async fn a_header_mismatch_relists_the_tools_and_retries_once() -> R {
    let h = serve(Mode {
        late_mirror: true,
        ..Mode::default()
    })
    .await?;
    let s = start(http_cfg(&h.url, None)).await?;
    assert_eq!(
        call(&s, "mcp__web__echo", json!({ "text": "yo" })).await?,
        "echo:yo"
    );
    let c = h.posts("tools/call");
    assert_eq!(c.len(), 2);
    assert!(!c[0].headers.contains_key("mcp-param-text"));
    assert_eq!(
        c[1].headers.get("mcp-param-text").map(String::as_str),
        Some("yo")
    );
    assert_eq!(h.posts("tools/list").len(), 2);
    Ok(())
}

#[tokio::test]
async fn http_list_changes_arrive_on_the_listen_stream() -> R {
    let h = serve(Mode::default()).await?;
    let s = start(http_cfg(&h.url, None)).await?;
    until("the listen request", || {
        !h.posts("subscriptions/listen").is_empty()
    })
    .await?;
    call(&s, "mcp__web__echo", json!({ "text": "shrink" })).await?;
    until("the tool list to shrink", || s.tools().len() == 2).await
}

#[tokio::test]
async fn a_dropped_http_listen_stream_is_reopened() -> R {
    let h = serve(Mode {
        drop_listen: true,
        ..Mode::default()
    })
    .await?;
    let s = start(http_cfg(&h.url, None)).await?;
    until("a second listen request", || {
        h.posts("subscriptions/listen").len() >= 2
    })
    .await?;
    assert_eq!(s.tools().len(), 8);
    Ok(())
}

#[tokio::test]
async fn refused_credentials_and_a_modern_error_body_do_not_fall_back_to_initialize() -> R {
    let h = serve(Mode {
        token: Some("Bearer t".into()),
        ..Mode::default()
    })
    .await?;
    let s = start(http_cfg(&h.url, Some("Bearer wrong"))).await?;
    assert!(
        s.status()[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("401"))
    );
    assert!(h.posts("initialize").is_empty());
    let h = serve(Mode {
        versions: Some(vec!["2027-01-01".into()]),
        ..Mode::default()
    })
    .await?;
    let s = start(http_cfg(&h.url, None)).await?;
    let why = s.status()[0].error.clone().unwrap_or_default();
    assert!(
        why.contains("2027-01-01") && why.contains("plasma speaks"),
        "{why}"
    );
    assert!(h.posts("initialize").is_empty());
    Ok(())
}

#[tokio::test]
async fn an_http_input_required_result_is_a_tool_error() -> R {
    let h = serve(Mode {
        ask: true,
        ..Mode::default()
    })
    .await?;
    let s = start(http_cfg(&h.url, None)).await?;
    let res = call(&s, "mcp__web__echo", json!({ "text": "ask" })).await;
    assert!(
        matches!(&res, Err(CallError::Failed(m)) if m.contains("elicitation") && m.contains("does not support")),
        "{res:?}"
    );
    Ok(())
}
