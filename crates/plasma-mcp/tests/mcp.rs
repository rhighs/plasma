use std::collections::HashMap;
use std::sync::{Arc, Mutex};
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

fn client() -> R<reqwest::Client> {
    Ok(plasma_provider::http_client()?)
}

fn stdio(name: &str, env: &Value) -> ServerCfg {
    ServerCfg {
        name: name.to_owned(),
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

async fn start(cfgs: Vec<ServerCfg>) -> R<Servers> {
    let s = Servers::start(cfgs, &client()?, std::env::temp_dir());
    s.settled(Duration::from_secs(30)).await;
    Ok(s)
}

async fn call(s: &Servers, name: &str, args: Value) -> Result<String, CallError> {
    s.call(name, args, &CancellationToken::new()).await
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) -> R {
    for _ in 0..100 {
        if ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("timed out waiting for {what}").into())
}

#[tokio::test]
async fn a_stdio_server_lists_its_tools_as_namespaced_names() -> R {
    let s = start(vec![stdio("fake", &json!({}))]).await?;
    let tools = s.tools();
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names.len(), 8);
    assert!(names.contains(&"mcp__fake__echo"));
    assert!(names.contains(&"mcp__fake__odd_name_"));
    let echo = tools
        .iter()
        .find(|t| t.name == "mcp__fake__echo")
        .ok_or("no echo")?;
    assert!(echo.read_only);
    assert_eq!(echo.description.chars().count(), 400);
    assert!(echo.description.ends_with('…'));
    assert!(echo.schema.get("$schema").is_none());
    assert_eq!(echo.schema["type"], "object");
    let st = s.status();
    assert_eq!((st[0].state, st[0].tools), ("ready", 8));
    assert!(st[0].tokens > 0);
    Ok(())
}

#[tokio::test]
async fn tools_list_pagination_is_followed() -> R {
    let s = start(vec![stdio("fake", &json!({ "page": 3 }))]).await?;
    assert_eq!(s.tools().len(), 8);
    Ok(())
}

#[tokio::test]
async fn a_text_result_comes_back_and_an_error_result_fails() -> R {
    let s = start(vec![stdio("fake", &json!({}))]).await?;
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({ "text": "hi" })).await?,
        "echo:hi"
    );
    assert_eq!(
        call(&s, "mcp__fake__fail", json!({})).await,
        Err(CallError::Failed("boom".into()))
    );
    assert_eq!(
        call(&s, "mcp__fake__nope", json!({})).await,
        Err(CallError::Unknown("mcp__fake__nope".into()))
    );
    Ok(())
}

#[tokio::test]
async fn structured_content_images_and_large_results_stay_small() -> R {
    // `structured` declares an outputSchema its result does not match.
    let s = start(vec![stdio("fake", &json!({}))]).await?;
    assert_eq!(
        call(&s, "mcp__fake__structured", json!({})).await?,
        r#"{"n":3}"#
    );
    assert_eq!(
        call(&s, "mcp__fake__image", json!({})).await?,
        "a chart\n[image: image/png, 300 bytes]"
    );
    let big = call(&s, "mcp__fake__big", json!({})).await?;
    assert!(big.ends_with("\n[truncated: showing 25000 of 30000 characters]"));
    assert_eq!(big.chars().filter(|&c| c == 'y').count(), 25_000);
    Ok(())
}

#[tokio::test]
async fn a_slow_call_times_out_and_a_cancel_stops_it() -> R {
    let mut cfg = stdio("fake", &json!({}));
    cfg.timeout = Duration::from_secs(1);
    let s = start(vec![cfg]).await?;
    assert_eq!(
        call(&s, "mcp__fake__slow", json!({ "ms": 4000 })).await,
        Err(CallError::Timeout(Duration::from_secs(1)))
    );
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c.cancel();
    });
    assert_eq!(
        s.call("mcp__fake__slow", json!({ "ms": 4000 }), &cancel)
            .await,
        Err(CallError::Cancelled)
    );
    Ok(())
}

