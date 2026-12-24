use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use plasma_mcp::{CallError, Servers, Transport};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[path = "support/common.rs"]
mod common;
#[path = "support/logic.rs"]
mod logic;

use common::{R, Seen, call, http_cfg, read_req, reply, start, stdio, until};

#[tokio::test]
async fn a_stdio_server_lists_its_paged_tools_as_namespaced_names() -> R {
    let s = start(vec![stdio("fake", &json!({ "page": 3 }))]).await?;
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
    assert_eq!(st[0].tool_names.len(), 8);
    assert!(st[0].transport.starts_with("stdio "), "{}", st[0].transport);
    assert!(!st[0].transport.contains("FAKE_MCP"));
    Ok(())
}

#[test]
fn transport_labels_carry_no_secrets() {
    let t = |url: &str| {
        Transport::Http {
            url: url.into(),
            headers: vec![("Authorization".into(), "Bearer sekret".into())],
            oauth: None,
        }
        .label()
    };
    assert_eq!(
        t("https://user:pw@mcp.example.com:8443/v1/mcp?key=sekret#x"),
        "mcp.example.com:8443"
    );
    let stdio = Transport::Stdio {
        command: "/usr/local/bin/server".into(),
        args: vec!["--token=sekret".into()],
        env: vec![("API_KEY".into(), "sekret".into())],
        cwd: None,
    };
    assert_eq!(stdio.label(), "stdio server");
}

#[tokio::test]
async fn results_errors_and_list_changes_come_back() -> R {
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
    assert_eq!(
        call(&s, "mcp__fake__structured", json!({})).await?,
        r#"{"n":3}"#
    );
    assert_eq!(
        call(&s, "mcp__fake__image", json!({})).await?,
        "a chart\n[image: image/png, 300 bytes]"
    );
    let (_, images) = s
        .call_with_images("mcp__fake__image", json!({}), &CancellationToken::new())
        .await?;
    assert_eq!(
        images,
        vec![json!({ "media_type": "image/png", "data": "A".repeat(400) })]
    );
    let big = call(&s, "mcp__fake__big", json!({})).await?;
    assert!(big.ends_with("\n[truncated: showing 25000 of 30000 characters]"));
    assert_eq!(big.chars().filter(|&c| c == 'y').count(), 25_000);
    call(&s, "mcp__fake__echo", json!({ "text": "shrink" })).await?;
    until("the tool list to shrink", || s.tools().len() == 2).await
}

#[tokio::test]
async fn a_slow_call_times_out_and_a_cancel_stops_it() -> R {
    let mut cfg = stdio("fake", &json!({ "start_ms": 3000 }));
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
    until("the server to reconnect", || s.status()[0].state == "ready").await?;
    assert_eq!(s.tools().len(), 8);
    Ok(())
}

#[tokio::test]
async fn a_call_to_a_reconnecting_server_waits_or_names_the_server() -> R {
    let mut late = stdio("late", &json!({ "start_ms": 3000 }));
    late.timeout = Duration::from_secs(1);
    let s = start(vec![stdio("fake", &json!({})), late]).await?;
    for name in ["mcp__late__crash", "mcp__fake__crash"] {
        let res = call(&s, name, json!({})).await;
        assert!(matches!(res, Err(CallError::Failed(_))), "{res:?}");
    }
    let cancel = CancellationToken::new();
    let stop = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel.cancel();
    };
    let (cancelled, late, fake, ()) = tokio::join!(
        s.call("mcp__fake__echo", json!({}), &cancel),
        call(&s, "mcp__late__echo", json!({})),
        call(&s, "mcp__fake__echo", json!({ "text": "back" })),
        stop,
    );
    assert_eq!(cancelled, Err(CallError::Cancelled));
    assert_eq!(
        late,
        Err(CallError::Failed("server `late` is reconnecting".into()))
    );
    assert_eq!(fake?, "echo:back");
    for name in ["mcp__ghost__echo", "mcp__fake__nope"] {
        assert_eq!(
            call(&s, name, json!({})).await,
            Err(CallError::Unknown(name.into()))
        );
    }
    assert!(s.disconnect("fake").await);
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({})).await,
        Err(CallError::Failed("server `fake` is off".into()))
    );
    Ok(())
}

