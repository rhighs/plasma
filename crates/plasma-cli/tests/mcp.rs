use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma(home: &Path, cwd: &Path, args: &[&str]) -> R<(bool, String)> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(cwd)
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
}

fn setup() -> R<(tempfile::TempDir, std::path::PathBuf)> {
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    Ok((home, repo))
}

#[test]
fn add_list_toggle_and_remove_keep_the_file_and_the_secret_out_of_it() -> R {
    let (home, repo) = setup()?;
    let cfg = home.path().join(".plasma/config.toml");
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    std::fs::write(&cfg, "# mine\nmodel = \"p/m\"\n")?;
    let (ok, out) = plasma(
        home.path(),
        &repo,
        &[
            "mcp",
            "add",
            "end",
            "--url",
            "https://x.test/api/mcp",
            "--header",
            "Authorization: Bearer fake-secret-1",
        ],
    )?;
    assert!(ok, "{out}");
    let text = std::fs::read_to_string(&cfg)?;
    assert!(text.starts_with("# mine\nmodel = \"p/m\"\n"), "{text}");
    assert!(
        text.contains("[mcp.end]")
            && text.contains("${file:~/.local/share/plasma/credentials/mcp-end-Authorization}"),
        "{text}"
    );
    assert!(
        !text.contains("fake-secret-1") && !out.contains("fake-secret-1"),
        "{text}{out}"
    );
    let secret = home
        .path()
        .join(".local/share/plasma/credentials/mcp-end-Authorization");
    assert_eq!(std::fs::read_to_string(&secret)?, "Bearer fake-secret-1");
    assert_eq!(
        std::fs::metadata(&secret)?.permissions().mode() & 0o777,
        0o600
    );

    let (_, out) = plasma(home.path(), &repo, &["mcp", "list"])?;
    assert!(
        out.contains("end") && out.contains("enabled") && out.contains("x.test"),
        "{out}"
    );
    let (_, out) = plasma(home.path(), &repo, &["mcp", "list", "--json"])?;
    assert!(
        out.contains("\"name\":\"end\"") && !out.contains("fake-secret-1"),
        "{out}"
    );

    let (ok, out) = plasma(
        home.path(),
        &repo,
        &["mcp", "add", "end", "--url", "https://y.test"],
    )?;
    assert!(!ok && out.contains("already exists"), "{out}");
    let (ok, out) = plasma(
        home.path(),
        &repo,
        &["mcp", "add", "bad name", "--url", "https://y.test"],
    )?;
    assert!(!ok && out.contains("name must be"), "{out}");
    let (ok, out) = plasma(
        home.path(),
        &repo,
        &["mcp", "add", "q", "--url", "ftp://y.test"],
    )?;
    assert!(!ok && out.contains("http"), "{out}");

    let (ok, _) = plasma(home.path(), &repo, &["mcp", "disable", "end"])?;
    assert!(ok && std::fs::read_to_string(&cfg)?.contains("enabled = false"));
    let (_, out) = plasma(home.path(), &repo, &["mcp", "list"])?;
    assert!(out.contains("disabled"), "{out}");
    let (ok, _) = plasma(home.path(), &repo, &["mcp", "remove", "end"])?;
    assert!(ok);
    assert_eq!(std::fs::read_to_string(&cfg)?, "# mine\nmodel = \"p/m\"\n");
    assert!(!secret.exists());
    let (ok, out) = plasma(home.path(), &repo, &["mcp", "remove", "end"])?;
    assert!(!ok && out.contains("no MCP server"), "{out}");
    Ok(())
}

#[test]
fn a_project_server_waits_for_trust_and_a_stdio_server_that_cannot_start_fails_the_test() -> R {
    let (home, repo) = setup()?;
    let (ok, out) = plasma(
        home.path(),
        &repo,
        &[
            "mcp",
            "add",
            "loc",
            "--command",
            "/nonexistent/srv",
            "--arg",
            "-x",
            "--env",
            "K=v",
            "--project",
        ],
    )?;
    assert!(ok && out.contains("plasma trust"), "{out}");
    let (_, out) = plasma(home.path(), &repo, &["mcp", "list"])?;
    assert!(out.contains("untrusted"), "{out}");
    let (ok, out) = plasma(home.path(), &repo, &["mcp", "test", "loc"])?;
    assert!(!ok && out.contains("failed"), "{out}");
    Ok(())
}

