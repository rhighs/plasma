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
    use tokio::io::AsyncBufReadExt;

    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(["serve", "--port", "0"])
        .current_dir(repo)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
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
    let client = plasma_protocol::Client::new(registration.endpoint(false)?)?;
    Ok((child, client))
}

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
