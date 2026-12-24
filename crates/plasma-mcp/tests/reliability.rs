#[cfg(unix)]
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use plasma_mcp::{CallError, ServerCfg, Servers, Transport};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

#[path = "support/common.rs"]
mod common;

use common::{R, read_req, reply, until};

#[cfg(unix)]
fn pid_alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
async fn wait_for_pid(path: &Path) -> R<String> {
    until("pidfile to be written", || {
        std::fs::read_to_string(path)
            .ok()
            .is_some_and(|s| !s.trim().is_empty())
    })
    .await?;
    Ok(std::fs::read_to_string(path)?.trim().to_owned())
}

#[cfg(unix)]
fn sh_cfg(name: &str, script: &str, timeout: Duration) -> ServerCfg {
    ServerCfg {
        name: name.to_owned(),
        transport: Transport::Stdio {
            command: "/bin/sh".into(),
            args: vec!["-c".into(), script.to_owned()],
            env: Vec::new(),
            cwd: None,
        },
        tools: None,
        timeout,
        instructions: false,
    }
}

fn http_server_cfg(name: &str, url: &str, timeout: Duration) -> ServerCfg {
    ServerCfg {
        name: name.to_owned(),
        transport: Transport::Http {
            url: url.to_owned(),
            headers: Vec::new(),
            oauth: None,
        },
        tools: None,
        timeout,
        instructions: false,
    }
}