#[tokio::test]
async fn a_2024_11_05_stdio_server_lists_and_calls_tools() -> R {
    let s = start(vec![stdio("old", &json!({ "version": "2024-11-05" }))]).await?;
    let st = s.status();
    assert_eq!((st[0].state, st[0].tools), ("ready", 8), "{:?}", st[0]);
    assert_eq!(st[0].protocol, "2024-11-05");
    assert_eq!(
        call(&s, "mcp__old__echo", json!({ "text": "hi" })).await?,
        "echo:hi"
    );
    Ok(())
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
async fn colliding_names_load_apart_and_unsupported_versions_fail_the_server_only() -> R {
    let s = start(vec![
        stdio("dup", &json!({ "dup": true })),
        stdio("old", &json!({ "version": "1999-01-01" })),
        stdio("fine", &json!({})),
    ])
    .await?;
    let st = s.status();
    let err = |i: usize| st[i].error.clone().unwrap_or_default();
    assert_eq!((st[0].state, st[0].tools), ("ready", 9));
    assert_eq!(st[1].state, "failed");
    assert!(err(1).contains("plasma speaks"));
    assert_eq!((st[2].state, st[2].tools), ("ready", 8));
    assert_eq!(s.tools().len(), 17);
    let renamed = s
        .tools()
        .into_iter()
        .find(|t| t.name == "mcp__dup__odd_name__2")
        .ok_or("no renamed tool")?;
    assert!(renamed.description.starts_with("[name: odd_name_] "));
    assert_eq!(call(&s, "mcp__dup__odd_name_", json!({})).await?, "odd");
    assert_eq!(call(&s, "mcp__dup__odd_name__2", json!({})).await?, "odd_");
    Ok(())
}

#[tokio::test]
async fn an_oversized_response_line_fails_only_that_call() -> R {
    let s = start(vec![stdio("fake", &json!({}))]).await?;
    let res = call(
        &s,
        "mcp__fake__big",
        json!({ "size": 32 * 1024 * 1024 + 1 }),
    )
    .await;
    let Err(CallError::Failed(why)) = res else {
        return Err(format!("expected a failure, got {res:?}").into());
    };
    assert!(why.contains("32 MiB"), "{why}");
    assert_eq!(
        call(&s, "mcp__fake__echo", json!({ "text": "still" })).await?,
        "echo:still"
    );
    assert_eq!(s.status()[0].state, "ready");
    Ok(())
}

#[path = "../../../tests/support/process.rs"]
mod process;
use process::alive;

#[tokio::test]
async fn disconnect_kills_one_server_and_its_tools_leave_and_connect_brings_them_back() -> R {
    let dir = tempfile::tempdir()?;
    let pidfile = dir.path().join("pid");
    let a = stdio("a", &json!({"child_pid_file": pidfile}));
    let s = start(vec![a, stdio("b", &json!({}))]).await?;
    assert_eq!(s.tools().len(), 16);
    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    assert!(alive(&pid));

    assert!(s.disconnect("a").await);
    until("the child of a to die", || !alive(&pid)).await?;
    assert!(s.tools().iter().all(|t| t.name.starts_with("mcp__b__")));
    let st = s.status();
    assert_eq!((st[0].state, st[0].tools), ("off", 0));
    assert_eq!(st[1].state, "ready");
    assert!(s.take_failures().is_empty());

    assert!(s.connect("a"));
    s.settled(Duration::from_secs(30)).await;
    assert_eq!(s.tools().len(), 16);
    assert!(!s.connect("nope"));
    assert!(!s.disconnect("nope").await);
    Ok(())
}

#[tokio::test]
async fn a_server_that_cannot_start_is_reported_again_after_a_reconnect() -> R {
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
    assert!(s.connect("gone"));
    s.settled(Duration::from_secs(30)).await;
    assert_eq!(s.status()[0].state, "failed");
    assert_eq!(s.take_failures().len(), 1);
    Ok(())
}

struct Http {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Http {
    fn all(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn posts(&self, method: &str) -> Vec<Seen> {
        self.all()
            .into_iter()
            .filter(|r| r.body["method"] == method)
            .collect()
    }
}

struct Reader {
    notify: mpsc::UnboundedSender<String>,
    eof: oneshot::Receiver<std::io::Result<usize>>,
}

#[derive(Clone, Default)]
struct Mode {
    call_reply: Option<Value>,
    tool_name: Option<String>,
    modern: bool,
    sse: bool,
    token: Option<String>,
    expire: Arc<AtomicBool>,
    versions: Option<Vec<String>>,
    sessionless: bool,
    empty_cursor: bool,
    readers: Option<mpsc::UnboundedSender<Reader>>,
    links: bool,
    cut: Option<&'static str>,
    held: Arc<Mutex<String>>,
}

fn mismatch(why: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32020, "message": why } }).to_string()
}

