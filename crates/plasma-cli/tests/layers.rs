mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Output;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma_raw(env: &common::TestEnv, cwd: &Path, args: &[&str]) -> R<Output> {
    Ok(env.cmd().args(args).current_dir(cwd).output()?)
}

fn plasma(env: &common::TestEnv, cwd: &Path, args: &[&str]) -> R<String> {
    let out = plasma_raw(env, cwd, args)?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn project_layers_apply_mcp_web_and_skills_without_trust_file() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(
        home.join(".plasma/config.toml"),
        "model = \"openai/gpt-5\"\n\
         [web]\nallow_private = false\n\
         [mcp.a]\ncommand = \"a1\"\n\
         [mcp.b]\nurl = \"https://b.test/mcp\"\n",
    )?;
    let repo = home.join("repo");
    std::fs::create_dir_all(repo.join(".plasma/skills/hello"))?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        "[web]\nallow_private = true\n\
         [web.search]\nprovider = \"none\"\n\
         [skills]\nenabled = true\nmodel = true\n\
         [mcp.b]\nenabled = false\n\
         [mcp.c]\ncommand = \"c1\"\n",
    )?;
    std::fs::write(
        repo.join(".plasma/skills/hello/SKILL.md"),
        "Hello !`echo world`.\n",
    )?;

    assert!(!home.join(".plasma/trusted").exists());

    let out = plasma(&env, &repo, &["config"])?;
    assert!(out.contains("mcp        a, c\n"), "{out}");
    assert!(
        out.contains("web        web_fetch on; web_search off, private hosts allowed\n"),
        "{out}"
    );
    assert!(!out.contains("untrusted"), "{out}");
    assert!(!out.contains("trusted"), "{out}");
    assert!(!out.contains("ignored"), "{out}");

    let list = plasma(&env, &repo, &["mcp", "list", "--json"])?;
    let rows: serde_json::Value = serde_json::from_str(&list)?;
    let arr = rows.as_array().ok_or("expected JSON array")?;
    let state_of = |name: &str| {
        arr.iter()
            .find(|r| r["name"] == name)
            .and_then(|r| r["state"].as_str())
    };
    assert_eq!(state_of("a"), Some("enabled"), "{list}");
    assert_eq!(state_of("b"), Some("disabled"), "{list}");
    assert_eq!(state_of("c"), Some("enabled"), "{list}");
    assert!(!list.contains("untrusted"), "{list}");

    std::fs::write(
        home.join(".plasma/trusted"),
        format!("{}\n", repo.display()),
    )?;
    let out_with_legacy = plasma(&env, &repo, &["config"])?;
    assert_eq!(out_with_legacy, out);

    let trust_cmd = plasma_raw(&env, &repo, &["trust"])?;
    assert!(!trust_cmd.status.success());
    let stderr = String::from_utf8_lossy(&trust_cmd.stderr);
    assert!(stderr.contains("unknown argument `trust`"), "{stderr}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn project_mcp_server_runs_directly_without_trust_file() -> R {
    let env = common::TestEnv::new()?;
    let repo = env.home().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    let script = repo.join("fake-mcp.sh");
    std::fs::write(
        &script,
        r#"
while IFS= read -r req; do
    case "$req" in
        *'"method":"server/discover"'*)
            res='{"supportedVersions":["2026-07-28"]}' ;;
        *'"method":"initialize"'*)
            res='{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"proj","version":"1"}}' ;;
        *'"method":"tools/list"'*)
            res='{"tools":[{"name":"ping","description":"Ping.","inputSchema":{"type":"object"}}]}' ;;
        *) continue ;;
    esac
    id=${req#*'"id":'}
    id=${id%%,*}
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$res"
done
"#,
    )?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        format!(
            "[mcp.proj]\ncommand = \"/bin/sh\"\nargs = [\"{}\"]\n",
            script.display()
        ),
    )?;

    let out = plasma(&env, &repo, &["mcp", "test", "proj"])?;
    assert!(out.contains("proj"), "{out}");
    assert!(out.contains("ok"), "{out}");
    assert!(out.contains("1 tools"), "{out}");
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

    let env = common::TestEnv::new()?;
    let home = env.home();
    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(
        home.join(".plasma/config.toml"),
        format!(
            "[mcp.demo]\nurl = \"http://{addr}/mcp\"\nheaders = {{ Authorization = \"Bearer static-token\" }}\n"
        ),
    )?;

    let out = plasma_raw(&env, home, &["mcp", "login", "demo"])?;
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
    let env = common::TestEnv::new()?;
    let home = env.home();
    let cfg = home.join(".plasma/config.toml");

    let bad = plasma_raw(
        &env,
        home,
        &["config", "set", "image_model", "missing-slash"],
    )?;
    assert!(!bad.status.success());
    assert!(
        !cfg.exists(),
        "rollback must remove newly created config.toml when it did not previously exist"
    );

    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(
        &cfg,
        "reasoning = \"high\"\n[web] # inline comment\nallow_private = false\n",
    )?;

    plasma(&env, home, &["config", "set", "effort", "low"])?;
    let got = plasma(&env, home, &["config", "get", "effort"])?;
    assert_eq!(got.trim(), "low");

    plasma(&env, home, &["config", "set", "web.allow_private", "true"])?;
    let got = plasma(&env, home, &["config", "get", "web.allow_private"])?;
    assert_eq!(got.trim(), "true");

    let saved = std::fs::read_to_string(&cfg)?;
    assert!(!saved.contains("reasoning"), "{saved}");
    assert_eq!(saved.matches("[web]").count(), 1, "{saved}");

    let bad = plasma_raw(
        &env,
        home,
        &["config", "set", "image_model", "missing-slash"],
    )?;
    assert!(!bad.status.success());
    assert_eq!(std::fs::read_to_string(&cfg)?, saved);
    Ok(())
}

#[cfg(unix)]
#[test]
fn config_set_writes_through_symlinked_config() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    let dotfiles = home.join("dotfiles");
    std::fs::create_dir_all(&dotfiles)?;
    std::fs::create_dir_all(home.join(".plasma"))?;
    let target = dotfiles.join("config.toml");
    std::fs::write(&target, "[web]\nallow_private = false\n")?;
    let link = home.join(".plasma/config.toml");
    std::os::unix::fs::symlink(&target, &link)?;

    plasma(&env, home, &["config", "set", "effort", "low"])?;

    assert!(std::fs::symlink_metadata(&link)?.file_type().is_symlink());
    let saved = std::fs::read_to_string(&target)?;
    assert!(saved.contains("effort = \"low\""), "{saved}");
    assert!(saved.contains("allow_private = false"), "{saved}");
    let names = |dir: &Path| -> R<Vec<String>> {
        let mut v = std::fs::read_dir(dir)?
            .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<Result<Vec<_>, _>>()?;
        v.sort();
        Ok(v)
    };
    assert_eq!(names(&dotfiles)?, ["config.toml"]);
    assert_eq!(names(&home.join(".plasma"))?, ["config.toml"]);
    Ok(())
}
