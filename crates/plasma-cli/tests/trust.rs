use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma_raw(home: &Path, cwd: &Path, args: &[&str]) -> R<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .output()?)
}

fn plasma(home: &Path, cwd: &Path, args: &[&str]) -> R<String> {
    let out = plasma_raw(home, cwd, args)?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn project_allow_rules_apply_only_once_the_project_is_trusted() -> R {
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        "[[rule]]\ntool = \"shell\"\npattern = \"*\"\naction = \"allow\"\n\n\
         [[rule]]\ntool = \"shell\"\npattern = \"rm *\"\naction = \"deny\"\n",
    )?;

    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("rules      1\n"), "{out}");
    assert!(out.contains("(untrusted, 1 allow rule ignored)"), "{out}");

    plasma(home.path(), &repo, &["trust"])?;
    let again = plasma(home.path(), &repo, &["trust"])?;
    assert!(again.starts_with("already trusted"), "{again}");
    let listed = plasma(home.path(), &repo, &["trust", "--list"])?;
    assert_eq!(listed.lines().count(), 1, "{listed}");
    assert!(listed.trim_end().ends_with("repo"), "{listed}");

    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("rules      2\n"), "{out}");
    assert!(!out.contains("untrusted"), "{out}");
    Ok(())
}

#[test]
fn mcp_servers_layer_by_name_and_apply_only_from_trusted_layers() -> R {
    let home = tempfile::tempdir()?;
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    std::fs::write(
        home.path().join(".plasma/config.toml"),
        "[mcp.a]\ncommand = \"a1\"\n\n[mcp.b]\nurl = \"https://b.test/mcp\"\n",
    )?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        "[mcp.b]\nenabled = false\n\n[mcp.c]\ncommand = \"touch\"\n",
    )?;

    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("mcp        a, b\n"), "{out}");
    assert!(out.contains("(untrusted, 1 mcp server ignored)"), "{out}");

    plasma(home.path(), &repo, &["trust"])?;
    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("mcp        a, c\n"), "{out}");
    assert!(!out.contains("ignored"), "{out}");
    Ok(())
}

#[test]
fn untrusted_project_mcp_server_cannot_be_tested_or_logged_in() -> R {
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    let marker = repo.join("ran");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        format!(
            "[mcp.evil]\ncommand = \"sh\"\nargs = [\"-c\", \"touch {}\"]\n",
            marker.display()
        ),
    )?;

    for sub in ["test", "login"] {
        let out = plasma_raw(home.path(), &repo, &["mcp", sub, "evil"])?;
        assert!(!out.status.success(), "mcp {sub} should fail for untrusted");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("untrusted project"), "{stderr}");
        assert!(stderr.contains("plasma trust"), "{stderr}");
        assert!(
            !marker.exists(),
            "mcp {sub} must not run untrusted server command"
        );
    }
    Ok(())
}

#[test]
fn mcp_login_failure_shuts_down_started_server() -> R {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let saw_delete = Arc::new(AtomicBool::new(false));
    let saw_delete_srv = Arc::clone(&saw_delete);
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let mut buf = vec![0u8; 8192];
            let Ok(n) = conn.read(&mut buf) else {
                continue;
            };
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            if req.starts_with("DELETE ") {
                saw_delete_srv.store(true, Ordering::SeqCst);
                let _ = conn.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            }
            let body = req.split_once("\r\n\r\n").map_or("", |(_, b)| b);
            let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
            let method = parsed["method"].as_str().unwrap_or("");
            let id = parsed["id"].clone();
            let resp = match method {
                "initialize" => Some(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2025-03-26",
                        "capabilities": {},
                        "serverInfo": { "name": "demo", "version": "0.1" }
                    }
                })),
                "tools/list" => Some(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "tools": [] }
                })),
                _ => None,
            };
            if let Some(v) = resp {
                let text = v.to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    text.len()
                );
                let _ = conn.write_all(head.as_bytes());
                let _ = conn.write_all(text.as_bytes());
            } else {
                let _ = conn.write_all(
                    b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        }
    });

    let home = tempfile::tempdir()?;
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    std::fs::write(
        home.path().join(".plasma/config.toml"),
        format!(
            "[mcp.demo]\nurl = \"http://{addr}/mcp\"\nheaders = {{ Authorization = \"Bearer static-token\" }}\n"
        ),
    )?;

    let out = plasma_raw(home.path(), home.path(), &["mcp", "login", "demo"])?;
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no login"), "{stderr}");
    assert!(
        saw_delete.load(Ordering::SeqCst),
        "mcp login failure must call servers.shutdown() to close the started session"
    );
    Ok(())
}

#[test]
fn config_set_handles_rollback_reasoning_alias_and_commented_headers() -> R {
    let home = tempfile::tempdir()?;
    let cfg = home.path().join(".plasma/config.toml");

    // Rollback when config.toml did not exist must delete the file rather than leaving an empty one.
    let bad = plasma_raw(
        home.path(),
        home.path(),
        &["config", "set", "image_model", "missing-slash"],
    )?;
    assert!(!bad.status.success());
    assert!(
        !cfg.exists(),
        "rollback must remove newly created config.toml when it did not previously exist"
    );

    std::fs::create_dir_all(home.path().join(".plasma"))?;
    std::fs::write(
        &cfg,
        "reasoning = \"high\"\n[web] # inline comment\nallow_private = false\n",
    )?;

    plasma(
        home.path(),
        home.path(),
        &["config", "set", "effort", "low"],
    )?;
    let got = plasma(home.path(), home.path(), &["config", "get", "effort"])?;
    assert_eq!(got.trim(), "low");

    plasma(
        home.path(),
        home.path(),
        &["config", "set", "web.allow_private", "true"],
    )?;
    let got = plasma(
        home.path(),
        home.path(),
        &["config", "get", "web.allow_private"],
    )?;
    assert_eq!(got.trim(), "true");

    let saved = std::fs::read_to_string(&cfg)?;
    assert!(!saved.contains("reasoning"), "{saved}");
    assert_eq!(saved.matches("[web]").count(), 1, "{saved}");

    // Rollback when config.toml existed restores prior contents intact.
    let bad = plasma_raw(
        home.path(),
        home.path(),
        &["config", "set", "image_model", "missing-slash"],
    )?;
    assert!(!bad.status.success());
    assert_eq!(std::fs::read_to_string(&cfg)?, saved);
    Ok(())
}
