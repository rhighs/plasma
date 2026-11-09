use std::path::Path;
use std::process::{Command, Output};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma(home: &Path, args: &[&str], env: &[(&str, &str)]) -> R<Output> {
    let mut c = Command::new(env!("CARGO_BIN_EXE_plasma"));
    c.args(args)
        .current_dir(home)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .env_remove("EXA_API_KEY")
        .env_remove("BRAVE_API_KEY");
    for (k, v) in env {
        c.env(k, v);
    }
    Ok(c.output()?)
}

fn web_line(home: &Path, env: &[(&str, &str)]) -> R<String> {
    let out = plasma(home, &["config"], env)?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout)?;
    Ok(text
        .lines()
        .find(|l| l.starts_with("web "))
        .unwrap_or_default()
        .to_owned())
}

fn config(home: &Path, text: &str) -> R {
    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(home.join(".plasma/config.toml"), text)?;
    Ok(())
}

#[test]
fn web_search_is_on_by_default_with_no_key() -> R {
    let home = tempfile::tempdir()?;
    assert_eq!(
        web_line(home.path(), &[])?,
        "web        web_fetch on; web_search exa (keyless)"
    );
    assert_eq!(
        web_line(home.path(), &[("EXA_API_KEY", "k")])?,
        "web        web_fetch on; web_search exa"
    );
    Ok(())
}

#[test]
fn doctor_shows_the_same_web_line() -> R {
    let home = tempfile::tempdir()?;
    let out = plasma(home.path(), &["doctor"], &[])?;
    let text = String::from_utf8(out.stdout)?;
    assert!(
        text.contains("web        web_fetch on; web_search exa (keyless)\n"),
        "{text}"
    );
    Ok(())
}

#[test]
fn a_configured_provider_replaces_the_default_and_none_turns_search_off() -> R {
    let home = tempfile::tempdir()?;
    config(home.path(), "[web.search]\nprovider = \"none\"\n")?;
    assert_eq!(
        web_line(home.path(), &[])?,
        "web        web_fetch on; web_search off"
    );
    config(
        home.path(),
        "[web.search]\nprovider = \"brave\"\nkey_env = \"BRAVE_API_KEY\"\n",
    )?;
    assert_eq!(
        web_line(home.path(), &[("BRAVE_API_KEY", "k")])?,
        "web        web_fetch on; web_search brave"
    );
    config(
        home.path(),
        "[web.search]\nprovider = \"searxng\"\nurl = \"http://localhost:8080\"\n",
    )?;
    assert_eq!(
        web_line(home.path(), &[])?,
        "web        web_fetch on; web_search searxng"
    );
    config(home.path(), "[web.search]\nprovider = \"exa\"\n")?;
    assert_eq!(
        web_line(home.path(), &[])?,
        "web        web_fetch on; web_search exa (keyless)"
    );
    Ok(())
}

#[test]
fn bad_search_config_fails_at_startup_naming_the_file() -> R {
    let home = tempfile::tempdir()?;
    config(home.path(), "[web.search]\nprovider = \"bing\"\n")?;
    let out = plasma(home.path(), &["config"], &[])?;
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("unknown provider `bing`")
            && err.contains("exa, brave, tavily, searxng or none"),
        "{err}"
    );
    config(home.path(), "[web.search]\nprovider = \"brave\"\n")?;
    let out = plasma(home.path(), &["config"], &[])?;
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("brave needs a key"), "{err}");
    Ok(())
}
