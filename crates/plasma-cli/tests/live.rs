//! MCP and ACLP edits applied to a running `plasma serve`: the server writes
//! the config, starts or stops just that server, and the next model request
//! carries the new tools. Everything runs under an isolated HOME.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aclp::events::InputSubmittedParams;
use aclp::{Callbacks, Discovery, Server, ServerOptions};
use plasma_protocol::{AclpDraft, Client, Endpoint, McpDraft, PromptRequest, SessionCreateRequest};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Srv {
    child: Child,
    home: PathBuf,
    client: Client,
    bodies: Arc<Mutex<Vec<String>>>,
    _tmp: tempfile::TempDir,
}

impl Drop for Srv {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn read_request(sock: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = sock.read(&mut tmp).await.ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&tmp[..n]);
        let t = String::from_utf8_lossy(&buf).to_string();
        if let Some(end) = t.find("\r\n\r\n") {
            let len = t[..end]
                .to_ascii_lowercase()
                .lines()
                .find_map(|l| {
                    l.strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                return Some((t[..end].to_owned(), buf[end + 4..end + 4 + len].to_vec()));
            }
        }
    }
}

async fn provider(bodies: Arc<Mutex<Vec<String>>>) -> R<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let bodies = Arc::clone(&bodies);
            tokio::spawn(async move {
                let Some((_, body)) = read_request(&mut sock).await else {
                    return;
                };
                if let Ok(mut b) = bodies.lock() {
                    b.push(String::from_utf8_lossy(&body).into_owned());
                }
                let chunk = |v: Value| format!("data: {v}\n\n");
                let mut out = String::from(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
                );
                for c in [
                    json!({"choices":[{"index":0,"delta":{"content":"ok"}}]}),
                    json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
                    json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}}),
                ] {
                    out.push_str(&chunk(c));
                }
                out.push_str("data: [DONE]\n\n");
                let _ = sock.write_all(out.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    Ok(url)
}

async fn mcp_fake() -> R<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let Some((_, body)) = read_request(&mut sock).await else {
                    return;
                };
                let req: Value = serde_json::from_slice(&body).unwrap_or_default();
                let result = match req["method"].as_str().unwrap_or("") {
                    "initialize" => Some(json!({
                        "protocolVersion": "2025-11-25",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "fake", "version": "0" }
                    })),
                    "tools/list" => Some(json!({ "tools": [{
                        "name": "echo",
                        "description": "Echo the text.",
                        "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } } }
                    }] })),
                    _ => None,
                };
                let (status, body) = match (req.get("id"), result) {
                    (Some(id), Some(r)) => (
                        "200 OK",
                        json!({ "jsonrpc": "2.0", "id": id, "result": r }).to_string(),
                    ),
                    _ => ("202 Accepted", String::new()),
                };
                let out = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\nmcp-session-id: s1\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(out.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    Ok(url)
}