async fn handle(
    mode: &Mode,
    sc: &Mutex<logic::Scenario>,
    tx: &broadcast::Sender<String>,
    req: Seen,
    sock: &mut TcpStream,
) {
    let (headers, body) = (req.headers, req.body);
    if let Some(t) = &mode.token
        && headers.get("authorization") != Some(t)
    {
        return reply(sock, "401 Unauthorized", &[], "no").await;
    }
    match req.method.as_str() {
        "DELETE" => return reply(sock, "200 OK", &[], "").await,
        "GET" if headers.contains_key("last-event-id") => {
            let sse = [("content-type", "text/event-stream")];
            let held = mode
                .held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            return match headers["last-event-id"].as_str() {
                "1" => reply(sock, "200 OK", &sse, "id: 2\ndata: \n\n").await,
                "2" => reply(sock, "200 OK", &sse, &format!("id: 3\ndata: {held}\n\n")).await,
                _ => reply(sock, "404 Not Found", &[], "").await,
            };
        }
        "GET" => {
            let Some(readers) = &mode.readers else {
                return reply(sock, "405 Method Not Allowed", &[], "").await;
            };
            let (notify, mut rx) = mpsc::unbounded_channel::<String>();
            let (closed, eof) = oneshot::channel();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: ok\n\n";
            if sock.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            let _ = readers.send(Reader { notify, eof });
            let mut byte = [0];
            loop {
                tokio::select! {
                    read = sock.read(&mut byte) => {
                        let _ = closed.send(read);
                        return;
                    }
                    note = rx.recv() => {
                        let Some(note) = note else { return };
                        if sock.write_all(format!("data: {note}\n\n").as_bytes()).await.is_err() {
                            return;
                        }
                    }
                }
            }
        }
        _ => {}
    }
    let m = body["method"].as_str().unwrap_or("");
    let json = [("content-type", "application/json")];
    if mode.modern {
        let want = body["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
        let hdr = |k: &str| headers.get(k).map(String::as_str);
        let name = match m {
            "tools/call" => body["params"]["name"].as_str(),
            "resources/read" => body["params"]["uri"].as_str(),
            _ => None,
        };
        if hdr("mcp-protocol-version") != want
            || hdr("mcp-method") != Some(m)
            || hdr("mcp-name") != name
            || (m == "tools/call"
                && body["params"]["arguments"]["text"].is_string()
                && hdr("mcp-param-text").is_none())
        {
            return reply(sock, "400 Bad Request", &json, &mismatch("header mismatch")).await;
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
    } else if !mode.sessionless
        && m != "initialize"
        && headers.get("mcp-session-id").map(String::as_str) != Some("sess-1")
    {
        return reply(sock, "400 Bad Request", &[], "no session").await;
    } else if m == "tools/call" && mode.expire.swap(false, Ordering::SeqCst) {
        return reply(sock, "404 Not Found", &[], "gone").await;
    }
    let mut call = body.clone();
    if let Some(name) = &mode.tool_name
        && m == "tools/call"
        && body["params"]["name"] == *name
    {
        call["params"]["name"] = json!("echo");
    }
    let out = logic::handle(
        &mut sc.lock().unwrap_or_else(PoisonError::into_inner),
        &call,
    );
    if body.get("id").is_none() {
        return reply(sock, "202 Accepted", &[], "").await;
    }
    let (resp, notes): (Vec<Value>, Vec<Value>) = out
        .send
        .into_iter()
        .partition(|v| v.get("method").is_none());
    for n in notes {
        let _ = tx.send(n.to_string());
    }
    let mut first = resp.first().cloned().unwrap_or(Value::Null);
    if let Some(name) = &mode.tool_name
        && m == "tools/list"
    {
        first["result"]["tools"][0]["name"] = json!(name);
    }
    if mode.empty_cursor && m == "tools/list" {
        first["result"]["nextCursor"] = json!("");
    }
    if m == "tools/call"
        && let Some(fields) = &mode.call_reply
    {
        first = fields.clone();
        first["jsonrpc"] = json!("2.0");
        first["id"] = body["id"].clone();
    }
    if m == "tools/call"
        && let Some(cut) = mode.cut
    {
        *mode.held.lock().unwrap_or_else(PoisonError::into_inner) = first.to_string();
        return reply(
            sock,
            "200 OK",
            &[("content-type", "text/event-stream")],
            cut,
        )
        .await;
    }
    let status = if matches!(first["error"]["code"].as_i64(), Some(-32022 | -32021)) {
        "400 Bad Request"
    } else {
        "200 OK"
    };
    let mut h = vec![(
        "content-type",
        if mode.sse {
            "text/event-stream"
        } else {
            "application/json"
        },
    )];
    if !mode.modern && !mode.sessionless && m == "initialize" {
        h.push(("mcp-session-id", "sess-1"));
    }
    let b = if mode.sse {
        format!(
            "data: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{{}}}}\n\nevent: message\ndata: {first}\n\n"
        )
    } else {
        first.to_string()
    };
    reply(sock, status, &h, &b).await;
}

async fn serve(mode: Mode) -> R<Http> {
    let ln = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", ln.local_addr()?);
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let (tx, _) = broadcast::channel::<String>(16);
    let sc = Arc::new(Mutex::new(logic::Scenario {
        modern: mode.modern,
        mirror: mode.modern,
        bad_mirror: mode.modern,
        versions: mode.versions.clone(),
        links: mode.links,
        ..logic::Scenario::default()
    }));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = ln.accept().await {
            let (mode, seen, sc, tx) =
                (mode.clone(), Arc::clone(&log), Arc::clone(&sc), tx.clone());
            tokio::spawn(async move {
                let Some(req) = read_req(&mut sock).await else {
                    return;
                };
                seen.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(req.clone());
                handle(&mode, &sc, &tx, req, &mut sock).await;
            });
        }
    });
    Ok(Http { url, seen })
}

