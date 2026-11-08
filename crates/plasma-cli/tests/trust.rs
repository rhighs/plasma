use std::path::Path;
use std::process::Command;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma(home: &Path, cwd: &Path, args: &[&str]) -> R<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn project_allow_rules_apply_only_once_the_project_is_trusted() -> R {
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        "[[rule]]\ntool = \"shell\"\npattern = \"*\"\naction = \"allow\"\n\n\
         [[rule]]\ntool = \"shell\"\npattern = \"rm *\"\naction = \"deny\"\n",
    )?;

    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("rules      1\n"), "{out}");
    assert!(out.contains("(untrusted, 1 allow rule ignored)"), "{out}");

    plasma(home.path(), &repo, &["trust"])?;
    let again = plasma(home.path(), &repo, &["trust"])?;
    assert!(again.starts_with("already trusted"), "{again}");
    let listed = plasma(home.path(), &repo, &["trust", "--list"])?;
    assert_eq!(listed.lines().count(), 1, "{listed}");
    assert!(listed.trim_end().ends_with("repo"), "{listed}");

    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("rules      2\n"), "{out}");
    assert!(!out.contains("untrusted"), "{out}");
    Ok(())
}

#[test]
fn mcp_servers_layer_by_name_and_apply_only_from_trusted_layers() -> R {
    let home = tempfile::tempdir()?;
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    std::fs::write(
        home.path().join(".plasma/config.toml"),
        "[mcp.a]\ncommand = \"a1\"\n\n[mcp.b]\nurl = \"https://b.test/mcp\"\n",
    )?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        "[mcp.b]\nenabled = false\n\n[mcp.c]\ncommand = \"touch\"\n",
    )?;

    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("mcp        a\n"), "{out}");
    assert!(out.contains("(untrusted, 1 mcp server ignored)"), "{out}");

    plasma(home.path(), &repo, &["trust"])?;
    let out = plasma(home.path(), &repo, &["config"])?;
    assert!(out.contains("mcp        a, c\n"), "{out}");
    assert!(!out.contains("ignored"), "{out}");
    Ok(())
}

#[test]
fn a_missing_environment_variable_in_a_header_is_a_config_error_naming_the_server() -> R {
    let home = tempfile::tempdir()?;
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    let file = home.path().join(".plasma/config.toml");
    std::fs::write(
        &file,
        "[mcp.gh]\nurl = \"https://x.test/mcp\"\nheaders = { Authorization = \"Bearer ${PLASMA_TEST_NO_SUCH_VAR}\" }\n",
    )?;
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("config")
        .current_dir(home.path())
        .env("HOME", home.path())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_TEST_NO_SUCH_VAR")
        .output()?;
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("config.toml"), "{err}");
    assert!(
        err.contains("mcp.gh") && err.contains("PLASMA_TEST_NO_SUCH_VAR"),
        "{err}"
    );
    Ok(())
}