#[test]
fn import_reads_codex_claude_and_opencode_skips_what_it_cannot_and_never_writes_a_token() -> R {
    let (home, repo) = setup()?;
    let h = home.path();
    std::fs::create_dir_all(h.join(".codex"))?;
    std::fs::write(
        h.join(".codex/config.toml"),
        "[mcp_servers.endurance]\nurl = \"https://end.test/api/mcp\"\n[mcp_servers.endurance.http_headers]\nAuthorization = \"Bearer fake-token-9\"\n[mcp_servers.pencil]\ncommand = \"pencil\"\nargs = [\"--stdio\"]\n",
    )?;
    std::fs::write(
        h.join(".claude.json"),
        "{\"mcpServers\":{\"docs\":{\"type\":\"http\",\"url\":\"https://d.test/mcp\"},\"old\":{\"type\":\"sse\",\"url\":\"https://o.test\"}}}",
    )?;
    std::fs::write(
        repo.join(".mcp.json"),
        "{\"mcpServers\":{\"proj\":{\"command\":\"x\",\"args\":[\"a\"]}}}",
    )?;
    std::fs::create_dir_all(h.join(".config/opencode"))?;
    std::fs::write(
        h.join(".config/opencode/opencode.json"),
        "{\"mcp\":{\"oc\":{\"type\":\"local\",\"command\":[\"npx\",\"srv\"]},\"rem\":{\"type\":\"remote\",\"url\":\"https://r.test\",\"oauth\":{}}}}",
    )?;
    let (ok, out) = plasma(h, &repo, &["mcp", "import"])?;
    assert!(ok && out.contains("run again with --yes"), "{out}");
    assert!(!h.join(".plasma/config.toml").exists());
    let (ok, out) = plasma(h, &repo, &["mcp", "import", "--from", "codex", "--yes"])?;
    assert!(ok, "{out}");
    let (_, out) = plasma(h, &repo, &["mcp", "import", "--yes"])?;
    assert!(
        out.contains("already configured") && out.contains("OAuth"),
        "{out}"
    );
    let text = std::fs::read_to_string(h.join(".plasma/config.toml"))?;
    assert!(
        text.contains("[mcp.endurance.headers]")
            && text.contains("[mcp.pencil]")
            && text.contains("[mcp.oc]"),
        "{text}"
    );
    assert!(!text.contains("fake-token-9"), "{text}");
    let (_, out) = plasma(h, &repo, &["mcp", "list"])?;
    for n in ["endurance", "pencil", "docs", "proj", "oc"] {
        assert!(out.contains(n), "{n}: {out}");
    }
    assert!(
        !out.contains("rem ") && !out.contains("fake-token-9"),
        "{out}"
    );
    Ok(())
}

#[test]
fn the_endurance_preset_needs_a_login() -> R {
    let (home, repo) = setup()?;
    let (ok, out) = plasma(home.path(), &repo, &["mcp", "endurance"])?;
    assert!(!ok && out.contains("endurance login"), "{out}");
    Ok(())
}

