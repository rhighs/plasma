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