#[tokio::test]
async fn tool_name_separators_round_trip_without_changing_the_upstream_name() -> R {
    let h = serve(Mode {
        tool_name: Some("b__c".into()),
        ..Mode::default()
    })
    .await?;
    let other = serve(Mode {
        tool_name: Some("c".into()),
        ..Mode::default()
    })
    .await?;
    let cfg = |name, h: &Http| {
        plasma_mcp::parse(
            name,
            plasma_mcp::File {
                url: Some(h.url.clone()),
                ..plasma_mcp::File::default()
            },
            &|_| None,
        )
    };
    let err = cfg("a__b", &other).err().ok_or("ambiguous name accepted")?;
    assert!(err.contains("rename the server"));
    assert!(other.posts("tools/list").is_empty());
    let s = start(vec![
        cfg("a", &h)?.ok_or("server missing")?,
        cfg("a_b", &other)?.ok_or("server missing")?,
    ])
    .await?;
    let tools = s.tools();
    let t = tools
        .iter()
        .find(|t| t.name == "mcp__a__b__c")
        .ok_or("tool missing")?;
    let other_tool = tools
        .iter()
        .find(|t| t.name == "mcp__a_b__c")
        .ok_or("other tool missing")?;
    assert!(!other_tool.name.starts_with("mcp__a__"));
    assert_eq!(
        call(&s, &other_tool.name, json!({"text":"other"})).await?,
        "echo:other"
    );
    assert_eq!(other.posts("tools/call")[0].body["params"]["name"], "c");
    assert_eq!(
        call(&s, &t.name, json!({"text":"original"})).await?,
        "echo:original"
    );
    assert_eq!(h.posts("tools/call")[0].body["params"]["name"], "b__c");
    Ok(())
}