#[tokio::test]
async fn a_server_that_dies_mid_call_fails_the_call_and_the_server() -> R {
    let s = start(vec![stdio("fake", &json!({}))]).await?;
    let res = tokio::time::timeout(
        Duration::from_secs(10),
        call(&s, "mcp__fake__crash", json!({})),
    )
    .await?;
    let Err(CallError::Failed(why)) = res else {
        return Err(format!("expected a failure, got {res:?}").into());
    };
    assert!(why.contains("server closed"), "{why}");
    until("the server to read as failed", || {
        s.status()[0].state == "failed"
    })
    .await?;
    assert!(s.tools().is_empty());
    assert_eq!(s.take_failures().len(), 1);
    assert!(s.take_failures().is_empty());
    Ok(())
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[tokio::test]
async fn dropping_the_servers_kills_the_whole_process_group() -> R {
    let dir = tempfile::tempdir()?;
    let pidfile = dir.path().join("pid");
    let cfg = ServerCfg {
        name: "fake".into(),
        transport: Transport::Stdio {
            command: "sh".into(),
            args: vec![
                "-c".into(),
                format!(
                    "sleep 300 & echo $! > '{}'; exec '{}'",
                    pidfile.display(),
                    env!("CARGO_BIN_EXE_plasma-mcp-fake")
                ),
            ],
            env: Vec::new(),
            cwd: None,
        },
        tools: None,
        timeout: Duration::from_secs(20),
    };
    let s = start(vec![cfg]).await?;
    assert_eq!(s.tools().len(), 8);
    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    assert!(alive(&pid));
    drop(s);
    until("the background child to die", || !alive(&pid)).await
}

#[tokio::test]
async fn an_allowlist_keeps_only_the_named_tools() -> R {
    let mut cfg = stdio("fake", &json!({}));
    cfg.tools = Some(vec!["echo".into(), "fail".into()]);
    let s = start(vec![cfg]).await?;
    let mut names: Vec<String> = s.tools().into_iter().map(|t| t.name).collect();
    names.sort();
    assert_eq!(names, ["mcp__fake__echo", "mcp__fake__fail"]);
    Ok(())
}

#[tokio::test]
async fn colliding_names_and_unsupported_versions_fail_the_server_only() -> R {
    let s = start(vec![
        stdio("dup", &json!({ "dup": true })),
        stdio("old", &json!({ "version": "1999-01-01" })),
        stdio("fine", &json!({})),
    ])
    .await?;
    let st = s.status();
    assert_eq!(st[0].state, "failed");
    assert!(
        st[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("two tools are named"))
    );
    assert_eq!(st[1].state, "failed");
    assert!(
        st[1]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("plasma speaks"))
    );
    assert_eq!((st[2].state, st[2].tools), ("ready", 8));
    assert_eq!(s.tools().len(), 8);
    Ok(())
}

fn sleeper(name: &str, pidfile: &std::path::Path) -> ServerCfg {
    ServerCfg {
        name: name.into(),
        transport: Transport::Stdio {
            command: "sh".into(),
            args: vec![
                "-c".into(),
                format!(
                    "sleep 300 & echo $! > '{}'; exec '{}'",
                    pidfile.display(),
                    env!("CARGO_BIN_EXE_plasma-mcp-fake")
                ),
            ],
            env: Vec::new(),
            cwd: None,
        },
        tools: None,
        timeout: Duration::from_secs(20),
    }
}

#[tokio::test]
async fn disconnect_kills_one_server_and_its_tools_leave_and_connect_brings_them_back() -> R {
    let dir = tempfile::tempdir()?;
    let pidfile = dir.path().join("pid");
    let s = start(vec![sleeper("a", &pidfile), stdio("b", &json!({}))]).await?;
    assert_eq!(s.tools().len(), 16);
    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    assert!(alive(&pid));

    assert!(s.disconnect("a").await);
    until("the child of a to die", || !alive(&pid)).await?;
    assert_eq!(s.tools().len(), 8);
    assert!(s.tools().iter().all(|t| t.name.starts_with("mcp__b__")));
    let st = s.status();
    assert_eq!(st[0].state, "off");
    assert_eq!(st[0].tools, 0);
    assert_eq!(st[1].state, "ready");
    assert!(s.take_failures().is_empty());

    assert!(s.connect("a"));
    s.settled(Duration::from_secs(30)).await;
    assert_eq!(s.tools().len(), 16);
    assert_eq!(s.status()[0].state, "ready");
    assert!(s.connect("a"));
    assert!(!s.connect("nope"));
    assert!(!s.disconnect("nope").await);
    Ok(())
}