#[test]
fn config_get_set_and_path_edit_in_place_and_refuse_what_the_parser_refuses() -> R {
    let (home, repo) = setup()?;
    let cfg = home.path().join(".plasma/config.toml");
    std::fs::create_dir_all(cfg.parent().ok_or("p")?)?;
    std::fs::write(
        &cfg,
        "# keep me\nmodel = \"a/b\"  \n\n[[rule]]\ntool = \"bash\"\npattern = \"ls\"\naction = \"ask\"\n",
    )?;
    let (_, out) = plasma(home.path(), &repo, &["config", "path"])?;
    assert_eq!(out.trim(), cfg.display().to_string());
    let (_, out) = plasma(home.path(), &repo, &["config", "get", "model"])?;
    assert_eq!(out.trim(), "a/b");
    for (k, v) in [
        ("model", "c/d"),
        ("effort", "high"),
        ("web.allow_private", "true"),
        ("web.search.provider", "exa"),
        ("yolo", "true"),
    ] {
        let (ok, out) = plasma(home.path(), &repo, &["config", "set", k, v])?;
        assert!(ok, "{k}: {out}");
        let (_, out) = plasma(home.path(), &repo, &["config", "get", k])?;
        assert_eq!(out.trim(), v, "{k}");
    }
    let text = std::fs::read_to_string(&cfg)?;
    assert!(text.starts_with("# keep me\nmodel = \"c/d\"\n"), "{text}");
    assert!(text.contains("[[rule]]\ntool = \"bash\""), "{text}");
    let before = std::fs::read_to_string(&cfg)?;
    let (ok, out) = plasma(
        home.path(),
        &repo,
        &["config", "set", "effort", "Not Valid!"],
    )?;
    assert!(!ok && out.contains("not set"), "{out}");
    let (ok, _) = plasma(home.path(), &repo, &["config", "set", "yolo", "maybe"])?;
    assert!(!ok);
    let (ok, _) = plasma(home.path(), &repo, &["config", "set", "nope", "x"])?;
    assert!(!ok);
    assert_eq!(std::fs::read_to_string(&cfg)?, before);
    let (ok, out) = plasma(home.path(), &repo, &["config"])?;
    assert!(ok && out.contains("model      c/d"), "{out}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Endurance login and network"]
async fn the_real_endurance_server_lists_tools_through_the_native_client() -> R {
    let home = std::env::var("HOME")?;
    let dir = Path::new(&home).join(".config/endurance");
    let cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("config.json"))?)?;
    let url = format!(
        "{}/api/mcp",
        cfg["url"].as_str().ok_or("no url")?.trim_end_matches('/')
    );
    let tok = std::fs::read_to_string(dir.join("credential"))?;
    let server = plasma_mcp::ServerCfg {
        name: "endurance".into(),
        transport: plasma_mcp::Transport::Http {
            url,
            headers: vec![("Authorization".into(), format!("Bearer {}", tok.trim()))],
        },
        tools: None,
        timeout: std::time::Duration::from_secs(30),
    };
    let servers = plasma_mcp::Servers::start(
        vec![server],
        &plasma_provider::http_client()?,
        std::env::temp_dir(),
    );
    servers.settled(std::time::Duration::from_secs(40)).await;
    let st = servers.status();
    assert!(st[0].error.is_none(), "failed to connect");
    let names: Vec<String> = st[0].tool_names.iter().take(3).cloned().collect();
    println!(
        "endurance: {} tools, e.g. {}",
        st[0].tools,
        names.join(", ")
    );
    assert!(st[0].tools > 0);
    Ok(())
}

fn unauthorized() -> R<String> {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/mcp", l.local_addr()?);
    std::thread::spawn(move || {
        for sock in l.incoming().flatten() {
            let mut sock = sock;
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nwww-authenticate: Bearer realm=\"mcp\"\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            );
        }
    });
    Ok(url)
}

#[test]
fn a_server_that_answers_401_needs_a_login_and_logout_works_without_a_server() -> R {
    let (home, repo) = setup()?;
    let url = unauthorized()?;
    let (ok, out) = plasma(home.path(), &repo, &["mcp", "add", "locked", "--url", &url])?;
    assert!(ok, "{out}");
    let (ok, out) = plasma(home.path(), &repo, &["mcp", "test", "locked"])?;
    assert!(!ok, "{out}");
    assert!(
        out.contains("needs a login: run `plasma mcp login locked`"),
        "{out}"
    );
    let (ok, out) = plasma(home.path(), &repo, &["mcp", "logout", "locked"])?;
    assert!(ok && out.contains("logged out of locked"), "{out}");
    Ok(())
}
