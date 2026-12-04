use std::fs;
use std::path::Path;
use std::process::Command;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn mcp(home: &Path, args: &[&str]) -> R<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("mcp")
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .output()?;
    assert!(out.status.success(), "{args:?}: {out:?}");
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn add_saves_literal_help_arguments() -> R {
    let home = tempfile::tempdir()?;
    mcp(
        home.path(),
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
    let cfg: toml::Table = toml::from_str(&fs::read_to_string(
        home.path().join(".plasma/config.toml"),
    )?)?;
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
    let temp = tempfile::tempdir()?;
    let home = temp.path();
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

    let preview = mcp(home, &["import", "--from", "opencode"])?;
    assert!(
        preview
            .lines()
            .any(|l| l.starts_with("new ") && l.contains("opencode") && l.contains("docs")),
        "{preview}"
    );
    assert!(!preview.contains("codex"), "{preview}");
    assert!(!home.join(".plasma/config.toml").exists());
    mcp(home, &["import", "--from", "opencode", "--yes"])?;
    let skipped_preview = mcp(home, &["import", "--from", "codex"])?;
    assert!(
        skipped_preview.contains("all discovered MCP servers are already configured"),
        "{skipped_preview}"
    );
    assert!(!skipped_preview.contains("--yes"), "{skipped_preview}");
    let skipped = mcp(home, &["import", "--from", "codex", "--yes"])?;
    assert!(skipped.contains("already configured"), "{skipped}");
    let servers: Vec<serde_json::Value> = serde_json::from_str(&mcp(home, &["list", "--json"])?)?;
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0]["name"], "docs");
    assert_eq!(servers[0]["transport"], "stdio cat");
    Ok(())
}

#[test]
fn import_names_selected_source_when_nothing_is_found() -> R {
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    let out = mcp(home, &["import", "--from", "codex"])?;
    assert!(out.contains("no MCP servers found in codex"), "{out}");
    let out = mcp(home, &["import", "--from", "opencode"])?;
    assert!(out.contains("no MCP servers found in opencode"), "{out}");
    let out = mcp(home, &["import"])?;
    assert!(
        out.contains("no MCP servers found in Codex or opencode"),
        "{out}"
    );
    Ok(())
}