#[tokio::test]
async fn a_failed_server_reconnects_and_is_reported_again_when_it_fails_again() -> R {
    let mut cfg = stdio("gone", &json!({}));
    cfg.transport = Transport::Stdio {
        command: "/nonexistent/mcp-server".into(),
        args: Vec::new(),
        env: Vec::new(),
        cwd: None,
    };
    let s = start(vec![cfg]).await?;
    assert_eq!(s.take_failures().len(), 1);
    assert!(s.connect("gone"));
    s.settled(Duration::from_secs(30)).await;
    assert_eq!(s.status()[0].state, "failed");
    assert_eq!(s.take_failures().len(), 1);
    Ok(())
}

#[tokio::test]
async fn status_names_the_tools_and_labels_the_transport_without_secrets() -> R {
    let s = start(vec![stdio("fake", &json!({}))]).await?;
    let st = &s.status()[0];
    assert_eq!(st.tool_names.len(), 8);
    assert!(st.tool_names.iter().all(|n| n.starts_with("mcp__fake__")));
    assert!(st.transport.starts_with("stdio "), "{}", st.transport);
    assert!(!st.transport.contains("FAKE_MCP"));

    let t = |url: &str| {
        Transport::Http {
            url: url.into(),
            headers: vec![("Authorization".into(), "Bearer sekret".into())],
        }
        .label()
    };
    assert_eq!(
        t("https://user:pw@mcp.example.com:8443/v1/mcp?key=sekret#x"),
        "mcp.example.com:8443"
    );
    assert_eq!(t("http://127.0.0.1:9000/mcp"), "127.0.0.1:9000");
    let stdio = Transport::Stdio {
        command: "/usr/local/bin/server".into(),
        args: vec!["--token=sekret".into()],
        env: vec![("API_KEY".into(), "sekret".into())],
        cwd: None,
    };
    assert_eq!(stdio.label(), "stdio server");
    Ok(())
}

#[tokio::test]
async fn a_server_that_cannot_start_is_reported() -> R {
    let mut cfg = stdio("gone", &json!({}));
    cfg.transport = Transport::Stdio {
        command: "/nonexistent/mcp-server".into(),
        args: Vec::new(),
        env: Vec::new(),
        cwd: None,
    };
    let s = start(vec![cfg]).await?;
    let f = s.take_failures();
    assert_eq!(f.len(), 1);
    assert!(f[0].1.contains("cannot start"), "{}", f[0].1);
    Ok(())
}

#[tokio::test]
async fn server_requests_other_than_ping_get_method_not_found() -> R {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("log");
    let _s = start(vec![stdio(
        "fake",
        &json!({ "roots_probe": true, "log": log.to_string_lossy() }),
    )])
    .await?;
    until("the roots/list answer", || {
        std::fs::read_to_string(&log).is_ok_and(|t| t.contains("-32601") && t.contains("900"))
    })
    .await
}

#[tokio::test]
async fn list_changed_relists_the_tools() -> R {
    let s = start(vec![stdio("fake", &json!({}))]).await?;
    assert_eq!(s.tools().len(), 8);
    call(&s, "mcp__fake__echo", json!({ "text": "shrink" })).await?;
    until("the tool list to shrink", || s.tools().len() == 2).await
}

