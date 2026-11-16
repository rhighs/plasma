//! MCP edits applied to a running `plasma serve`: the server writes
//! the config, starts or stops just that server, and the next model request
//! carries the new tools. Everything runs under an isolated HOME.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_protocol::{Client, Endpoint, PromptRequest, SessionCreateRequest};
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
                let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let read = request["messages"].to_string().contains("POLICY_READ")
                    && request["messages"].as_array().is_some_and(|messages| {
                        messages
                            .last()
                            .is_some_and(|message| message["role"] == "user")
                    });
                let chunks = if read {
                    vec![
                        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"policy-read","type":"function","function":{"name":"read","arguments":"{\"path\":\"private.txt\"}"}}]},"finish_reason":"tool_calls"}]}),
                    ]
                } else {
                    vec![
                        json!({"choices":[{"index":0,"delta":{"content":"ok"}}]}),
                        json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
                        json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}}),
                    ]
                };
                for c in chunks {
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
    let reg = home.join(".local/share/plasma/server.toml");
    let mut found = None;
    for _ in 0..200 {
        if let Ok(t) = std::fs::read_to_string(&reg)
            && let Ok(v) = toml::from_str::<Value>(&t)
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
                id: None,
                delivery: None,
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
async fn shared_daemon_enforces_each_projects_policy_at_tool_execution() -> R {
    let s = start().await?;
    let root = s.home.parent().ok_or("missing root")?;
    let project_a = root.join("project-a");
    let project_b = root.join("project-b");
    for project in [&project_a, &project_b] {
        std::fs::create_dir_all(project.join(".plasma"))?;
    }
    std::fs::write(
        project_a.join(".plasma/config.toml"),
        "[[rule]]\ntool='read'\npattern='private.txt'\naction='allow'\n",
    )?;
    std::fs::write(
        project_b.join(".plasma/config.toml"),
        "[[rule]]\ntool='read'\npattern='private.txt'\naction='deny'\n",
    )?;
    std::fs::write(project_a.join("private.txt"), "PUBLIC_A")?;
    std::fs::write(project_b.join("private.txt"), "PRIVATE_B_SENTINEL")?;
    let trusted = project_a
        .join(".plasma")
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    std::fs::write(
        s.home.join(".plasma/trusted.toml"),
        format!("trusted = [\"{trusted}\"]\n"),
    )?;
    for (project, expected) in [(&project_a, "PUBLIC_A"), (&project_b, "denied:")] {
        let id = s
            .client
            .create_session(&SessionCreateRequest {
                location: Some(plasma_protocol::types::LocationRef {
                    directory: project.display().to_string(),
                }),
                ..SessionCreateRequest::default()
            })
            .await?
            .id;
        let before = s.bodies.lock().map_err(|error| error.to_string())?.len();
        s.client
            .prompt(
                &id,
                &PromptRequest {
                    text: "POLICY_READ".into(),
                    files: vec![],
                    id: None,
                    delivery: None,
                },
            )
            .await?;
        until("tool result in followup", || async {
            s.bodies
                .lock()
                .is_ok_and(|bodies| bodies.len() >= before + 2)
        })
        .await?;
        let bodies = s.bodies.lock().map_err(|error| error.to_string())?;
        assert!(
            bodies[before + 1].contains(expected),
            "{}",
            bodies[before + 1]
        );
        assert!(!bodies[before + 1].contains("PRIVATE_B_SENTINEL"));
    }
    Ok(())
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