#[tokio::test]
async fn a_trailing_underscore_cannot_give_two_servers_one_tool_name() -> R {
    let plain = serve(Mode {
        tool_name: Some("_b".into()),
        ..Mode::default()
    })
    .await?;
    let trailing = serve(Mode {
        tool_name: Some("b".into()),
        ..Mode::default()
    })
    .await?;
    let cfg = |name: &str, h: &Http| {
        let mut c = http_cfg(&h.url, None);
        c.name = name.to_owned();
        c
    };
    let s = start(vec![cfg("a", &plain), cfg("a_", &trailing)]).await?;
    let st = s.status();
    assert_eq!((st[0].name.as_str(), st[0].state), ("a", "ready"));
    assert_eq!((st[1].name.as_str(), st[1].state), ("a_", "failed"));
    assert!(
        st[1]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("a trailing `_` is reserved")),
        "{:?}",
        st[1].error
    );
    assert!(trailing.all().is_empty());
    assert_eq!(s.take_failures().len(), 1);
    assert_eq!(call(&s, "mcp__a___b", json!({"text":"x"})).await?, "echo:x");
    assert_eq!(plain.posts("tools/call")[0].body["params"]["name"], "_b");
    assert!(trailing.posts("tools/call").is_empty());

    s.apply(vec![cfg("a", &plain), cfg("b_", &trailing)]).await;
    s.settled(Duration::from_secs(30)).await;
    let st = s.status();
    assert_eq!((st[0].name.as_str(), st[0].state), ("a", "ready"));
    assert_eq!((st[1].name.as_str(), st[1].state), ("b_", "failed"));
    assert!(trailing.all().is_empty());
    Ok(())
}

