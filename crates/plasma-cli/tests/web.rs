use std::path::Path;
use std::process::Command;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn web_line(home: &Path) -> R<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("config")
        .current_dir(home)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .env_remove("EXA_API_KEY")
        .output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?
        .lines()
        .find(|l| l.starts_with("web "))
        .unwrap_or_default()
        .to_owned())
}

#[test]
fn web_search_is_on_by_default_and_none_turns_it_off() -> R {
    let home = tempfile::tempdir()?;
    assert_eq!(
        web_line(home.path())?,
        "web        web_fetch on; web_search exa (keyless)"
    );
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    std::fs::write(
        home.path().join(".plasma/config.toml"),
        "[web.search]\nprovider = \"none\"\n",
    )?;
    assert_eq!(
        web_line(home.path())?,
        "web        web_fetch on; web_search off"
    );
    Ok(())
}
