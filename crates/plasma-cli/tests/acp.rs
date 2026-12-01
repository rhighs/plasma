//! End-to-end smoke test for the `plasma acp` subcommand over real stdio pipes.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[test]
fn plasma_acp_speaks_v2_on_stdio_and_exits_cleanly_on_eof() -> R {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&home)?;
    std::fs::create_dir_all(&work)?;

    let mut child = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(["acp", "--dir"])
        .arg(&work)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut stdin = child.stdin.take().ok_or("missing child stdin")?;
    let stdout = child.stdout.take().ok_or("missing child stdout")?;
    let mut reader = BufReader::new(stdout);

    // 1. Initialize v1 -> -32022.
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "info": { "name": "cli-test", "version": "1.0.0" }
            }
        })
    )?;
    stdin.flush()?;

    let mut line = String::new();
    reader.read_line(&mut line)?;
    let v1: Value = serde_json::from_str(&line)?;
    assert_eq!(v1["id"], 1);
    assert_eq!(v1["error"]["code"], -32022);

    // 2. Initialize v2 -> succeeds with protocolVersion: 2.
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {
                "protocolVersion": 2,
                "info": { "name": "cli-test", "version": "1.0.0" }
            }
        })
    )?;
    stdin.flush()?;

    line.clear();
    reader.read_line(&mut line)?;
    let v2: Value = serde_json::from_str(&line)?;
    assert_eq!(v2["id"], 2);
    assert_eq!(v2["result"]["protocolVersion"], 2);
    assert_eq!(v2["result"]["info"]["name"], "plasma");

    // 3. Create session in work dir.
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "session/new",
            "params": { "cwd": work }
        })
    )?;
    stdin.flush()?;

    line.clear();
    reader.read_line(&mut line)?;
    let created: Value = serde_json::from_str(&line)?;
    assert_eq!(created["id"], 3);
    assert!(created["result"]["sessionId"].as_str().is_some_and(|s| !s.is_empty()));

    // Closing stdin MUST end the foreground ACP process cleanly with exit status 0.
    drop(stdin);
    let status = child.wait()?;
    assert!(status.success(), "plasma acp exited with {status:?}");
    Ok(())
}