fn json_ok(id: &Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn json_err(id: &Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

fn test_http_client() -> R<reqwest::Client> {
    Ok(plasma_tools::build_http_client(|| {
        reqwest::Client::builder().no_proxy().http1_only()
    })?)
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_server_that_never_answers_initialize_respects_connect_timeout() -> R {
    let dir = tempfile::tempdir()?;
    let silent_pid = dir.path().join("silent.pid");
    let hang_init_pid = dir.path().join("hang_init.pid");

    let silent_script = format!("echo $$ > '{}'; exec sleep 30", silent_pid.display());
    let hang_init_script = format!(
        r#"echo $$ > '{}'
while IFS= read -r req; do
    case "$req" in
        *'"method":"server/discover"'*)
            id=${{req#*'"id":'}}
            id=${{id%%,*}}
            printf '{{"jsonrpc":"2.0","id":%s,"error":{{"code":-32601,"message":"not found"}}}}\n' "$id"
            ;;
        *'"method":"initialize"'*)
            exec sleep 30
            ;;
    esac
done"#,
        hang_init_pid.display()
    );

    let limit = Duration::from_millis(200);
    let client = test_http_client()?;
    let started = Instant::now();
    let s = Servers::start(
        vec![
            sh_cfg("silent", &silent_script, limit),
            sh_cfg("hanginit", &hang_init_script, limit),
        ],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(5)).await;
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "connect timeout did not bound initialize: took {elapsed:?}"
    );
    assert!(s.tools().is_empty());
    assert!(s.catalog().is_empty());

    let st = s.status();
    for entry in &st {
        assert_eq!(entry.state, "failed", "{entry:?}");
        let err = entry.error.as_deref().unwrap_or("");
        assert!(
            err.contains("timed out after 200ms"),
            "expected clear timeout error for {}, got {err:?}",
            entry.name
        );
    }

    let pid_a = std::fs::read_to_string(&silent_pid)?.trim().to_owned();
    let pid_b = std::fs::read_to_string(&hang_init_pid)?.trim().to_owned();
    assert!(!pid_a.is_empty() && !pid_b.is_empty());
    assert!(
        !pid_alive(&pid_a),
        "silent stdio server {pid_a} leaked after connect timeout"
    );
    assert!(
        !pid_alive(&pid_b),
        "hanginit stdio server {pid_b} leaked after connect timeout"
    );
    s.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn http_server_that_never_answers_initialize_respects_connect_timeout() -> R {
    let ln = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", ln.local_addr()?);
    let srv = tokio::spawn(async move {
        let mut held: Vec<TcpStream> = Vec::new();
        while let Ok((mut sock, _)) = ln.accept().await {
            let Some(req) = read_req(&mut sock).await else {
                continue;
            };
            if req.body["method"] == "server/discover" {
                let body = json_err(&req.body["id"], -32601, "not found");
                reply(
                    &mut sock,
                    "200 OK",
                    &[("content-type", "application/json")],
                    &body,
                )
                .await;
            } else {
                held.push(sock);
            }
        }
    });

    let limit = Duration::from_millis(200);
    let client = test_http_client()?;
    let started = Instant::now();
    let s = Servers::start(
        vec![http_server_cfg("hung", &url, limit)],
        &client,
        std::env::temp_dir(),
    );
    s.settled(Duration::from_secs(5)).await;
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "HTTP initialize did not respect connect timeout: took {elapsed:?}"
    );
    let st = s.status();
    assert_eq!(st[0].state, "failed", "{st:?}");
    assert!(
        st[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("timed out after 200ms")),
        "{:?}",
        st[0].error
    );
    assert!(s.tools().is_empty());
    assert!(s.catalog().is_empty());

    s.shutdown().await;
    srv.abort();
    Ok(())
}

#[tokio::test]
async fn http_hanging_tool_call_cancels_on_timeout_and_token_without_stalling() -> R {
    let ln = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", ln.local_addr()?);
    let hang_hits = Arc::new(AtomicUsize::new(0));
    let hits = Arc::clone(&hang_hits);
    let srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = ln.accept().await {
            let hits = Arc::clone(&hits);
            tokio::spawn(async move {
                let Some(req) = read_req(&mut sock).await else {
                    return;
                };
                if req.method == "DELETE" {
                    reply(&mut sock, "200 OK", &[], "").await;
                    return;
                }
                if req.method == "GET" {
                    reply(&mut sock, "405 Method Not Allowed", &[], "").await;
                    return;
                }
                let method = req.body["method"].as_str().unwrap_or("");
                let id = &req.body["id"];
                let resp = match method {
                    "server/discover" => json_err(id, -32601, "legacy"),
                    "initialize" => json_ok(
                        id,
                        json!({
                            "protocolVersion": "2025-11-25",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "test", "version": "1" }
                        }),
                    ),
                    "notifications/initialized" | "notifications/cancelled" => {
                        reply(&mut sock, "202 Accepted", &[], "").await;
                        return;
                    }
                    "tools/list" => json_ok(
                        id,
                        json!({
                            "tools": [
                                { "name": "hang", "description": "hangs", "inputSchema": { "type": "object" } },
                                { "name": "echo", "description": "echoes", "inputSchema": { "type": "object" } }
                            ]
                        }),
                    ),
                    "tools/call" => match req.body["params"]["name"].as_str() {
                        Some("hang") => {
                            hits.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_secs(30)).await;
                            return;
                        }
                        Some("echo") => {
                            let text = req.body["params"]["arguments"]["text"]
                                .as_str()
                                .unwrap_or("");
                            json_ok(
                                id,
                                json!({ "content": [{ "type": "text", "text": format!("ok:{text}") }] }),
                            )
                        }
                        _ => json_err(id, -32602, "unknown"),
                    },
                    _ => json_err(id, -32601, "unknown"),
                };
                reply(
                    &mut sock,
                    "200 OK",
                    &[("content-type", "application/json")],
                    &resp,
                )
                .await;
            });
        }
    });

    let limit = Duration::from_millis(200);
    let client = test_http_client()?;
    let s = Servers::start(
        vec![http_server_cfg("web", &url, limit)],
        &client,
        std::env::temp_dir(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");

    let started = Instant::now();
    let res = s
        .call("mcp__web__hang", json!({}), &CancellationToken::new())
        .await;
    assert_eq!(res, Err(CallError::Timeout(limit)));
    assert_eq!(
        res.err().map(|e| e.to_string()).as_deref(),
        Some("timed out after 200ms")
    );
    assert!(started.elapsed() < Duration::from_secs(2));

    let ok = s
        .call(
            "mcp__web__echo",
            json!({ "text": "after-timeout" }),
            &CancellationToken::new(),
        )
        .await?;
    assert_eq!(ok, "ok:after-timeout");

    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        c.cancel();
    });
    let started = Instant::now();
    let res = s.call("mcp__web__hang", json!({}), &cancel).await;
    assert_eq!(res, Err(CallError::Cancelled));
    assert!(started.elapsed() < Duration::from_millis(500));

    let hits_before = hang_hits.load(Ordering::SeqCst);
    let res = s.call("mcp__web__hang", json!({}), &cancel).await;
    assert_eq!(res, Err(CallError::Cancelled));
    assert_eq!(hang_hits.load(Ordering::SeqCst), hits_before);

    let ok = s
        .call(
            "mcp__web__echo",
            json!({ "text": "after-cancel" }),
            &CancellationToken::new(),
        )
        .await?;
    assert_eq!(ok, "ok:after-cancel");

    s.shutdown().await;
    srv.abort();
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_hanging_tool_call_cancels_on_timeout_and_token_without_stalling() -> R {
    let dir = tempfile::tempdir()?;
    let script = r#"
while IFS= read -r req; do
    id=${req#*'"id":'}
    id=${id%%,*}
    case "$req" in
        *'"method":"server/discover"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"supportedVersions":["2026-07-28"]}}\n' "$id" ;;
        *'"method":"tools/list"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"hang","description":"hangs","inputSchema":{"type":"object"}},{"name":"echo","description":"echoes","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
        *'"name":"hang"'*)
            continue ;;
        *'"name":"echo"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"pong"}]}}\n' "$id" ;;
    esac
done
"#;
    let limit = Duration::from_millis(200);
    let client = test_http_client()?;
    let s = Servers::start(
        vec![sh_cfg("slow", script, limit)],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");

    let res = s
        .call("mcp__slow__hang", json!({}), &CancellationToken::new())
        .await;
    assert_eq!(res, Err(CallError::Timeout(limit)));

    assert_eq!(
        s.call("mcp__slow__echo", json!({}), &CancellationToken::new())
            .await?,
        "pong"
    );

    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        c.cancel();
    });
    assert_eq!(
        s.call("mcp__slow__hang", json!({}), &cancel).await,
        Err(CallError::Cancelled)
    );
    assert_eq!(
        s.call("mcp__slow__echo", json!({}), &CancellationToken::new())
            .await?,
        "pong"
    );

    s.shutdown().await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_server_dying_mid_session_fails_once_and_reconnects_without_replay() -> R {
    let dir = tempfile::tempdir()?;
    let starts = dir.path().join("starts");
    let script = format!(
        r#"printf x >> '{}'
while IFS= read -r req; do
    id=${{req#*'"id":'}}
    id=${{id%%,*}}
    case "$req" in
        *'"method":"server/discover"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"supportedVersions":["2026-07-28"]}}}}\n' "$id" ;;
        *'"method":"tools/list"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[{{"name":"boom","description":"exits","inputSchema":{{"type":"object"}}}}]}}}}\n' "$id" ;;
        *'"name":"boom"'*)
            echo "fatal crash reason" >&2
            exit 1 ;;
    esac
done"#,
        starts.display()
    );
    let client = test_http_client()?;
    let s = Servers::start(
        vec![sh_cfg("crasher", &script, Duration::from_secs(5))],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");
    assert_eq!(s.tools().len(), 1);
    assert_eq!(s.catalog().get("crasher").map(Vec::len), Some(1));

    let res = s
        .call("mcp__crasher__boom", json!({}), &CancellationToken::new())
        .await;
    let Err(CallError::Failed(why)) = res else {
        return Err(format!("expected Failed error, got {res:?}").into());
    };
    assert!(why.contains("server closed"), "{why}");

    let st = s.status();
    assert_eq!(st[0].state, "failed");
    assert!(
        st[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("server closed")),
        "{:?}",
        st[0].error
    );
    assert!(s.tools().is_empty());
    assert!(s.catalog().is_empty());
    assert_eq!(s.take_failures().len(), 1);
    assert!(s.take_failures().is_empty());

    until("the server to reconnect", || s.status()[0].state == "ready").await?;
    assert_eq!(s.tools().len(), 1);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(std::fs::read_to_string(&starts)?, "xx");
    assert_eq!(s.status()[0].state, "ready");

    s.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn http_server_dying_mid_session_fails_once_and_a_dead_reconnect_ends_failed() -> R {
    for modern in [false, true] {
        let ln = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/mcp", ln.local_addr()?);
        let dead = Arc::new(AtomicBool::new(false));
        let post_calls = Arc::new(AtomicUsize::new(0));
        let dead_conns = Arc::new(AtomicUsize::new(0));
        let sub_calls = Arc::new(AtomicUsize::new(0));
        let (sub_drop_tx, _) = tokio::sync::broadcast::channel::<()>(1);

        let dead_srv = Arc::clone(&dead);
        let posts_srv = Arc::clone(&post_calls);
        let conns_srv = Arc::clone(&dead_conns);
        let subs_srv = Arc::clone(&sub_calls);
        let drop_tx = sub_drop_tx.clone();
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = ln.accept().await {
                let dead = Arc::clone(&dead_srv);
                let posts = Arc::clone(&posts_srv);
                let conns = Arc::clone(&conns_srv);
                let subs = Arc::clone(&subs_srv);
                let drop_tx = drop_tx.clone();
                let mut drop_rx = drop_tx.subscribe();
                tokio::spawn(async move {
                    if dead.load(Ordering::SeqCst) {
                        conns.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                    let Some(req) = read_req(&mut sock).await else {
                        return;
                    };
                    if req.method != "POST" {
                        reply(&mut sock, "405 Method Not Allowed", &[], "").await;
                        return;
                    }
                    let method = req.body["method"].as_str().unwrap_or("");
                    let id = &req.body["id"];
                    if method == "tools/call" {
                        posts.fetch_add(1, Ordering::SeqCst);
                        dead.store(true, Ordering::SeqCst);
                        let _ = drop_tx.send(());
                        return;
                    }
                    if method == "subscriptions/listen" {
                        subs.fetch_add(1, Ordering::SeqCst);
                        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: ok\n\n";
                        if sock.write_all(head.as_bytes()).await.is_err() {
                            return;
                        }
                        let _ = drop_rx.recv().await;
                        return;
                    }
                    let resp = match method {
                        "server/discover" if modern => json_ok(
                            id,
                            json!({
                                "supportedVersions": ["2026-07-28"],
                                "capabilities": { "tools": { "listChanged": true } }
                            }),
                        ),
                        "server/discover" => json_err(id, -32601, "legacy"),
                        "initialize" => json_ok(
                            id,
                            json!({
                                "protocolVersion": "2025-11-25",
                                "capabilities": { "tools": {} },
                                "serverInfo": { "name": "http", "version": "1" }
                            }),
                        ),
                        "notifications/initialized" => {
                            reply(&mut sock, "202 Accepted", &[], "").await;
                            return;
                        }
                        "tools/list" => json_ok(
                            id,
                            json!({
                                "tools": [{ "name": "ping", "description": "ping", "inputSchema": { "type": "object" } }]
                            }),
                        ),
                        _ => json_err(id, -32601, "unknown"),
                    };
                    reply(
                        &mut sock,
                        "200 OK",
                        &[("content-type", "application/json")],
                        &resp,
                    )
                    .await;
                });
            }
        });

        let client = test_http_client()?;
        let s = Servers::start(
            vec![http_server_cfg("web", &url, Duration::from_secs(5))],
            &client,
            std::env::temp_dir(),
        );
        s.settled(Duration::from_secs(5)).await;
        assert_eq!(s.status()[0].state, "ready", "modern={modern}");
        assert_eq!(s.tools().len(), 1, "modern={modern}");
        if modern {
            until("subscriptions/listen to start", || {
                sub_calls.load(Ordering::SeqCst) == 1
            })
            .await?;
        }

        let res = s
            .call("mcp__web__ping", json!({}), &CancellationToken::new())
            .await;
        let Err(CallError::Failed(why)) = res else {
            return Err(format!("modern={modern}: expected Failed, got {res:?}").into());
        };
        assert!(why.contains("server closed"), "modern={modern}: {why}");

        let st = s.status();
        assert_eq!(st[0].state, "failed", "modern={modern}: {st:?}");
        assert!(
            st[0]
                .error
                .as_deref()
                .is_some_and(|e| e.contains("server closed")),
            "modern={modern}: {:?}",
            st[0].error
        );
        assert!(s.tools().is_empty(), "modern={modern}");
        assert!(s.catalog().is_empty(), "modern={modern}");
        assert_eq!(s.take_failures().len(), 1, "modern={modern}");
        assert!(s.take_failures().is_empty(), "modern={modern}");

        let subs_before = sub_calls.load(Ordering::SeqCst);
        until("one reconnect attempt", || {
            dead_conns.load(Ordering::SeqCst) > 0
        })
        .await?;
        until("the reconnect to fail", || s.status()[0].state == "failed").await?;
        let attempts = dead_conns.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(
            dead_conns.load(Ordering::SeqCst),
            attempts,
            "modern={modern}"
        );
        assert_eq!(post_calls.load(Ordering::SeqCst), 1, "modern={modern}");
        assert_eq!(
            sub_calls.load(Ordering::SeqCst),
            subs_before,
            "modern={modern}"
        );
        assert_eq!(s.status()[0].state, "failed", "modern={modern}");

        s.shutdown().await;
        srv.abort();
    }
    Ok(())
}

#[tokio::test]
async fn failed_http_server_exposes_zero_tools_and_reappears_after_reconnect() -> R {
    let ln = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", ln.local_addr()?);
    let healthy = Arc::new(AtomicBool::new(true));
    let healthy_srv = Arc::clone(&healthy);

    let srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = ln.accept().await {
            let healthy = Arc::clone(&healthy_srv);
            tokio::spawn(async move {
                if !healthy.load(Ordering::SeqCst) {
                    return;
                }
                let Some(req) = read_req(&mut sock).await else {
                    return;
                };
                if req.method != "POST" {
                    reply(&mut sock, "405 Method Not Allowed", &[], "").await;
                    return;
                }
                let method = req.body["method"].as_str().unwrap_or("");
                let id = &req.body["id"];
                let resp = match method {
                    "server/discover" => {
                        json_ok(id, json!({ "supportedVersions": ["2026-07-28"] }))
                    }
                    "tools/list" => json_ok(
                        id,
                        json!({
                            "tools": [{ "name": "echo", "description": "echo", "inputSchema": { "type": "object" } }]
                        }),
                    ),
                    "tools/call" => {
                        let text = req.body["params"]["arguments"]["text"]
                            .as_str()
                            .unwrap_or("");
                        json_ok(
                            id,
                            json!({ "content": [{ "type": "text", "text": format!("echo:{text}") }] }),
                        )
                    }
                    _ => json_err(id, -32601, "unknown"),
                };
                reply(
                    &mut sock,
                    "200 OK",
                    &[("content-type", "application/json")],
                    &resp,
                )
                .await;
            });
        }
    });

    let client = test_http_client()?;
    let s = Servers::start(
        vec![http_server_cfg("web", &url, Duration::from_secs(5))],
        &client,
        std::env::temp_dir(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");
    assert_eq!(s.tools().len(), 1);
    assert_eq!(
        s.catalog().get("web"),
        Some(&vec!["mcp__web__echo".to_owned()])
    );

    healthy.store(false, Ordering::SeqCst);
    let err = s
        .call(
            "mcp__web__echo",
            json!({ "text": "dead" }),
            &CancellationToken::new(),
        )
        .await;
    assert!(matches!(err, Err(CallError::Failed(_))), "{err:?}");
    assert_eq!(s.status()[0].state, "failed");
    assert!(s.tools().is_empty());
    assert!(s.catalog().is_empty());

    healthy.store(true, Ordering::SeqCst);
    assert!(s.connect("web"));
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");
    assert!(s.status()[0].error.is_none());
    assert_eq!(s.tools().len(), 1);
    assert_eq!(
        s.catalog().get("web"),
        Some(&vec!["mcp__web__echo".to_owned()])
    );
    assert_eq!(
        s.call(
            "mcp__web__echo",
            json!({ "text": "back" }),
            &CancellationToken::new(),
        )
        .await?,
        "echo:back"
    );

    s.shutdown().await;
    srv.abort();
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn failed_stdio_server_exposes_zero_tools_and_recovers_on_reconnect() -> R {
    let dir = tempfile::tempdir()?;
    let gate = dir.path().join("healthy");
    let script = format!(
        r#"if [ ! -f '{}' ]; then
    exec 1>&-
    printf '%262144s' '' >&2
    echo "not ready yet" >&2
    exit 1
fi
while IFS= read -r req; do
    id=${{req#*'"id":'}}
    id=${{id%%,*}}
    case "$req" in
        *'"method":"server/discover"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"supportedVersions":["2026-07-28"]}}}}\n' "$id" ;;
        *'"method":"tools/list"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[{{"name":"ping","description":"ping","inputSchema":{{"type":"object"}}}}]}}}}\n' "$id" ;;
        *'"method":"tools/call"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"content":[{{"type":"text","text":"ok"}}]}}}}\n' "$id" ;;
    esac
done"#,
        gate.display()
    );

    let client = test_http_client()?;
    let s = Servers::start(
        vec![sh_cfg("flaky", &script, Duration::from_secs(5))],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "failed");
    assert!(
        s.status()[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("not ready yet")),
        "{:?}",
        s.status()[0].error
    );
    assert!(s.tools().is_empty());
    assert!(s.catalog().is_empty());

    std::fs::write(&gate, "ok")?;
    assert!(s.connect("flaky"));
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");
    assert!(s.status()[0].error.is_none());
    assert_eq!(s.tools().len(), 1);
    assert_eq!(
        s.catalog().get("flaky"),
        Some(&vec!["mcp__flaky__ping".to_owned()])
    );
    assert_eq!(
        s.call("mcp__flaky__ping", json!({}), &CancellationToken::new())
            .await?,
        "ok"
    );

    s.shutdown().await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_kills_and_reaps_stdio_subprocesses_before_drop() -> R {
    let dir = tempfile::tempdir()?;
    let pidfile = dir.path().join("stdio.pid");
    let script = format!(
        r#"echo $$ > '{}'
while IFS= read -r req; do
    id=${{req#*'"id":'}}
    id=${{id%%,*}}
    case "$req" in
        *'"method":"server/discover"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"supportedVersions":["2026-07-28"]}}}}\n' "$id" ;;
        *'"method":"tools/list"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[]}}}}\n' "$id" ;;
    esac
done"#,
        pidfile.display()
    );
    let client = test_http_client()?;
    let s = Servers::start(
        vec![sh_cfg("live", &script, Duration::from_secs(5))],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");

    let pid = wait_for_pid(&pidfile).await?;
    assert!(pid_alive(&pid), "stdio server {pid} should be running");

    s.shutdown().await;
    assert!(
        !pid_alive(&pid),
        "stdio server {pid} must be dead and reaped immediately when shutdown() returns"
    );
    drop(s);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_server_ignoring_discover_falls_back_to_initialize_within_probe_cap() -> R {
    let dir = tempfile::tempdir()?;
    let script = r#"while IFS= read -r req; do
    id=${req#*'"id":'}
    id=${id%%,*}
    case "$req" in
        *'"method":"initialize"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-11-25","capabilities":{}}}\n' "$id" ;;
        *'"method":"tools/list"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[]}}\n' "$id" ;;
    esac
done"#;
    let client = test_http_client()?;
    let started = Instant::now();
    let s = Servers::start(
        vec![sh_cfg("legacy", script, Duration::from_secs(60))],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(20)).await;
    let elapsed = started.elapsed();
    assert_eq!(s.status()[0].state, "ready", "{:?}", s.status()[0]);
    assert!(
        elapsed < Duration::from_secs(7),
        "server/discover probe was not capped: took {elapsed:?}"
    );
    s.shutdown().await;
    Ok(())
}

#[cfg(unix)]
fn graceful_script(pidfile: &Path, log: &Path, after_eof: &str) -> String {
    format!(
        r#"echo $$ > '{pid}'
trap 'echo term >> "{log}"' TERM
while IFS= read -r req; do
    id=${{req#*'"id":'}}
    id=${{id%%,*}}
    case "$req" in
        *'"method":"server/discover"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"supportedVersions":["2026-07-28"]}}}}\n' "$id" ;;
        *'"method":"tools/list"'*)
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[]}}}}\n' "$id" ;;
    esac
done
echo eof >> "{log}"
{after_eof}"#,
        pid = pidfile.display(),
        log = log.display(),
    )
}

#[cfg(unix)]
async fn shutdown_log(name: &str, after_eof: &str) -> R<String> {
    let dir = tempfile::tempdir()?;
    let pidfile = dir.path().join("stdio.pid");
    let log = dir.path().join("signals.log");
    let script = graceful_script(&pidfile, &log, after_eof);
    let client = test_http_client()?;
    let s = Servers::start(
        vec![sh_cfg(name, &script, Duration::from_secs(5))],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");
    let pid = wait_for_pid(&pidfile).await?;
    assert!(pid_alive(&pid), "stdio server {pid} should be running");

    s.shutdown().await;
    assert!(
        !pid_alive(&pid),
        "stdio server {pid} must be dead and reaped when shutdown() returns"
    );
    drop(s);
    Ok(std::fs::read_to_string(&log).unwrap_or_default())
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_closes_stdin_then_terms_then_kills_a_stubborn_stdio_server() -> R {
    let log = shutdown_log("stubborn", "while :; do sleep 0.05; done").await?;
    assert_eq!(log, "eof\nterm\n");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_does_not_term_a_stdio_server_that_exits_on_eof() -> R {
    let log = shutdown_log("polite", "exit 0").await?;
    assert_eq!(log, "eof\n");
    Ok(())
}

#[tokio::test]
async fn shutdown_does_not_stall_on_hanging_http_delete() -> R {
    let ln = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", ln.local_addr()?);
    let srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = ln.accept().await {
            tokio::spawn(async move {
                let Some(req) = read_req(&mut sock).await else {
                    return;
                };
                if req.method == "DELETE" {
                    std::future::pending::<()>().await;
                }
                if req.method == "GET" {
                    reply(&mut sock, "405 Method Not Allowed", &[], "").await;
                    return;
                }
                let method = req.body["method"].as_str().unwrap_or("");
                let id = &req.body["id"];
                let resp = match method {
                    "server/discover" => json_err(id, -32601, "legacy"),
                    "initialize" => json_ok(
                        id,
                        json!({
                            "protocolVersion": "2025-11-25",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "hang-delete", "version": "1" }
                        }),
                    ),
                    "notifications/initialized" => {
                        reply(&mut sock, "202 Accepted", &[], "").await;
                        return;
                    }
                    "tools/list" => json_ok(id, json!({ "tools": [] })),
                    _ => json_err(id, -32601, "unknown"),
                };
                let body = resp.to_string();
                reply(
                    &mut sock,
                    "200 OK",
                    &[
                        ("Content-Type", "application/json"),
                        ("MCP-Session-Id", "sess-hang"),
                    ],
                    &body,
                )
                .await;
            });
        }
    });

    let dir = tempfile::tempdir()?;
    let client = test_http_client()?;
    let s = Servers::start(
        vec![http_server_cfg("slow", &url, Duration::from_secs(5))],
        &client,
        dir.path().to_path_buf(),
    );
    s.settled(Duration::from_secs(5)).await;
    assert_eq!(s.status()[0].state, "ready");

    let started = Instant::now();
    s.shutdown().await;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "shutdown stalled on hanging DELETE for {elapsed:?}"
    );
    srv.abort();
    Ok(())
}
