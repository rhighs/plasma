use std::path::{Path, PathBuf};
use std::process::Command;

use aclp::events::InputSubmittedParams;
use aclp::{Callbacks, Discovery, Server, ServerOptions};
use tokio::net::TcpListener;

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Out {
    ok: bool,
    text: String,
}

fn plasma(home: &Path, cwd: &Path, args: &[&str]) -> R<Out> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .output()?;
    Ok(Out {
        ok: out.status.success(),
        text: format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    })
}

async fn run(home: PathBuf, cwd: PathBuf, args: Vec<String>) -> R<Out> {
    tokio::task::spawn_blocking(move || {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        plasma(&home, &cwd, &a)
    })
    .await?
}

async fn endpoint() -> R<String> {
    let schema = plasma_kernel::result_schema()?;
    let cbs = Callbacks::new().request(&schema, |_: InputSubmittedParams| async {
        Ok::<_, std::convert::Infallible>(serde_json::json!({}))
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let opts = ServerOptions::new()
        .discovery(Discovery::new(format!("{base}/events")).name("Style Server"));
    tokio::spawn(Server::new(cbs, opts)?.serve(listener, std::future::pending()));
    Ok(format!("{base}/events"))
}

async fn serve(home: &Path, repo: &Path) -> R<(tokio::process::Child, plasma_protocol::Client)> {
    let mut child = spawn_serve(home, repo, false)?;
    let client = serve_client(&mut child).await?;
    Ok((child, client))
}

fn spawn_serve(home: &Path, repo: &Path, isolated: bool) -> R<tokio::process::Child> {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_plasma"));
    if isolated {
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("NO_PROXY", "*");
    }
    Ok(command
        .args(["serve", "--port", "0"])
        .current_dir(repo)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?)
}

async fn serve_client(child: &mut tokio::process::Child) -> R<plasma_protocol::Client> {
    use tokio::io::AsyncBufReadExt;

    let stdout = child.stdout.take().ok_or("missing server stdout")?;
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let line = tokio::time::timeout(std::time::Duration::from_secs(10), lines.next_line())
        .await??
        .ok_or("server exited before startup")?;
    let info: serde_json::Value = serde_json::from_str(&line)?;
    let path = info["registration"]
        .as_str()
        .ok_or("missing registration")?;
    let registration = plasma_protocol::Registration::read(Path::new(path))?;
    Ok(plasma_protocol::Client::new(registration.endpoint(false)?)?)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remove_only_unregisters_trusted_enabled_entries() -> R {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    use tokio::io::AsyncReadExt;

    for via_api in [false, true] {
        for trusted in [false, true] {
            for enabled in [false, true] {
                for file_token in [false, true] {
                    let home = tempfile::tempdir()?;
                    let repo = home.path().join("repo");
                    std::fs::create_dir_all(&repo)?;
                    let layer = if trusted {
                        home.path().join(".plasma")
                    } else {
                        repo.join(".plasma")
                    };
                    std::fs::create_dir_all(&layer)?;
                    let file = layer.join("config.toml");
                    let original = "# keep\nmodel = 'a/b'\n";
                    std::fs::write(&file, original)?;
                    let listener = TcpListener::bind("127.0.0.1:0").await?;
                    let mut entry = plasma_kernel::bindings::Entry::new(
                        "guard",
                        &format!("http://{}/events", listener.local_addr()?),
                        &["input.submitted".into()],
                        plasma_kernel::Delivery::Request,
                    );
                    entry.enabled = enabled;
                    entry.deadline_ms = 100;
                    let secret = if file_token {
                        let token = home.path().join("token");
                        std::fs::write(&token, "fake-secret")?;
                        std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600))?;
                        entry.token_file = Some(token.display().to_string());
                        "fake-secret".to_owned()
                    } else {
                        entry.token_env = Some("HOME".into());
                        home.path().display().to_string()
                    };
                    plasma_kernel::bindings::append(&file, &entry)?;
                    plasma_kernel::bindings::set_enabled(&file, "guard", enabled)?;
                    if via_api {
                        let (mut server, client) = serve(home.path(), &repo).await?;
                        client.aclp_remove("guard", None).await?;
                        server.kill().await?;
                        server.wait().await?;
                    } else {
                        let out = run(
                            home.path().into(),
                            repo,
                            vec!["aclp".into(), "remove".into(), "guard".into()],
                        )
                        .await?;
                        assert!(out.ok, "{}", out.text);
                    }
                    assert_eq!(std::fs::read_to_string(&file)?, original);
                    let connection =
                        tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
                    if trusted && enabled {
                        let (mut socket, _) = connection??;
                        let mut request = String::new();
                        tokio::time::timeout(
                            Duration::from_secs(1),
                            socket.read_to_string(&mut request),
                        )
                        .await??;
                        assert!(request.contains("unregistered"), "{request}");
                        assert!(request.contains(&format!("Bearer {secret}")), "{request}");
                    } else {
                        assert!(
                            connection.is_err(),
                            "untrusted or disabled entry sent credentials: api={via_api}, trusted={trusted}, enabled={enabled}, file_token={file_token}"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn untrusted_same_names_stay_visible_without_suppressing_globals_on_reload() -> R {
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    let global = home.path().join(".plasma");
    let project = repo.join(".plasma");
    std::fs::create_dir_all(&global)?;
    std::fs::create_dir_all(&project)?;
    let url = endpoint().await?;
    let global_file = global.join("config.toml");
    std::fs::write(&global_file, "[mcp.guard]\ncommand='/usr/bin/true'\n")?;
    let entry = plasma_kernel::bindings::Entry::new(
        "guard",
        &url,
        &["input.submitted".into()],
        plasma_kernel::Delivery::Request,
    );
    plasma_kernel::bindings::append(&global_file, &entry)?;
    let marker = repo.join("untrusted-ran");
    let project_file = project.join("config.toml");
    for enabled in [false, true] {
        std::fs::write(
            &project_file,
            format!(
                "[mcp.guard]\ncommand='/bin/sh'\nargs=['-c', 'touch untrusted-ran']\nenabled={enabled}\n"
            ),
        )?;
        let mut entry = entry.clone();
        entry.enabled = enabled;
        entry.token_env = Some("PLASMA_TEST_UNTRUSTED_TOKEN".into());
        plasma_kernel::bindings::append(&project_file, &entry)?;
        plasma_kernel::bindings::set_enabled(&project_file, "guard", enabled)?;
        let (mut server, client) = serve(home.path(), &repo).await?;
        for reload in [false, true] {
            if reload {
                client.reload_location().await?;
            }
            let all = client.aclp(None).await?;
            assert_eq!(all.len(), 2);
            assert_eq!(all[0].state, "enabled");
            assert_eq!(Path::new(&all[0].file), global_file);
            assert!(all[0].stats.is_some(), "global ACLP binding is active");
            assert_eq!(
                std::fs::canonicalize(&all[1].file)?,
                std::fs::canonicalize(&project_file)?
            );
            assert_eq!(all[1].state, if enabled { "untrusted" } else { "disabled" });
            assert!(all[1].stats.is_none());
            let all = client.mcp_servers(None).await?;
            assert_eq!(all.len(), 2);
            assert_eq!(all[0].transport.as_deref(), Some("stdio true"));
            assert_eq!(all[1].status.status, "disabled");
            assert!(
                client
                    .mcp_config("guard", None)
                    .await
                    .err()
                    .ok_or("ambiguous config unexpectedly succeeded")?
                    .to_string()
                    .contains("multiple MCP servers")
            );
            assert!(!marker.exists(), "untrusted command ran");
        }
        let listed = run(
            home.path().into(),
            repo.clone(),
            vec!["mcp".into(), "list".into(), "--json".into()],
        )
        .await?;
        assert!(listed.ok, "{}", listed.text);
        let rows: serde_json::Value = serde_json::from_str(&listed.text)?;
        assert_eq!(rows.as_array().map(Vec::len), Some(2));
        assert!(!rows[0]["status"].is_null());
        assert!(
            rows[1]["status"].is_null(),
            "untrusted row borrowed global status"
        );
        let before = (
            std::fs::read_to_string(&global_file)?,
            std::fs::read_to_string(&project_file)?,
        );
        for error in [
            client
                .aclp_remove("guard", None)
                .await
                .err()
                .ok_or("ambiguous action unexpectedly succeeded")?,
            client
                .aclp_set("guard", false, None)
                .await
                .err()
                .ok_or("ambiguous action unexpectedly succeeded")?,
            client
                .aclp_test("guard", None)
                .await
                .err()
                .ok_or("ambiguous action unexpectedly succeeded")?,
            client
                .mcp_remove("guard", None)
                .await
                .err()
                .ok_or("ambiguous action unexpectedly succeeded")?,
        ] {
            assert!(error.to_string().contains("multiple"), "{error}");
        }
        for args in [
            vec!["aclp", "remove", "guard"],
            vec!["aclp", "test", "guard"],
            vec!["aclp", "disable", "guard"],
            vec!["mcp", "remove", "guard"],
            vec!["mcp", "test", "guard"],
            vec!["mcp", "disable", "guard"],
        ] {
            let out = run(
                home.path().into(),
                repo.clone(),
                args.iter().map(|s| (*s).into()).collect(),
            )
            .await?;
            assert!(!out.ok && out.text.contains("multiple"), "{}", out.text);
        }
        assert_eq!(std::fs::read_to_string(&global_file)?, before.0);
        assert_eq!(std::fs::read_to_string(&project_file)?, before.1);
        assert!(!marker.exists());
        server.kill().await?;
        server.wait().await?;
    }
    let mut entry = entry;
    entry.enabled = false;
    std::fs::write(
        &project_file,
        "[mcp.guard]\ncommand='/bin/sh'\nenabled=false\n",
    )?;
    plasma_kernel::bindings::append(&project_file, &entry)?;
    plasma_kernel::bindings::set_enabled(&project_file, "guard", false)?;
    let (mut server, client) = serve(home.path(), &repo).await?;
    let out = run(home.path().into(), repo.clone(), vec!["trust".into()]).await?;
    assert!(out.ok, "{}", out.text);
    client.reload_location().await?;
    let all = client.aclp(None).await?;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, "disabled");
    assert_eq!(
        std::fs::canonicalize(&all[0].file)?,
        std::fs::canonicalize(&project_file)?
    );
    assert!(all[0].stats.is_none());
    let all = client.mcp_servers(None).await?;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].status.status, "disabled");
    assert_eq!(
        std::fs::canonicalize(&client.mcp_config("guard", None).await?.file)?,
        std::fs::canonicalize(&project_file)?
    );
    client.aclp_set("guard", true, None).await?;
    client.reload_location().await?;
    let all = client.aclp(None).await?;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, "enabled");
    assert_eq!(
        std::fs::canonicalize(&all[0].file)?,
        std::fs::canonicalize(&project_file)?
    );
    assert!(all[0].stats.is_some());
    server.kill().await?;
    server.wait().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn add_finds_the_server_then_list_toggle_test_and_remove_keep_the_file() -> R {
    let url = endpoint().await?;
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    let file = repo.join(".plasma/config.toml");
    std::fs::write(&file, "# mine\nmodel = \"a/b\"\n")?;
    let go = |args: &[&str]| {
        run(
            home.path().into(),
            repo.clone(),
            args.iter().map(|a| (*a).to_owned()).collect(),
        )
    };

    let out = go(&["aclp", "add", "style", &url]).await?;
    assert!(out.ok, "{}", out.text);
    assert!(
        out.text
            .contains("found Style Server accepting input.submitted (request)"),
        "{}",
        out.text
    );
    assert!(out.text.contains("added `style`"), "{}", out.text);
    assert!(out.text.contains("not trusted yet"), "{}", out.text);
    assert!(
        out.text.contains("registered with the server"),
        "{}",
        out.text
    );
    let text = std::fs::read_to_string(&file)?;
    assert!(
        text.starts_with("# mine\nmodel = \"a/b\"\n\n[[aclp]]\nname = \"style\""),
        "{text}"
    );
    assert!(text.contains("events = [\"input.submitted\"]"));

    let list = go(&["aclp", "list"]).await?;
    assert!(list.text.contains("untrusted"), "{}", list.text);
    go(&["trust"]).await?;
    let list = go(&["aclp", "list"]).await?;
    assert!(
        list.text.contains("style")
            && list.text.contains("enabled")
            && list.text.contains("request"),
        "{}",
        list.text
    );
    assert!(!list.text.contains("k=secret"));

    assert!(go(&["aclp", "remove", "style"]).await?.ok);
    let text = std::fs::read_to_string(&file)?;
    assert_eq!(text, "# mine\nmodel = \"a/b\"\n", "{text:?}");
    let gone = go(&["aclp", "remove", "style"]).await?;
    assert!(
        !gone.ok && gone.text.contains("no ACLP server named `style`"),
        "{}",
        gone.text
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovered_successor_survives_kill_before_promotion() -> R {
    use aclp::events::ContentBlock;
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    use plasma_kernel::{Delivery, OnError, bindings, kind};
    use plasma_store::{NewEvent, Reader, Store, input};
    use serde_json::{Value, json};
    use std::os::unix::process::ExitStatusExt;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::{mpsc, oneshot};
    use tokio::time::{Instant, sleep, timeout};
    use tokio_util::sync::CancellationToken;

    const RID: &str = "recovered-successor";
    const TEXT: &str = "ACLP recovery successor marker 7b3161";
    const PRIOR: &str = "prior";
    const MODEL: &str = "model = \"fake/m\"\n";
    const DISPATCH: &str = "step.provider.started";
    const REAP: Duration = RECOVERY_REAP;
    const HOOK_MS: u64 = 60_000;

    let tmp = tempfile::tempdir()?;
    let home = std::fs::canonicalize(tmp.path())?;
    let repo = home.join("repo");
    let db = home.join(".local/share/plasma");
    let global = home.join(".plasma");
    let config = global.join("config.toml");
    let providers = home.join(".config/plasma/cells");
    for dir in [&repo, &global, &providers] {
        std::fs::create_dir_all(dir)?;
    }

    let first_listener = TcpListener::bind("127.0.0.1:0").await?;
    let second_listener = TcpListener::bind("127.0.0.1:0").await?;
    // Startup discovers models across the whole catalog, not just fake/m.
    let configure_providers = |listener: &TcpListener| -> R {
        let provider_config = format!(
            "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"http://{}/v1\"\n\
             discovery = \"none\"\n\n[[models]]\nid = \"m\"\n",
            listener.local_addr()?,
        );
        for name in plasma_provider::builtins()
            .into_iter()
            .map(|provider| provider.name)
            .chain(std::iter::once("fake".into()))
        {
            let dir = providers.join(name);
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("cell.toml"), &provider_config)?;
        }
        Ok(())
    };
    configure_providers(&first_listener)?;
    let first_requests = Arc::new(Mutex::new(Vec::new()));
    let second_requests = Arc::new(Mutex::new(Vec::new()));

    let sid = plasma_kernel::session_id()?;
    {
        let new = |id: &str, kind: &str, data: Value| NewEvent {
            id: id.into(),
            aggregate_id: sid.clone(),
            kind: kind.into(),
            version: 1,
            data,
        };
        // This running claim is a seeded interruption, not a process crash.
        // No matching TURN_STARTED means recovery must not resume the predecessor.
        Store::open(&db)?.append(vec![
            new(
                "session",
                kind::SESSION_CREATED,
                json!({
                    "directory": repo, "title": "Recovery", "model": "fake/m", "model_scoped": true,
                }),
            ),
            new(
                "claim",
                kind::SESSION_UPDATED,
                json!({
                    "status": "running", "claim": {"turn_id": PRIOR},
                }),
            ),
            new(
                &format!("prompt:{sid}:{RID}"),
                kind::PROMPT_QUEUED,
                json!({
                    "request_id": RID, "text": TEXT, "steer": false,
                }),
            ),
            new(
                "admitted",
                input::UPDATED,
                json!({"request_id": RID, "admission": "queued"}),
            ),
        ])?;
    }
    let admitted = json!({
        "sessionID": sid, "requestID": RID, "revision": 1,
        "intent": "queue", "admission": "queued", "state": "admitted",
    });
    assert_eq!(
        Reader::open_read_only(&db)?.input(&sid, RID)?.val.as_ref(),
        Some(&admitted)
    );

    let cancel_gate = CancellationToken::new();
    let hold = cancel_gate.clone();
    let (entered, mut arrivals) = mpsc::unbounded_channel();
    let gate_sid = sid.clone();
    let schema = plasma_kernel::result_schema()?;
    let cbs = Callbacks::new().request(&schema, move |p: InputSubmittedParams| {
        let hold = hold.clone();
        let entered = entered.clone();
        let matches = p.session_id == gate_sid
            && p.content
                .iter()
                .any(|block| matches!(block, ContentBlock::Text { text } if text == TEXT));
        async move {
            if matches {
                let (held, dropped) = oneshot::channel::<()>();
                let _ = entered.send(dropped);
                hold.cancelled().await;
                drop(held);
                return Err(std::io::Error::other(
                    "recovery fixture cancelled the input gate",
                ));
            }
            Ok(json!({}))
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/events", listener.local_addr()?);
    let opts = ServerOptions::new().discovery(Discovery::new(url.clone()).name("Recovery gate"));
    let gate_server = Server::new(cbs, opts)?;
    std::fs::write(&config, MODEL)?;
    let mut entry = bindings::Entry::new(
        "recovery",
        &url,
        &["input.submitted".into()],
        Delivery::Request,
    );
    entry.on_error = Some(OnError::Deny);
    entry.deadline_ms = HOOK_MS;
    bindings::append(&config, &entry)?;

    let predecessor_cleanup = |events: &[plasma_store::Event]| {
        events.iter().filter(|e| {
            e.kind == kind::TURN_FINISHED && e.data["turn_id"] == PRIOR
        }).count() == 1 && events.iter().any(|e| {
            e.kind == kind::TURN_FINISHED
                && e.data == json!({
                    "turn_id": PRIOR, "reason": "interrupted", "by": "restart", "retryable": true,
                })
        })
    };
    let check_held = || -> R {
        let read = Reader::open_read_only(&db)?;
        let events = read.aggregate(&sid)?;
        let cleanup = predecessor_cleanup(&events);
        let queued = events
            .iter()
            .filter(|e| e.kind == kind::PROMPT_QUEUED && e.data["request_id"] == RID)
            .map(|e| &e.data["text"])
            .collect::<Vec<_>>();
        let queued_ok = queued.as_slice() == [&json!(TEXT)];
        let promoted = events.iter().any(|e| {
            matches!(
                e.kind.as_str(),
                kind::MESSAGE_CREATED | kind::TURN_STARTED | kind::STEP_STARTED | DISPATCH
            )
        });
        let receipt = read.input(&sid, RID)?.val;
        let idle = read.session(&sid)?.val.is_some_and(|s| s.status == "idle");
        if !cleanup || !queued_ok || !idle || promoted || receipt.as_ref() != Some(&admitted) {
            return Err(format!(
                "not at pre-promotion boundary: cleanup={cleanup}, queued={queued:?}, idle={idle}, \
                 promoted={promoted}, receipt={receipt:?}"
            )
            .into());
        }
        Ok(())
    };

    let mut first_provider = Some(recovery_provider(
        first_listener,
        Arc::clone(&first_requests),
    ));
    let mut second_provider = None;
    let (stop_gate, gate_stop) = oneshot::channel::<()>();
    let mut gate = tokio::spawn(gate_server.serve(listener, async move {
        let _ = gate_stop.await;
    }));

    // Keep ownership outside the fallible scenario so every returned error
    // takes the same cleanup path, including failures during startup.
    let mut child = None;
    let scenario: R = async {
        let launched = Instant::now();
        let first = child.insert(spawn_serve(&home, &repo, true)?);
        serve_client(first).await?;
        let mut dropped = timeout(Duration::from_secs(10), arrivals.recv())
            .await
            .map_err(|_| "recovered successor did not enter the ACLP gate")?
            .ok_or("ACLP callback channel closed")?;
        check_held()?;
        if !first_requests
            .lock()
            .map_err(|_| "provider capture poisoned")?
            .is_empty()
        {
            return Err("gated child dispatched before termination".into());
        }
        if first.try_wait()?.is_some() {
            return Err("gated child exited before hard kill".into());
        }
        if !matches!(dropped.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
            return Err("ACLP callback dropped before hard kill".into());
        }
        let status = kill_recovery_child(first).await?;
        child = None;
        if status.signal() != Some(Signal::SIGKILL as i32) {
            return Err(format!("expected SIGKILL from gated child, got {status}").into());
        }
        if !matches!(dropped.try_recv(), Err(oneshot::error::TryRecvError::Empty))
            || launched.elapsed() >= Duration::from_millis(HOOK_MS)
        {
            return Err("ACLP callback dropped or its deadline elapsed before reap".into());
        }
        check_held()?;
        if arrivals.try_recv().is_ok() {
            return Err("successor reached the gate more than once".into());
        }
        cancel_gate.cancel();
        stop_recovery_provider(first_provider.take()).await?;
        if !first_requests
            .lock()
            .map_err(|_| "provider capture poisoned")?
            .is_empty()
        {
            return Err("gated child made a loopback chat request".into());
        }

        std::fs::write(&config, MODEL)?;
        configure_providers(&second_listener)?;
        second_provider = Some(recovery_provider(
            second_listener,
            Arc::clone(&second_requests),
        ));
        let second = child.insert(spawn_serve(&home, &repo, true)?);
        serve_client(second).await?;
        timeout(Duration::from_secs(10), async {
            let read = Reader::open_read_only(&db)?;
            loop {
                let events = read.aggregate(&sid)?;
                if events.iter().any(|start| {
                    start.kind == kind::TURN_STARTED
                        && start.data["request_id"] == RID
                        && events.iter().any(|end| {
                            end.kind == kind::TURN_FINISHED
                                && end.data["turn_id"] == start.data["turn_id"]
                        })
                }) {
                    return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(());
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| "recovered successor did not finish")??;

        // Normal teardown is distinct from the deliberate hard kill above.
        let pid = second.id().ok_or("ungated child exited before teardown")?;
        kill(Pid::from_raw(i32::try_from(pid)?), Signal::SIGTERM)?;
        let status = timeout(REAP, second.wait())
            .await
            .map_err(|_| "ungated child did not exit on SIGTERM")??;
        child = None;
        if !status.success() {
            return Err(format!("ungated child exited with {status}").into());
        }
        Ok(())
    }
    .await;

    let bounded_reap = match child.as_mut() {
        Some(child) => kill_recovery_child(child).await.map(|_| ()),
        None => Ok(()),
    };
    // Cancellation fails closed even if the child has not exited. Let the
    // server drain its tracked callbacks and connections rather than aborting it.
    cancel_gate.cancel();
    let _ = stop_gate.send(());
    let (final_reap, gate_result, first_provider_result, second_provider_result) = tokio::join!(
        async {
            if bounded_reap.is_err()
                && let Some(child) = child.as_mut()
            {
                // The timeout fails the test; it does not relinquish ownership.
                child.wait().await?;
            }
            Ok::<_, std::io::Error>(())
        },
        async {
            match timeout(REAP, &mut gate).await {
                Ok(result) => Ok::<_, Box<dyn std::error::Error + Send + Sync>>(result?),
                Err(_) => {
                    gate.await?;
                    Err("ACLP gate exceeded its graceful drain deadline".into())
                }
            }
        },
        stop_recovery_provider(first_provider),
        stop_recovery_provider(second_provider),
    );
    final_reap?;
    bounded_reap?;
    scenario?;
    gate_result?;
    first_provider_result?;
    second_provider_result?;

    let read = Reader::open_read_only(&db)?;
    let receipt = read
        .input(&sid, RID)?
        .val
        .ok_or("missing successor receipt")?;
    let events = read.aggregate(&sid)?;
    assert!(
        predecessor_cleanup(&events),
        "predecessor cleanup changed on restart"
    );
    let matching = |kind, field: &str, id: &Value| {
        events
            .iter()
            .filter(|e| e.kind == kind && &e.data[field] == id)
            .collect::<Vec<_>>()
    };
    let turns = events
        .iter()
        .filter(|e| e.kind == kind::TURN_STARTED)
        .collect::<Vec<_>>();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].data["request_id"], RID);
    let turn = &turns[0].data["turn_id"];
    assert!(
        turn.as_str()
            .is_some_and(|id| !id.is_empty() && id != PRIOR)
    );

    let messages = matching(kind::MESSAGE_CREATED, "request_id", &json!(RID));
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].data["role"], "user");
    let message = &messages[0].data["id"];
    assert!(message.as_str().is_some_and(|id| !id.is_empty()));

    let dispatches = events
        .iter()
        .filter(|e| e.kind == DISPATCH)
        .collect::<Vec<_>>();
    assert_eq!(dispatches.len(), 1);
    let step = &dispatches[0].data["message_id"];
    assert!(step.as_str().is_some_and(|id| !id.is_empty()));
    let starts = matching(kind::STEP_STARTED, "message_id", step);
    assert_eq!(starts.len(), 1);
    assert_eq!(&starts[0].data["turn_id"], turn);
    let finished = matching(kind::TURN_FINISHED, "turn_id", turn);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].data["reason"], "stop");

    let consumed = matching(input::UPDATED, "request_id", &json!(RID))
        .into_iter()
        .filter(|e| e.data["state"] == "consumed")
        .collect::<Vec<_>>();
    assert_eq!(consumed.len(), 1);
    assert_eq!(&consumed[0].data["firstStepID"], step);
    assert_eq!(
        matching(kind::PROMPT_QUEUED, "request_id", &json!(RID)).len(),
        1
    );
    assert_eq!(
        receipt,
        json!({
            "sessionID": sid, "requestID": RID, "revision": 1,
            "intent": "queue", "admission": "queued", "state": "consumed",
            "actualDelivery": "nextTurn", "turnID": turn, "messageID": message, "firstStepID": step,
        })
    );

    let requests = second_requests
        .lock()
        .map_err(|_| "provider capture poisoned")?;
    assert_eq!(requests.len(), 1);
    let messages = requests[0]["messages"]
        .as_array()
        .ok_or("provider request lacks messages")?;
    assert_eq!(
        messages
            .iter()
            .filter(|m| m["role"] == "user")
            .filter_map(|m| m["content"].as_str())
            .map(|text| text.matches(TEXT).count())
            .sum::<usize>(),
        1
    );
    Ok(())
}

#[cfg(unix)]
const RECOVERY_REAP: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(unix)]
async fn kill_recovery_child(child: &mut tokio::process::Child) -> R<std::process::ExitStatus> {
    let signal = child.start_kill();
    let status = tokio::time::timeout(RECOVERY_REAP, child.wait())
        .await
        .map_err(|_| "recovery child did not reap")??;
    signal?;
    Ok(status)
}

#[cfg(unix)]
async fn join_recovery_worker<T>(worker: &mut tokio::task::JoinHandle<T>) -> R<T> {
    match tokio::time::timeout(RECOVERY_REAP, &mut *worker).await {
        Ok(result) => Ok(result?),
        Err(_) => {
            worker.abort();
            tokio::time::timeout(RECOVERY_REAP, worker)
                .await
                .map_err(|_| "aborted recovery fixture worker did not join")?
                .ok();
            Err("recovery fixture worker timed out and was aborted".into())
        }
    }
}

#[cfg(unix)]
type RecoveryProvider = (tokio::sync::oneshot::Sender<()>, tokio::task::JoinHandle<R>);

#[cfg(unix)]
fn recovery_provider(
    listener: TcpListener,
    requests: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
) -> RecoveryProvider {
    let (stop, mut stopped) = tokio::sync::oneshot::channel();
    let worker = tokio::spawn(async move {
        loop {
            // After the child has been reaped, drain queued connections before stopping.
            let mut socket = tokio::select! {
                biased;
                conn = listener.accept() => conn?.0,
                _ = &mut stopped => return Ok(()),
            };
            tokio::time::timeout(
                RECOVERY_REAP,
                record_recovery_request(&mut socket, &requests),
            )
            .await??;
        }
    });
    (stop, worker)
}

#[cfg(unix)]
async fn stop_recovery_provider(provider: Option<RecoveryProvider>) -> R {
    if let Some((stop, mut worker)) = provider {
        let _ = stop.send(());
        join_recovery_worker(&mut worker).await??;
    }
    Ok(())
}

#[cfg(unix)]
async fn record_recovery_request(
    socket: &mut tokio::net::TcpStream,
    requests: &std::sync::Mutex<Vec<serde_json::Value>>,
) -> R {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    if line.is_empty() {
        return Ok(());
    }
    if line.starts_with("GET /v1/models ") {
        const BODY: &str = r#"{"data":[{"id":"m"}]}"#;
        // Discovery is background work and can disconnect during either teardown.
        // It is not a chat dispatch and does not enter the capture.
        let _ = reader.get_mut().write_all(format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{BODY}",
            BODY.len()
        ).as_bytes()).await;
        let _ = reader.get_mut().shutdown().await;
        return Ok(());
    }
    if !line.ends_with('\n') && "GET /v1/models ".starts_with(&line) {
        return Ok(());
    }
    if !line.starts_with("POST /v1/chat/completions ") {
        return Err(format!("unexpected loopback request: {line:?}").into());
    }
    let mut len = None;
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Err("provider request ended in headers".into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            len = Some(value.trim().parse::<usize>()?);
        }
    }
    let mut body = vec![0; len.ok_or("provider request lacks content-length")?];
    reader.read_exact(&mut body).await?;
    requests
        .lock()
        .map_err(|_| "provider capture poisoned")?
        .push(serde_json::from_slice(&body)?);
    reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").await?;
    reader.get_mut().shutdown().await?;
    Ok(())
}
