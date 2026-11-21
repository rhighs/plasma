use std::path::Path;
use std::process::{Command, Output};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn config(home: &Path) -> R<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("config")
        .current_dir(home)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .output()?)
}

fn line(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.starts_with("agents "))
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn the_subagent_cap_is_unlimited_until_set_and_must_be_positive() -> R {
    let home = tempfile::tempdir()?;
    assert_eq!(line(&config(home.path())?), "agents     unlimited");
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    let file = home.path().join(".plasma/config.toml");
    std::fs::write(&file, "[agents]\nmax_concurrent = 4\n")?;
    assert_eq!(
        line(&config(home.path())?),
        "agents     at most 4 subagents at once"
    );
    std::fs::write(&file, "[agents]\nmax_concurrent = 0\n")?;
    let out = config(home.path())?;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("agents.max_concurrent"));
    Ok(())
}
