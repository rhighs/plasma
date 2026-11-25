//! MCP edits applied to a running `plasma serve`: the server writes
//! the config, starts or stops just that server, and the next model request
//! carries the new tools. Everything runs under an isolated HOME.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_protocol::{Client, Endpoint, PermissionReply, PromptRequest, SessionCreateRequest};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const POLICY_SHELL: &str = "cat policy-input.txt";
const POLICY_CALL: &str = "policy-shell";

struct Srv {
    _child: ServerChild,
    home: PathBuf,
    client: Client,
    bodies: Arc<Mutex<Vec<String>>>,
    _tmp: tempfile::TempDir,
}

struct ServerChild(Child);

impl Drop for ServerChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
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
                let shell = request["messages"]
                    .as_array()
                    .and_then(|messages| messages.last())
                    .is_some_and(|message| {
                        message["role"] == "user"
                            && message["content"]
                                .as_str()
                                .is_some_and(|text| text.contains("POLICY_SHELL:"))
                    });
                let chunks = if shell {
                    vec![json!({"choices":[{
                        "index":0,
                        "delta":{"tool_calls":[{
                            "index":0, "id":POLICY_CALL, "type":"function",
                            "function":{
                                "name":"shell",
                                "arguments":json!({"command":POLICY_SHELL}).to_string()
                            }
                        }]},
                        "finish_reason":"tool_calls"
                    }]})]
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
    start_in(|root, _| Ok(root.join("work"))).await
}

async fn start_in(prepare: impl FnOnce(&Path, &Path) -> R<PathBuf>) -> R<Srv> {
    let tmp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(tmp.path())?;
    let home = root.join("home");
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let url = provider(Arc::clone(&bodies)).await?;
    let provider = home.join(".config/plasma/cells/fake");
    std::fs::create_dir_all(&provider)?;
    std::fs::write(
        provider.join("cell.toml"),
        format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"{url}\"\n\n[[models]]\nid = \"m\"\n"
        ),
    )?;
    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(home.join(".plasma/config.toml"), "model = \"fake/m\"\n")?;
    let work = prepare(&root, &home)?;
    std::fs::create_dir_all(&work)?;
    let child = ServerChild(
        Command::new(env!("CARGO_BIN_EXE_plasma"))
            .arg("serve")
            .current_dir(&work)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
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
    let client = Client::new(Endpoint::parse(&url)?.with_password(password))?;
    Ok(Srv {
        _child: child,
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

async fn policy_shell(s: &Srv, project: &str, expect_ask: bool) -> R<String> {
    let id = s
        .client
        .create_session(&SessionCreateRequest {
            location: Some(plasma_protocol::types::LocationRef {
                directory: s.home.join(project).display().to_string(),
            }),
            ..SessionCreateRequest::default()
        })
        .await?
        .id;
    let prompt = format!("POLICY_SHELL:{project}");
    let before = s.bodies.lock().map_err(|error| error.to_string())?.len();
    s.client
        .prompt(
            &id,
            &PromptRequest {
                text: prompt.clone(),
                files: vec![],
                id: None,
                delivery: None,
            },
        )
        .await?;

    tokio::time::timeout(Duration::from_secs(15), async {
        let mut asked = false;
        let mut next = before;
        loop {
            {
                let bodies = s.bodies.lock().map_err(|error| error.to_string())?;
                for body in &bodies[next..] {
                    let request: Value = serde_json::from_str(body)?;
                    let Some(messages) = request["messages"].as_array() else {
                        continue;
                    };
                    if !messages.iter().any(|m| {
                        m["role"] == "user"
                            && m["content"]
                                .as_str()
                                .is_some_and(|text| text.contains(&prompt))
                    }) {
                        continue;
                    }
                    if let Some(result) = messages
                        .iter()
                        .find(|m| m["role"] == "tool" && m["tool_call_id"] == POLICY_CALL)
                    {
                        assert_eq!(
                            asked, expect_ask,
                            "{project}: unexpected policy result: {result}"
                        );
                        return Ok(result["content"]
                            .as_str()
                            .ok_or("missing shell result text")?
                            .to_owned());
                    }
                }
                next = bodies.len();
            }
            if !asked {
                let requests = s.client.permissions(&id).await?;
                if let Some(request) = requests.first() {
                    assert!(
                        expect_ask,
                        "{project}: unexpected permission request: {request:?}"
                    );
                    assert_eq!(requests.len(), 1);
                    assert_eq!(request.session_id, id);
                    assert_eq!(request.action, "shell");
                    assert_eq!(request.resources, [POLICY_SHELL]);
                    s.client
                        .reply_permission(&id, &request.id, PermissionReply::Reject, None)
                        .await?;
                    asked = true;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .map_err(|_| format!("{project}: timed out waiting for shell tool result"))?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_daemon_enforces_each_projects_policy_at_tool_execution() -> R {
    let s = start_in(|_, home| {
        let mut trusted = String::new();
        for (name, action, trust) in [
            ("project-a", Some("allow"), true),
            ("project-b", Some("deny"), true),
            ("no-allow", None, true),
            ("untrusted", Some("allow"), false),
        ] {
            let project = home.join(name);
            std::fs::create_dir_all(project.join(".plasma"))?;
            let rules = action.map_or_else(String::new, |action| {
                format!("[[rule]]\ntool='shell'\npattern='{POLICY_SHELL}'\naction='{action}'\n")
            });
            std::fs::write(project.join(".plasma/config.toml"), rules)?;
            std::fs::write(
                project.join("policy-input.txt"),
                format!("SHELL_FIXTURE:{name}\n"),
            )?;
            if trust {
                trusted.push_str(&std::fs::canonicalize(&project)?.display().to_string());
                trusted.push('\n');
            }
        }
        // Trust entries are canonical project roots, not their .plasma directories.
        std::fs::write(home.join(".plasma/trusted"), trusted)?;
        Ok(home.join("project-a"))
    })
    .await?;

    let allowed = policy_shell(&s, "project-a", false).await?;
    assert!(allowed.contains("SHELL_FIXTURE:project-a"), "{allowed}");
    assert!(allowed.trim_end().ends_with("Exit code: 0"), "{allowed}");

    for (project, expect_ask, reason) in [
        ("project-b", false, "a permission rule denies"),
        ("no-allow", true, "the user refused"),
        ("untrusted", true, "the user refused"),
    ] {
        let result = policy_shell(&s, project, expect_ask).await?;
        assert_eq!(
            result,
            format!("denied: {reason} shell on {POLICY_SHELL}"),
            "{project}"
        );
        assert!(!result.contains("SHELL_FIXTURE:"), "{project}: {result}");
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