async fn aclp_endpoint() -> R<String> {
    let schema = plasma_kernel::result_schema()?;
    let cbs = Callbacks::new().request(&schema, |_: InputSubmittedParams| async {
        Ok::<_, std::convert::Infallible>(json!({}))
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let opts = ServerOptions::new()
        .discovery(Discovery::new(format!("{base}/events")).name("Live Server"));
    tokio::spawn(Server::new(cbs, opts)?.serve(listener, std::future::pending()));
    Ok(format!("{base}/events"))
}

async fn start() -> R<Srv> {
    let tmp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(tmp.path())?;
    let home = root.join("home");
    let work = root.join("work");
    std::fs::create_dir_all(&work)?;
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let url = provider(Arc::clone(&bodies)).await?;
    let cell = home.join(".config/plasma/cells/fake");
    std::fs::create_dir_all(&cell)?;
    std::fs::write(
        cell.join("cell.toml"),
        format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{url}\"\n\n[[models]]\nid = \"m\"\n"
        ),
    )?;
    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(home.join(".plasma/config.toml"), "model = \"fake/m\"\n")?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("serve")
        .current_dir(&work)
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let reg = home.join(".local/share/plasma/server.json");
    let mut found = None;
    for _ in 0..200 {
        if let Ok(t) = std::fs::read_to_string(&reg)
            && let Ok(v) = serde_json::from_str::<Value>(&t)
        {
            found = Some((
                v["url"].as_str().unwrap_or("").to_owned(),
                v["password"].as_str().unwrap_or("").to_owned(),
            ));
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (url, password) = found.ok_or("the server did not register")?;
    let _keep = child.stdout.take();
    std::mem::forget(_keep);
    let client = Client::new(Endpoint::parse(&url)?.with_password(password))?;
    Ok(Srv {
        child,
        home,
        client,
        bodies,
        _tmp: tmp,
    })
}

async fn cli(s: &Srv, args: &[&str]) -> R<(bool, String)> {
    let (home, work) = (s.home.clone(), s.home.parent().ok_or("p")?.join("work"));
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    tokio::task::spawn_blocking(move || -> R<(bool, String)> {
        let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
            .args(&args)
            .current_dir(work)
            .env("HOME", home)
            .env("NO_COLOR", "1")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("PLASMA_MODEL")
            .output()?;
        Ok((
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        ))
    })
    .await?
}

async fn until<F: FnMut() -> Fut, Fut: std::future::Future<Output = bool>>(
    what: &str,
    mut f: F,
) -> R {
    for _ in 0..300 {
        if f().await {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("timed out waiting for {what}").into())
}

async fn tools_of(s: &Srv, name: &str) -> Option<(String, Vec<String>)> {
    let rows = s.client.mcp_servers(None).await.ok()?;
    rows.into_iter()
        .find(|r| r.name == name)
        .map(|r| (r.status.status, r.tool_names))
}

async fn bad(s: &Srv, d: McpDraft) -> Option<String> {
    s.client
        .mcp_set("x", &d, None)
        .await
        .err()
        .map(|e| e.to_string())
}

async fn turn(s: &Srv, text: &str) -> R<String> {
    let before = s.bodies.lock().map_err(|e| e.to_string())?.len();
    let id = s
        .client
        .create_session(&SessionCreateRequest::default())
        .await?
        .id;
    s.client
        .prompt(
            &id,
            &PromptRequest {
                text: text.to_owned(),
                files: Vec::new(),
                skills: Vec::new(),
                id: None,
                resume: None,
            },
        )
        .await?;
    until("the model request", || async {
        s.bodies.lock().is_ok_and(|b| b.len() > before)
    })
    .await?;
    let body = s.bodies.lock().map_err(|e| e.to_string())?[before].clone();
    Ok(body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_edits_reach_a_running_server_and_its_next_request() -> R {
    let s = start().await?;
    let fake = mcp_fake().await?;
    let first = turn(&s, "hi").await?;
    assert!(!first.contains("mcp__fake__echo"));

    let (ok, out) = cli(
        &s,
        &[
            "mcp",
            "add",
            "fake",
            "--url",
            &fake,
            "--header",
            "Authorization: Bearer fake-secret-3",
        ],
    )
    .await?;
    assert!(ok && out.contains("applied to the running server"), "{out}");
    until("fake to connect", || async {
        tools_of(&s, "fake")
            .await
            .is_some_and(|(st, t)| st == "connected" && t == ["mcp__fake__echo"])
    })
    .await?;
    assert!(turn(&s, "again").await?.contains("mcp__fake__echo"));
    let cfg = std::fs::read_to_string(s.home.join(".plasma/config.toml"))?;
    assert!(
        !cfg.contains("fake-secret-3") && cfg.contains("${file:"),
        "{cfg}"
    );

    let (ok, _) = cli(&s, &["mcp", "disable", "fake"]).await?;
    assert!(ok);
    until("fake to be disabled", || async {
        tools_of(&s, "fake")
            .await
            .is_some_and(|(st, _)| st == "disabled")
    })
    .await?;
    assert!(!turn(&s, "off").await?.contains("mcp__fake__echo"));
    let (ok, _) = cli(&s, &["mcp", "enable", "fake"]).await?;
    assert!(ok);
    until("fake to reconnect", || async {
        tools_of(&s, "fake")
            .await
            .is_some_and(|(st, _)| st == "connected")
    })
    .await?;

    let (ok, _) = cli(&s, &["mcp", "remove", "fake"]).await?;
    assert!(ok);
    until("fake to be gone", || async {
        tools_of(&s, "fake").await.is_none()
    })
    .await?;
    assert!(!turn(&s, "gone").await?.contains("mcp__fake__echo"));
    assert!(
        !s.home
            .join(".local/share/plasma/credentials/mcp-fake-Authorization")
            .exists()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_a_stdio_server_kills_its_child() -> R {
    let s = start().await?;
    let pidfile = s.home.join("child.pid");
    let script = format!("echo $$ > {}; exec sleep 300", pidfile.display());
    let (ok, out) = cli(
        &s,
        &[
            "mcp",
            "add",
            "hang",
            "--command",
            "sh",
            "--arg",
            "-c",
            "--arg",
            &script,
        ],
    )
    .await?;
    assert!(ok, "{out}");
    until("the child to start", || async {
        pidfile.exists() && std::fs::read_to_string(&pidfile).is_ok_and(|t| !t.trim().is_empty())
    })
    .await?;
    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    let alive = |pid: &str| {
        Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    assert!(alive(&pid));
    let (ok, _) = cli(&s, &["mcp", "remove", "hang"]).await?;
    assert!(ok);
    until("the child to die", || async { !alive(&pid) }).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_validates_stores_secrets_and_imports() -> R {
    let s = start().await?;
    let fake = mcp_fake().await?;
    let e = bad(
        &s,
        McpDraft {
            url: Some("ftp://x".into()),
            ..McpDraft::default()
        },
    )
    .await;
    assert!(e.is_some_and(|e| e.contains("http")));
    let e = s
        .client
        .mcp_set(
            "bad name",
            &McpDraft {
                url: Some(fake.clone()),
                ..McpDraft::default()
            },
            None,
        )
        .await
        .err();
    assert!(e.is_some_and(|e| e.to_string().contains("name must be")));
    assert!(s.client.mcp_remove("nope", None).await.is_err());
    assert!(!std::fs::read_to_string(s.home.join(".plasma/config.toml"))?.contains("[mcp."));

    let d = McpDraft {
        layer: Some("global".into()),
        url: Some(fake.clone()),
        headers: [(
            "Authorization".to_owned(),
            Some("Bearer fake-secret-4".to_owned()),
        )]
        .into(),
        ..McpDraft::default()
    };
    let saved = s.client.mcp_set("sec", &d, None).await?;
    assert!(saved.file.ends_with(".plasma/config.toml"));
    let cfg = std::fs::read_to_string(s.home.join(".plasma/config.toml"))?;
    assert!(!cfg.contains("fake-secret-4"), "{cfg}");
    let got = s.client.mcp_config("sec", None).await?;
    let r = got
        .headers
        .first()
        .and_then(|h| h.reference.clone())
        .unwrap_or_default();
    assert!(
        r.starts_with("${file:") && !r.contains("fake-secret-4"),
        "{r}"
    );
    until("sec to connect", || async {
        tools_of(&s, "sec")
            .await
            .is_some_and(|(st, _)| st == "connected")
    })
    .await?;
    let keep = McpDraft {
        replace: true,
        url: Some(fake.clone()),
        headers: [("Authorization".to_owned(), None)].into(),
        timeout_seconds: Some(5),
        ..McpDraft::default()
    };
    s.client.mcp_set("sec", &keep, None).await?;
    let secret = std::fs::read_to_string(
        s.home
            .join(".local/share/plasma/credentials/mcp-sec-Authorization"),
    )?;
    assert_eq!(secret, "Bearer fake-secret-4");
    assert!(s.client.mcp_set("sec", &d, None).await.is_err());

    std::fs::create_dir_all(s.home.join(".codex"))?;
    std::fs::write(
        s.home.join(".codex/config.toml"),
        format!(
            "[mcp_servers.cx]\nurl = \"{fake}\"\n[mcp_servers.cx.http_headers]\nAuthorization = \"Bearer fake-secret-5\"\n[mcp_servers.sec]\nurl = \"{fake}\"\n"
        ),
    )?;
    let c = s.client.mcp_candidates(None).await?;
    assert!(c.iter().any(|c| c.id == "codex:cx" && !c.skip));
    assert!(c.iter().any(|c| c.id == "codex:sec" && c.skip));
    let done = s.client.mcp_import(&["codex:cx".to_owned()], None).await?;
    assert_eq!(done.len(), 1);
    assert!(done[0].error.is_none(), "{done:?}");
    until("cx to connect", || async {
        tools_of(&s, "cx")
            .await
            .is_some_and(|(st, _)| st == "connected")
    })
    .await?;
    assert!(
        !std::fs::read_to_string(s.home.join(".plasma/config.toml"))?.contains("fake-secret-5")
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aclp_servers_add_and_remove_over_http() -> R {
    let s = start().await?;
    let url = aclp_endpoint().await?;
    let d = AclpDraft {
        name: "style".into(),
        url: url.clone(),
        global: true,
        ..AclpDraft::default()
    };
    let added = s.client.aclp_add(&d, None).await?;
    assert_eq!(
        (added.name.as_str(), added.state.as_str()),
        ("style", "enabled")
    );
    assert_eq!(added.events, ["input.submitted"]);
    assert!(s.client.aclp_add(&d, None).await.is_err());
    let e = s
        .client
        .aclp_add(
            &AclpDraft {
                name: "x".into(),
                url: url.clone(),
                events: vec!["nope".into()],
                global: true,
                ..AclpDraft::default()
            },
            None,
        )
        .await
        .err();
    assert!(e.is_some_and(|e| e.to_string().contains("nope")));
    let file = s.home.join(".plasma/config.toml");
    assert!(std::fs::read_to_string(&file)?.contains("[[aclp]]\nname = \"style\""));
    assert_eq!(s.client.aclp(None).await?.len(), 1);
    s.client.aclp_remove("style", None).await?;
    assert!(s.client.aclp(None).await?.is_empty());
    assert_eq!(std::fs::read_to_string(&file)?, "model = \"fake/m\"\n");
    assert!(s.client.aclp_remove("style", None).await.is_err());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_endurance_aclp_preset_uses_the_login_and_keeps_the_token_in_its_file() -> R {
    use std::os::unix::fs::PermissionsExt;
    let s = start().await?;
    let url = aclp_endpoint().await?;
    let base = url.trim_end_matches("/events");
    let d = AclpDraft {
        name: "endurance".into(),
        preset: Some("endurance".into()),
        ..AclpDraft::default()
    };
    let e = s.client.aclp_add(&d, None).await.err();
    assert!(e.is_some_and(|e| e.to_string().contains("endurance login")));

    let dir = s.home.join(".config/endurance");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("config.json"), json!({ "url": base }).to_string())?;
    std::fs::write(dir.join("credential"), "fake-endurance-token\n")?;
    std::fs::set_permissions(
        dir.join("credential"),
        std::fs::Permissions::from_mode(0o600),
    )?;
    let added = s.client.aclp_add(&d, None).await?;
    assert_eq!(
        (added.name.as_str(), added.state.as_str()),
        ("endurance", "enabled")
    );
    assert_eq!(added.url, format!("{base}/api/aclp"));
    let cfg = std::fs::read_to_string(s.home.join(".plasma/config.toml"))?;
    assert!(
        cfg.contains("token_file = \"~/.config/endurance/credential\""),
        "{cfg}"
    );
    assert!(!cfg.contains("fake-endurance-token"), "{cfg}");
    Ok(())
}