#[tokio::test]
async fn disconnect_closes_each_http_reader_with_and_without_a_session() -> R {
    for sessionless in [false, true] {
        let (readers, mut received) = mpsc::unbounded_channel();
        let h = serve(Mode {
            sessionless,
            readers: Some(readers),
            ..Mode::default()
        })
        .await?;
        let s = start(vec![http_cfg(&h.url, None)]).await?;
        for attempt in 0..3 {
            if attempt > 0 {
                assert!(s.connect("web"));
                s.settled(Duration::from_secs(2)).await;
            }
            let reader = tokio::time::timeout(Duration::from_secs(2), received.recv())
                .await?
                .ok_or("missing reader")?;
            assert!(s.disconnect("web").await);
            match tokio::time::timeout(Duration::from_secs(2), reader.eof).await?? {
                Ok(bytes) => assert_eq!(bytes, 0),
                Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
                Err(err) => return Err(err.into()),
            }
            assert!(reader.notify.send("late notification".into()).is_err());
            assert!(s.tools().is_empty());
        }
        s.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn streamable_http_probes_then_initialises_and_json_and_sse_both_work() -> R {
    for sse in [false, true] {
        let h = serve(Mode {
            sse,
            token: Some("Bearer t".into()),
            ..Mode::default()
        })
        .await?;
        let s = start(vec![http_cfg(&h.url, Some("Bearer t"))]).await?;
        assert_eq!(s.tools().len(), 8, "sse={sse}");
        assert_eq!(s.status()[0].protocol, "2025-11-25");
        assert_eq!(
            call(&s, "mcp__web__echo", json!({ "text": "yo" })).await?,
            "echo:yo"
        );
        s.shutdown().await;
        let seen = h.all();
        let hdr = |r: &Seen, k: &str| r.headers.get(k).cloned().unwrap_or_default();
        let post = |m: &str| seen.iter().find(|r| r.body["method"] == m);
        let first = seen.first().ok_or("no request")?;
        assert_eq!(first.body["method"], "server/discover");
        assert_eq!(hdr(first, "mcp-protocol-version"), "2026-07-28");
        let init = post("initialize").ok_or("no initialize")?;
        assert!(init.body["params"].get("_meta").is_none());
        assert!(hdr(init, "mcp-method").is_empty());
        let list = post("tools/list").ok_or("no tools/list")?;
        assert_eq!(hdr(list, "mcp-session-id"), "sess-1");
        assert_eq!(hdr(list, "mcp-protocol-version"), "2025-11-25");
        assert!(post("notifications/initialized").is_some());
        assert!(
            seen.iter().any(|r| r.method == "DELETE"),
            "the session is ended"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_expired_session_reconnects_and_retries_the_call() -> R {
    let h = serve(Mode {
        expire: Arc::new(AtomicBool::new(true)),
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    assert_eq!(
        call(&s, "mcp__web__echo", json!({ "text": "again" })).await?,
        "echo:again"
    );
    assert_eq!(h.posts("initialize").len(), 2);
    assert_eq!(h.posts("tools/call").len(), 2);
    assert_eq!(s.status()[0].state, "ready");
    Ok(())
}

#[tokio::test]
async fn a_dropped_legacy_get_stream_reconnects_and_a_refused_one_does_not() -> R {
    let (readers, mut received) = mpsc::unbounded_channel();
    let h = serve(Mode {
        readers: Some(readers),
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    let first = tokio::time::timeout(Duration::from_secs(2), received.recv())
        .await?
        .ok_or("missing reader")?;
    let lists = h.posts("tools/list").len();
    drop(first);
    let second = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await?
        .ok_or("missing second reader")?;
    until("a relist after the reconnect", || {
        h.posts("tools/list").len() > lists
    })
    .await?;
    let gets = |h: &Http| h.all().iter().filter(|r| r.method == "GET").count();
    assert_eq!(gets(&h), 2);
    drop(second);
    s.shutdown().await;

    let refused = serve(Mode::default()).await?;
    let s = start(vec![http_cfg(&refused.url, None)]).await?;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(gets(&refused), 1);
    assert_eq!(s.status()[0].state, "ready");
    Ok(())
}

fn resumes(h: &Http) -> Vec<Seen> {
    h.all()
        .into_iter()
        .filter(|r| r.headers.contains_key("last-event-id"))
        .collect()
}

#[tokio::test]
async fn a_2025_stream_closed_after_an_event_id_is_resumed_without_a_second_call() -> R {
    let h = serve(Mode {
        cut: Some("id: 1\nretry: 300\ndata: \n\nid: 7\ndata: {"),
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    let t = std::time::Instant::now();
    assert_eq!(
        call(&s, "mcp__web__echo", json!({ "text": "late" })).await?,
        "echo:late"
    );
    let took = t.elapsed();
    assert!(
        took >= Duration::from_millis(600) && took < Duration::from_secs(2),
        "{took:?}"
    );
    assert_eq!(h.posts("tools/call").len(), 1);
    let sent: Vec<(String, String)> = resumes(&h)
        .iter()
        .map(|r| {
            (
                r.headers["last-event-id"].clone(),
                r.headers["mcp-session-id"].clone(),
            )
        })
        .collect();
    let want = ["1", "2"].map(|id| (id.to_owned(), "sess-1".to_owned()));
    assert_eq!(sent, want);
    assert_eq!(s.status()[0].state, "ready");
    Ok(())
}

#[tokio::test]
async fn a_stream_that_cannot_be_resumed_fails_the_call_without_a_second_call() -> R {
    for (modern, cut, gets) in [
        (false, "retry: 10\ndata: \n\n", 0),
        (true, "id: 1\nretry: 10\ndata: \n\n", 0),
        (false, "id: 9\nretry: 10\ndata: \n\n", 1),
    ] {
        let h = serve(Mode {
            modern,
            cut: Some(cut),
            ..Mode::default()
        })
        .await?;
        let s = start(vec![http_cfg(&h.url, None)]).await?;
        assert_eq!(
            call(&s, "mcp__web__echo", json!({ "text": "x" })).await,
            Err(CallError::Failed(
                "server closed: the stream ended before the response".into()
            )),
            "{cut:?}"
        );
        assert_eq!(resumes(&h).len(), gets, "{cut:?}");
        assert_eq!(h.posts("tools/call").len(), 1, "{cut:?}");
    }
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
        &plasma_provider::http_client()?,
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

const MODERN: &str = "2026-07-28";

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

#[tokio::test]
async fn a_2026_stdio_server_is_discovered_carries_meta_and_listens_for_list_changes() -> R {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("req");
    let s = start(vec![stdio(
        "fake",
        &json!({ "modern": true, "reqlog": log.to_string_lossy() }),
    )])
    .await?;
    assert_eq!(s.tools().len(), 8);
    assert_eq!(s.status()[0].protocol, MODERN);
    until("the listen request", || {
        count(&log, "subscriptions/listen") == 1
    })
    .await?;
    let sent = lines(&log);
    let reqs: Vec<&Value> = sent.iter().filter(|m| m["method"].is_string()).collect();
    assert_eq!(reqs[0]["method"], "server/discover");
    for m in &reqs {
        let meta = &m["params"]["_meta"];
        assert!(
            meta["io.modelcontextprotocol/protocolVersion"] == MODERN
                && meta["io.modelcontextprotocol/clientCapabilities"] == json!({})
                && meta["io.modelcontextprotocol/clientInfo"]["name"] == "plasma",
            "{m}"
        );
    }
    for gone in ["initialize", "notifications/initialized", "ping"] {
        assert_eq!(count(&log, gone), 0, "{gone}");
    }
    let listen = reqs
        .iter()
        .find(|m| m["method"] == "subscriptions/listen")
        .ok_or("no listen")?;
    assert_eq!(
        listen["params"]["notifications"],
        json!({ "toolsListChanged": true })
    );
    call(&s, "mcp__fake__echo", json!({ "text": "shrink" })).await?;
    until("the tool list to shrink", || s.tools().len() == 2).await?;
    call(&s, "mcp__fake__echo", json!({ "text": "dropsub" })).await?;
    until("a second listen request", || {
        count(&log, "subscriptions/listen") == 2
    })
    .await?;
    until("the missed change to be listed", || s.tools().len() == 3).await
}

#[tokio::test]
async fn a_form_request_stops_the_tool_without_disclosing_or_replaying_it() -> R {
    let h = serve(Mode {
        modern: true,
        call_reply: Some(json!({"result": {
            "resultType": "input_required",
            "requestState": "opaque-secret",
            "inputRequests": { "private-key": { "method": "elicitation/create", "params": {
                "message": "private-prompt",
                "requestedSchema": { "type": "object", "properties": { "city": { "type": "string" } }, "required": ["city"] }
            } } }
        }})),
        ..Mode::default()
    }).await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    let Err(CallError::InputRequired(msg)) = call(&s, "mcp__web__fail", json!({})).await else {
        return Err("expected a client capability error, not a tool failure".into());
    };
    assert!(msg.contains("form elicitation") && msg.contains("no follow-up"));
    assert!(!msg.contains("private") && !msg.contains("secret"));
    let calls = h.posts("tools/call");
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"],
        json!({})
    );
    Ok(())
}

#[tokio::test]
async fn required_client_capability_error_does_not_expose_server_error_data() -> R {
    let h = serve(Mode {
        modern: true,
        call_reply: Some(
            json!({ "error": { "code": -32021, "message": "secret", "data": {
            "requiredCapabilities": { "elicitation": {}, "private-key": {} }
        } } }),
        ),
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    let Err(CallError::InputRequired(msg)) = call(&s, "mcp__web__echo", json!({})).await else {
        return Err("expected a client capability error".into());
    };
    assert!(msg.contains("elicitation"));
    assert!(!msg.contains("private") && !msg.contains("secret"));
    assert_eq!(h.posts("tools/call").len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_2026_http_server_gets_standard_and_mirrored_headers_a_listen_stream_and_no_session() -> R
{
    let h = serve(Mode {
        modern: true,
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    assert_eq!(s.status()[0].protocol, MODERN);
    assert_eq!(
        s.tools().len(),
        7,
        "the tool with a number-typed header is left out"
    );
    assert!(s.tools().iter().all(|t| t.name != "mcp__web__image"));
    assert_eq!(
        call(&s, "mcp__web__echo", json!({ "text": "héllo", "ms": 7 })).await?,
        "echo:héllo"
    );
    call(&s, "mcp__web__echo", json!({ "text": "plain" })).await?;
    until("the listen request", || {
        !h.posts("subscriptions/listen").is_empty()
    })
    .await?;
    call(&s, "mcp__web__echo", json!({ "text": "shrink" })).await?;
    until("the tool list to shrink", || s.tools().len() == 2).await?;
    s.shutdown().await;
    for r in &h.all() {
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
    }
    let c = h.posts("tools/call");
    let hdr = |i: usize, k: &str| c[i].headers.get(k).cloned();
    assert_eq!(hdr(0, "mcp-name").as_deref(), Some("echo"));
    assert_eq!(
        hdr(0, "mcp-param-text").as_deref(),
        Some("=?base64?aMOpbGxv?=")
    );
    assert_eq!(hdr(0, "mcp-param-ms").as_deref(), Some("7"));
    assert_eq!(hdr(1, "mcp-param-text").as_deref(), Some("plain"));
    assert_eq!(hdr(1, "mcp-param-ms"), None);
    assert!(h.posts("initialize").is_empty());
    Ok(())
}

#[tokio::test]
async fn refused_credentials_and_a_modern_error_body_do_not_fall_back_to_initialize() -> R {
    let h = serve(Mode {
        modern: true,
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
    assert!(h.posts("initialize").is_empty());
    let h = serve(Mode {
        modern: true,
        versions: Some(vec!["2027-01-01".into()]),
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    let why = s.status()[0].error.clone().unwrap_or_default();
    assert!(
        why.contains("2027-01-01") && why.contains("plasma speaks") && why.contains(MODERN),
        "{why}"
    );
    assert!(h.posts("initialize").is_empty());
    Ok(())
}

#[tokio::test]
async fn an_empty_next_cursor_ends_tools_list_pagination() -> R {
    let h = serve(Mode {
        empty_cursor: true,
        ..Mode::default()
    })
    .await?;
    let s = start(vec![http_cfg(&h.url, None)]).await?;
    assert_eq!(s.status()[0].state, "ready");
    assert_eq!(s.tools().len(), 8);
    assert_eq!(h.posts("tools/list").len(), 1);
    s.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn only_opted_in_servers_keep_their_capped_instructions_in_both_eras() -> R {
    let long = "rule ".repeat(500);
    for modern in [false, true] {
        let env = json!({ "modern": modern, "instructions": long });
        let on = plasma_mcp::ServerCfg {
            instructions: true,
            ..stdio("on", &env)
        };
        let s = start(vec![on, stdio("off", &env)]).await?;
        let got = s.instructions();
        assert_eq!(got.len(), 1, "modern={modern}");
        assert_eq!(got[0].0, "on");
        assert_eq!(got[0].1.chars().count(), 2000);
        assert!(got[0].1.starts_with("rule rule") && got[0].1.ends_with('…'));
        assert!(s.disconnect("on").await);
        assert!(s.instructions().is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn resource_links_are_read_and_a_failed_read_keeps_the_placeholder() -> R {
    let h = serve(Mode {
        modern: true,
        links: true,
        ..Mode::default()
    })
    .await?;
    let s = start(vec![
        stdio("old", &json!({ "links": true })),
        stdio("new", &json!({ "modern": true, "links": true })),
        http_cfg(&h.url, None),
    ])
    .await?;
    for name in ["old", "new", "web"] {
        let out = call(&s, &format!("mcp__{name}__linked"), json!({})).await?;
        assert_eq!(
            out,
            "see\nresource body\n[resource link: file:///gone.txt (gone); read failed: resource not found: file:///gone.txt (code -32002)]",
            "{name}"
        );
    }
    Ok(())
}