#[tokio::test]
async fn a_server_without_a_tools_capability_has_no_tools() -> R {
    let s = start(vec![stdio("fake", &json!({ "no_tools_cap": true }))]).await?;
    assert_eq!(s.status()[0].state, "ready");
    Ok(())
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

#[derive(Clone, Default)]
struct Mode {
    sse: bool,
    get_stream: bool,
    token: Option<String>,
    expire: bool,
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

async fn serve(mode: Mode) -> R<Http> {
    let ln = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", ln.local_addr()?);
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let (push, _) = broadcast::channel::<String>(16);
    let sc = Arc::new(Mutex::new(logic::Scenario::default()));
    let (log, tx) = (Arc::clone(&seen), push);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = ln.accept().await else {
                return;
            };
            let (mode, seen, sc, tx) =
                (mode.clone(), Arc::clone(&log), Arc::clone(&sc), tx.clone());
            tokio::spawn(async move {
                let Some(req) = read_req(&mut sock).await else {
                    return;
                };
                let (method, headers, body) =
                    (req.method.clone(), req.headers.clone(), req.body.clone());
                seen.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(req);
                if let Some(t) = &mode.token
                    && headers.get("authorization").map(String::as_str) != Some(t.as_str())
                {
                    return reply(&mut sock, "401 Unauthorized", &[], "no").await;
                }
                match method.as_str() {
                    "DELETE" => reply(&mut sock, "200 OK", &[], "").await,
                    "GET" if mode.get_stream => {
                        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: ok\n\n";
                        let _ = sock.write_all(head.as_bytes()).await;
                        let mut rx = tx.subscribe();
                        while let Ok(m) = rx.recv().await {
                            if sock
                                .write_all(format!("data: {m}\n\n").as_bytes())
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                    "GET" => reply(&mut sock, "405 Method Not Allowed", &[], "").await,
                    _ => {
                        let m = body["method"].as_str().unwrap_or("");
                        if m != "initialize"
                            && headers.get("mcp-session-id").map(String::as_str) != Some("sess-1")
                        {
                            return reply(&mut sock, "400 Bad Request", &[], "no session").await;
                        }
                        if mode.expire && m == "tools/call" {
                            return reply(&mut sock, "404 Not Found", &[], "gone").await;
                        }
                        let out = {
                            let mut g =
                                sc.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                            logic::handle(&mut g, &body)
                        };
                        if body.get("id").is_none() {
                            return reply(&mut sock, "202 Accepted", &[], "").await;
                        }
                        let sess: &[(&str, &str)] = if m == "initialize" {
                            &[("mcp-session-id", "sess-1")]
                        } else {
                            &[]
                        };
                        let (resp, notes): (Vec<Value>, Vec<Value>) = out
                            .send
                            .into_iter()
                            .partition(|v| v.get("method").is_none());
                        if mode.sse {
                            let mut b = String::new();
                            b.push_str("data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{}}\n\n");
                            for v in notes.iter().chain(resp.iter()) {
                                b.push_str(&format!("event: message\ndata: {v}\n\n"));
                            }
                            let mut h = vec![("content-type", "text/event-stream")];
                            h.extend_from_slice(sess);
                            reply(&mut sock, "200 OK", &h, &b).await;
                        } else {
                            for n in notes {
                                let _ = tx.send(n.to_string());
                            }
                            let first = resp.first().map(Value::to_string).unwrap_or_default();
                            let mut h = vec![("content-type", "application/json")];
                            h.extend_from_slice(sess);
                            reply(&mut sock, "200 OK", &h, &first).await;
                        }
                    }
                }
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
async fn streamable_http_json_and_sse_responses_both_work() -> R {
    for sse in [false, true] {
        let h = serve(Mode {
            sse,
            token: Some("Bearer t".into()),
            ..Mode::default()
        })
        .await?;
        let s = start(vec![http_cfg(&h.url, Some("Bearer t"))]).await?;
        assert_eq!(s.tools().len(), 8, "sse={sse}");
        assert_eq!(
            call(&s, "mcp__web__echo", json!({ "text": "yo" })).await?,
            "echo:yo"
        );
        s.shutdown().await;
        let seen = h.seen.lock().map_err(|e| e.to_string())?;
        let post = |m: &str| seen.iter().find(|r| r.body["method"] == m);
        let list = post("tools/list").ok_or("no tools/list")?;
        assert_eq!(
            list.headers.get("mcp-session-id").map(String::as_str),
            Some("sess-1")
        );
        assert_eq!(
            list.headers.get("mcp-protocol-version").map(String::as_str),
            Some("2025-11-25")
        );
        assert!(list.headers["accept"].contains("text/event-stream"));
        assert!(post("notifications/initialized").is_some());
        assert!(
            seen.iter().any(|r| r.method == "DELETE"),
            "the session is ended"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_rejected_request_and_an_expired_session_are_reported() -> R {
    let h = serve(Mode {
        token: Some("Bearer t".into()),
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, Some("Bearer wrong"))]).await?;
    assert!(
        s.status()[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("401"))
    );
    let h = serve(Mode {
        expire: true,
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    let res = call(&s, "mcp__web__echo", json!({})).await;
    assert!(
        matches!(&res, Err(CallError::Failed(m)) if m.contains("session expired")),
        "{res:?}"
    );
    Ok(())
}

#[tokio::test]
async fn http_list_changed_arrives_on_the_get_stream() -> R {
    let h = serve(Mode {
        get_stream: true,
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    assert_eq!(s.tools().len(), 8);
    until("the GET stream", || {
        h.seen
            .lock()
            .is_ok_and(|g| g.iter().any(|r| r.method == "GET"))
    })
    .await?;
    call(&s, "mcp__web__echo", json!({ "text": "shrink" })).await?;
    until("the tool list to shrink", || s.tools().len() == 2).await
}

#[tokio::test]
async fn a_legacy_http_server_is_probed_with_discover_then_initialised() -> R {
    let h = serve(Mode::default()).await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    assert_eq!(s.tools().len(), 8);
    assert_eq!(s.status()[0].protocol, "2025-11-25");
    let seen = h.seen.lock().map_err(|e| e.to_string())?;
    let first = seen.first().ok_or("no request")?;
    assert_eq!(first.body["method"], "server/discover");
    assert_eq!(
        first.headers.get("mcp-method").map(String::as_str),
        Some("server/discover")
    );
    assert_eq!(
        first
            .headers
            .get("mcp-protocol-version")
            .map(String::as_str),
        Some("2026-07-28")
    );
    let init = seen
        .iter()
        .find(|r| r.body["method"] == "initialize")
        .ok_or("no initialize")?;
    assert!(init.body["params"].get("_meta").is_none());
    assert!(!init.headers.contains_key("mcp-method"));
    Ok(())
}

#[tokio::test]
async fn apply_starts_replaces_and_stops_only_what_changed() -> R {
    let s = start(vec![stdio("a", &json!({}))]).await?;
    assert_eq!(s.tools().len(), 8);
    s.apply(vec![stdio("a", &json!({})), stdio("b", &json!({}))])
        .await;
    s.settled(Duration::from_secs(30)).await;
    let names: Vec<String> = s.status().into_iter().map(|x| x.name).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(s.tools().len(), 16);
    s.apply(vec![stdio("b", &json!({ "page": 3 }))]).await;
    s.settled(Duration::from_secs(30)).await;
    let st = s.status();
    assert_eq!(st.len(), 1);
    assert_eq!((st[0].name.as_str(), st[0].state), ("b", "ready"));
    assert!(s.tools().iter().all(|t| t.name.starts_with("mcp__b__")));
    assert!(!s.remove("nope").await);
    assert!(s.remove("b").await && s.is_empty());
    Ok(())
}

#[test]
fn a_catalog_change_is_one_short_line_and_no_change_is_none() {
    let cat = |v: &[(&str, &[&str])]| -> plasma_mcp::Catalog {
        v.iter()
            .map(|(s, t)| ((*s).to_owned(), t.iter().map(|x| (*x).to_owned()).collect()))
            .collect()
    };
    let a = cat(&[
        ("files", &["mcp__files__read"]),
        ("git", &["mcp__git__log"]),
    ]);
    assert_eq!(plasma_mcp::changes(&a, &a), None);
    let b = cat(&[
        ("files", &["mcp__files__read", "mcp__files__write"]),
        ("web", &["mcp__web__get"]),
    ]);
    assert_eq!(
        plasma_mcp::changes(&a, &b).as_deref(),
        Some(
            "MCP tools changed. files: +mcp__files__write; web connected: +mcp__web__get; git disconnected: -mcp__git__log."
        )
    );
    let many: Vec<String> = (0..11).map(|i| format!("mcp__s__t{i}")).collect();
    let big = plasma_mcp::Catalog::from([("s".to_owned(), many)]);
    let note = plasma_mcp::changes(&plasma_mcp::Catalog::new(), &big).unwrap_or_default();
    assert!(note.contains("+mcp__s__t7, +3 more."), "{note}");
}

#[tokio::test]
async fn a_slow_server_does_not_hold_the_wait_and_joins_when_ready() -> R {
    let s = Servers::start(
        vec![stdio("slow", &json!({ "start_ms": 3000 }))],
        &client()?,
        std::env::temp_dir(),
    );
    let t = std::time::Instant::now();
    s.settled(Duration::from_millis(300)).await;
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(s.catalog().is_empty());
    assert_eq!(s.status()[0].state, "connecting");
    s.settled(Duration::from_secs(30)).await;
    assert_eq!(s.catalog().get("slow").map(Vec::len), Some(8));
    Ok(())
}
