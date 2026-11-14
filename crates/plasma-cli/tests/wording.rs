use std::path::Path;
use std::process::{Command, Output};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma(home: &Path, cwd: &Path, args: &[&str]) -> R<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .output()?)
}

#[test]
fn wording_can_be_set_inspected_and_overridden_without_accepting_typos() -> R {
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    for (key, value) in [("wording.register", "formal"), ("wording.detail", "normal")] {
        let out = plasma(home.path(), &repo, &["config", "set", key, value])?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let file = home.path().join(".plasma/config.toml");
    let before = std::fs::read_to_string(&file)?;
    let bad = plasma(
        home.path(),
        &repo,
        &["config", "set", "wording.detail", "shrot"],
    )?;
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("shrot"));
    assert_eq!(std::fs::read_to_string(&file)?, before);
    std::fs::write(
        repo.join(".plasma/config.toml"),
        "[wording]\ndetail = \"short\"\n",
    )?;
    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout)?;
    assert!(text.contains("formal, short"), "{text}");
    let out = plasma(home.path(), &repo, &["config", "--prompt"])?;
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout)?;
    assert!(text.contains("# Wording"), "{text}");
    assert!(text.contains("professional, measured"), "{text}");
    assert!(text.contains("at most 3 short sentences"), "{text}");
    Ok(())
}
