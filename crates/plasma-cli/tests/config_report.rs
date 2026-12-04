use std::path::Path;
use std::process::Command;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma(home: &Path, args: &[&str], vars: &[(&str, &str)]) -> R<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .envs(vars.iter().copied())
        .output()?;
    assert!(out.status.success(), "{out:?}");
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn config_set_preserves_multiline_values_that_look_like_settings() -> R {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    std::fs::create_dir(home.join(".plasma"))?;
    let file = home.join(".plasma/config.toml");
    let seed = "image_model = \"\"\"\nmodel = \"alpha/beta\"\n\"\"\"\n[mcp.demo]\ncommand = 'fake'\nargs = ['''\n[update]\nchannel = \"dev\"\n''']\n";
    std::fs::write(&file, seed)?;
    let before: toml::Table = toml::from_str(seed)?;
    for (key, val) in [("model", "openai/gpt-5"), ("update.channel", "stable")] {
        plasma(home, &["config", "set", key, val], &[])?;
        assert_eq!(plasma(home, &["config", "get", key], &[])?.trim(), val);
    }
    let after: toml::Table = toml::from_str(&std::fs::read_to_string(file)?)?;
    assert_eq!(after["image_model"], before["image_model"]);
    assert_eq!(after["mcp"], before["mcp"]);
    Ok(())
}

#[test]
fn doctor_distinguishes_broken_anthropic_login_from_missing_and_usable_keys() -> R {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let creds = home.join("data/plasma/credentials");
    std::fs::create_dir_all(&creds)?;
    let row = |vars: &[(&str, &str)]| -> R<String> {
        let report = plasma(home, &["doctor"], vars)?;
        assert!(!report.contains("secret-marker"), "{report}");
        Ok(report
            .lines()
            .find(|line| line.trim_start().starts_with("anthropic "))
            .ok_or("missing provider row")?
            .to_owned())
    };
    assert!(row(&[])?.contains("no key"));
    std::fs::write(creds.join("anthropic.toml"), "secret-marker = [")?;
    let broken = row(&[])?;
    for expected in [
        "anthropic.toml",
        "invalid credential TOML",
        "plasma login anthropic",
    ] {
        assert!(broken.contains(expected), "{broken}");
    }
    assert!(row(&[("ANTHROPIC_API_KEY", "env-key")])?.contains("key present"));
    std::fs::write(creds.join("anthropic"), "file-key")?;
    assert!(row(&[])?.contains("key present"));
    Ok(())
}

#[tokio::test]
async fn reports_match_the_new_session_model_after_restart() -> R {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let data = home.join("data/plasma");
    let creds = data.join("credentials");
    std::fs::create_dir_all(&creds)?;
    std::fs::write(creds.join("openai"), "test-key")?;
    let cfg = || plasma_kernel::Config::new(plasma_provider::builtins(), creds.clone());
    let kernel = plasma_kernel::Kernel::open(&data, cfg())?;
    kernel
        .select_model(Some("openai/gpt-5.4"), Some("high"))
        .await?;
    kernel.shutdown().await;
    drop(kernel);
    let kernel = plasma_kernel::Kernel::open(&data, cfg())?;
    let sid = kernel.create(Default::default()).await?;
    let session = kernel
        .reader()
        .await?
        .session(&sid)?
        .val
        .ok_or("missing session")?;
    let effective = session.model.ok_or("no session model")?;
    kernel.shutdown().await;
    assert_eq!(effective, "openai/gpt-5.4#high");
    for cmd in ["config", "doctor"] {
        for (vars, configured) in [
            (vec![], "none"),
            (vec![("PLASMA_MODEL", "openai/gpt-5")], "openai/gpt-5"),
        ] {
            let report = plasma(home, &[cmd], &vars)?;
            for (label, value) in [("model", effective.as_str()), ("configured", configured)] {
                assert!(
                    report
                        .lines()
                        .any(|line| line.split_whitespace().eq([label, value])),
                    "{report}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn sandbox_image_default_can_be_set_and_cleared_without_docker() -> R {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let key = "sandbox.image";
    let image = "registry.example:5000/dev/rust:1.4";
    plasma(home, &["config", "set", key, image], &[])?;
    assert_eq!(plasma(home, &["config", "get", key], &[])?.trim(), image);
    plasma(home, &["config", "unset", key], &[])?;
    assert_eq!(
        plasma(home, &["config", "get", key], &[])?.trim(),
        "(unset)"
    );
    Ok(())
}

#[test]
fn resource_governor_config_sets_validates_reports_and_blocks_project_override() -> R {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    for (key, val, want) in [
        ("resources.enabled", "true", "true"),
        ("resources.host.memory", "75%", "75%"),
        ("resources.host.cpu", "80%", "80%"),
        ("resources.sandbox.memory", "8GiB", "8GiB"),
        ("resources.sandbox.cpu", "4", "4"),
        ("resources.sandbox.max_processes", "256", "256"),
    ] {
        plasma(home, &["config", "set", key, val], &[])?;
        assert_eq!(plasma(home, &["config", "get", key], &[])?.trim(), want);
    }
    let report = plasma(home, &["config"], &[])?;
    assert!(
        report.lines().any(|l| l.starts_with("resources ")
            && l.contains("on (host 75% mem, 80% cpu; sandbox 8GiB mem, 4 cpu)")),
        "{report}"
    );

    let bad = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(["config", "set", "resources.host.memory", "5%"])
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .output()?;
    assert!(!bad.status.success());

    let proj = home.join("proj");
    std::fs::create_dir_all(proj.join(".plasma"))?;
    std::fs::write(
        proj.join(".plasma/config.toml"),
        "[resources]\nenabled = false\n",
    )?;
    let proj_err = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(["config"])
        .current_dir(&proj)
        .env_clear()
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .output()?;
    assert!(!proj_err.status.success());
    assert!(
        String::from_utf8_lossy(&proj_err.stderr).contains("[resources] is only allowed in"),
        "{}",
        String::from_utf8_lossy(&proj_err.stderr)
    );
    Ok(())
}
