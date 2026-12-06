mod common;

use std::fs;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn mcp(env: &common::TestEnv, args: &[&str]) -> R<String> {
    let out = env
        .cmd()
        .arg("mcp")
        .args(args)
        .current_dir(env.home())
        .output()?;
    assert!(out.status.success(), "{args:?}: {out:?}");
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn add_saves_literal_help_arguments() -> R {
    let env = common::TestEnv::new()?;
    mcp(
        &env,
        &[
            "add",
            "demo",
            "--command",
            "echo",
            "--arg",
            "--help",
            "--arg",
            "-h",
        ],
    )?;
    let cfg: toml::Table =
        toml::from_str(&fs::read_to_string(env.home().join(".plasma/config.toml"))?)?;
    let args = cfg["mcp"]["demo"]["args"]
        .as_array()
        .ok_or("expected args")?;
    assert_eq!(
        args.iter()
            .filter_map(toml::Value::as_str)
            .collect::<Vec<_>>(),
        ["--help", "-h"]
    );
    Ok(())
}

#[test]
fn import_considers_only_selected_source_for_name_conflicts() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    fs::create_dir_all(home.join(".codex"))?;
    fs::write(
        home.join(".codex/config.toml"),
        "[mcp_servers.docs]\ncommand = \"echo\"\n",
    )?;
    fs::create_dir_all(home.join("config/opencode"))?;
    fs::write(
        home.join("config/opencode/opencode.json"),
        r#"{"mcp":{"docs":{"type":"local","command":["cat"]}}}"#,
    )?;

    let preview = mcp(&env, &["import", "--from", "opencode"])?;
    assert!(
        preview
            .lines()
            .any(|l| l.starts_with("new ") && l.contains("opencode") && l.contains("docs")),
        "{preview}"
    );
    assert!(!preview.contains("codex"), "{preview}");
    assert!(!home.join(".plasma/config.toml").exists());
    mcp(&env, &["import", "--from", "opencode", "--yes"])?;
    let skipped_preview = mcp(&env, &["import", "--from", "codex"])?;
    assert!(
        skipped_preview.contains("all discovered MCP servers are already configured"),
        "{skipped_preview}"
    );
    assert!(!skipped_preview.contains("--yes"), "{skipped_preview}");
    let skipped = mcp(&env, &["import", "--from", "codex", "--yes"])?;
    assert!(skipped.contains("already configured"), "{skipped}");
    let servers: Vec<serde_json::Value> = serde_json::from_str(&mcp(&env, &["list", "--json"])?)?;
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0]["name"], "docs");
    assert_eq!(servers[0]["transport"], "stdio cat");
    Ok(())
}

#[test]
fn import_names_selected_source_when_nothing_is_found() -> R {
    let env = common::TestEnv::new()?;
    let out = mcp(&env, &["import", "--from", "codex"])?;
    assert!(out.contains("no MCP servers found in codex"), "{out}");
    let out = mcp(&env, &["import", "--from", "opencode"])?;
    assert!(out.contains("no MCP servers found in opencode"), "{out}");
    let out = mcp(&env, &["import"])?;
    assert!(
        out.contains("no MCP servers found in Codex or opencode"),
        "{out}"
    );
    Ok(())
}

#[test]
fn disabled_servers_keep_short_transport_labels_in_mcp_list() -> R {
    let env = common::TestEnv::new()?;
    mcp(
        &env,
        &["add", "local", "--command", "/usr/local/bin/my-mcp"],
    )?;
    mcp(
        &env,
        &[
            "add",
            "remote",
            "--url",
            "https://user:pass@api.example.com:8443/mcp?token=secret",
        ],
    )?;
    mcp(&env, &["disable", "local"])?;
    mcp(&env, &["disable", "remote"])?;
    let rows: Vec<serde_json::Value> = serde_json::from_str(&mcp(&env, &["list", "--json"])?)?;
    let row = |name: &str| rows.iter().find(|r| r["name"] == name);
    assert_eq!(
        row("local").map(|r| &r["state"]),
        Some(&serde_json::json!("disabled"))
    );
    assert_eq!(
        row("local").map(|r| &r["transport"]),
        Some(&serde_json::json!("stdio my-mcp"))
    );
    assert_eq!(
        row("remote").map(|r| &r["state"]),
        Some(&serde_json::json!("disabled"))
    );
    assert_eq!(
        row("remote").map(|r| &r["transport"]),
        Some(&serde_json::json!("api.example.com:8443"))
    );
    Ok(())
}
