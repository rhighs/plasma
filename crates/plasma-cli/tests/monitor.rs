use std::process::Command;

#[test]
fn monitor_is_not_a_user_command() -> Result<(), Box<dyn std::error::Error>> {
    let home = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(["monitor", "list"])
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown argument `monitor`"));
    assert_eq!(std::fs::read_dir(home.path())?.count(), 0);
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn private_worker_leaves_a_ping_without_starting_a_session()
-> Result<(), Box<dyn std::error::Error>> {
    let home = tempfile::tempdir()?;
    let data = home.path().join("data");
    let base = data.join("plasma");
    let dir = base.join("monitors/ses_owner/health");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("job.json"),
        serde_json::to_vec(
            &serde_json::json!({"program":"/bin/echo", "args":["test ready"], "dir":home.path(), "path":null}),
        )?,
    )?;
    std::fs::write(dir.join("status.json"), r#"{"detail":""}"#)?;
    let tick = || {
        Command::new(env!("CARGO_BIN_EXE_plasma"))
            .args(["_monitor-tick", "ses_owner", "health"])
            .env_clear()
            .env("HOME", home.path())
            .env("XDG_DATA_HOME", &data)
            .output()
    };
    let ran = tick()?;
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let pending = std::fs::read(dir.join("pending.json"))?;
    let notice: serde_json::Value = serde_json::from_slice(&pending)?;
    assert_eq!(notice["detail"], "test ready");
    assert!(tick()?.status.success());
    assert_eq!(std::fs::read(dir.join("pending.json"))?, pending);
    assert_eq!(std::fs::read_dir(base)?.count(), 1);
    Ok(())
}
