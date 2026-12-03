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
