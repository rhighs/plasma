mod common;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma(env: &common::TestEnv, args: &[&str], vars: &[(&str, &str)]) -> R<String> {
    let out = env
        .cmd()
        .args(args)
        .current_dir(env.home())
        .envs(vars.iter().copied())
        .output()?;
    assert!(out.status.success(), "{out:?}");
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn config_set_preserves_multiline_values_that_look_like_settings() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    std::fs::create_dir(home.join(".plasma"))?;
    let file = home.join(".plasma/config.toml");
    let seed = "image_model = \"\"\"\nmodel = \"alpha/beta\"\n\"\"\"\n[mcp.demo]\ncommand = 'fake'\nargs = ['''\n[web.search]\nprovider = \"brave\"\n''']\n";
    std::fs::write(&file, seed)?;
    let before: toml::Table = toml::from_str(seed)?;
    for (key, val) in [("model", "openai/gpt-5"), ("web.search.provider", "none")] {
        plasma(&env, &["config", "set", key, val], &[])?;
        assert_eq!(plasma(&env, &["config", "get", key], &[])?.trim(), val);
    }
    let after: toml::Table = toml::from_str(&std::fs::read_to_string(file)?)?;
    assert_eq!(after["image_model"], before["image_model"]);
    assert_eq!(after["mcp"], before["mcp"]);
    Ok(())
}

#[test]
fn legacy_global_update_table_still_loads() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    std::fs::create_dir(home.join(".plasma"))?;
    std::fs::write(
        home.join(".plasma/config.toml"),
        "model = \"openai/gpt-5\"\n[update]\nchannel = \"dev\"\n",
    )?;
    let report = plasma(&env, &["config"], &[])?;
    assert!(report.contains("openai/gpt-5"), "{report}");
    Ok(())
}

#[test]
fn old_subscription_logins_are_ignored_and_a_chatgpt_model_is_an_unknown_provider() -> R {
    let env = common::TestEnv::new()?;
    let creds = env.home().join("data/plasma/credentials");
    std::fs::create_dir_all(&creds)?;
    for name in ["anthropic.toml", "chatgpt.toml"] {
        std::fs::write(creds.join(name), "secret-marker = [")?;
    }
    let doctor = |vars: &[(&str, &str)], ok: bool| -> R<String> {
        let out = env
            .cmd()
            .arg("doctor")
            .current_dir(env.home())
            .envs(vars.iter().copied())
            .output()?;
        assert_eq!(out.status.success(), ok, "{out:?}");
        Ok(String::from_utf8(out.stdout)?)
    };
    let anthropic = |report: &str| -> R<String> {
        Ok(report
            .lines()
            .find(|line| line.trim_start().starts_with("anthropic "))
            .ok_or("missing provider row")?
            .to_owned())
    };
    let report = doctor(&[], true)?;
    assert!(!report.contains("secret-marker"), "{report}");
    assert!(!report.contains("chatgpt"), "{report}");
    assert!(anthropic(&report)?.contains("no key"), "{report}");
    let report = doctor(&[("ANTHROPIC_API_KEY", "env-key")], true)?;
    assert!(anthropic(&report)?.contains("key present"), "{report}");
    std::fs::write(creds.join("anthropic"), "file-key")?;
    let report = doctor(&[], true)?;
    assert!(anthropic(&report)?.contains("key present"), "{report}");

    let report = doctor(&[("PLASMA_MODEL", "chatgpt/gpt-6-astra")], false)?;
    assert!(report.contains("unknown provider `chatgpt`"), "{report}");

    plasma(&env, &["logout", "chatgpt"], &[])?;
    assert!(!creds.join("chatgpt.toml").exists());
    assert!(creds.join("anthropic.toml").exists());
    assert!(creds.join("anthropic").exists());
    Ok(())
}

#[tokio::test]
async fn reports_match_the_new_session_model_after_restart() -> R {
    let env = common::TestEnv::new()?;
    let data = env.home().join("data/plasma");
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
            let report = plasma(&env, &[cmd], &vars)?;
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
    let env = common::TestEnv::new()?;
    let key = "sandbox.image";
    let image = "registry.example:5000/dev/rust:1.4";
    plasma(&env, &["config", "set", key, image], &[])?;
    assert_eq!(plasma(&env, &["config", "get", key], &[])?.trim(), image);
    plasma(&env, &["config", "unset", key], &[])?;
    assert_eq!(
        plasma(&env, &["config", "get", key], &[])?.trim(),
        "(unset)"
    );
    Ok(())
}

#[test]
fn resource_governor_config_sets_validates_reports_and_blocks_project_override() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    for (key, val, want) in [
        ("resources.enabled", "true", "true"),
        ("resources.host.memory", "75%", "75%"),
        ("resources.host.cpu", "80%", "80%"),
        ("resources.sandbox.memory", "8GiB", "8GiB"),
        ("resources.sandbox.cpu", "4", "4"),
        ("resources.sandbox.max_processes", "256", "256"),
    ] {
        plasma(&env, &["config", "set", key, val], &[])?;
        assert_eq!(plasma(&env, &["config", "get", key], &[])?.trim(), want);
    }
    for cmd in ["config", "doctor"] {
        let report = plasma(&env, &[cmd], &[])?;
        assert!(
            report.lines().any(|l| l.starts_with("resources ")
                && l.contains("on (host 75% mem, 80% cpu; sandbox 8GiB mem, 4 cpu)")),
            "{cmd}: {report}"
        );
    }

    let bad = env
        .cmd()
        .args(["config", "set", "resources.host.memory", "5%"])
        .current_dir(home)
        .output()?;
    assert!(!bad.status.success());

    let bad_arg = env
        .cmd()
        .args(["config", "bogus"])
        .current_dir(home)
        .output()?;
    assert!(!bad_arg.status.success());
    let bad_arg_err = String::from_utf8_lossy(&bad_arg.stderr);
    assert!(
        bad_arg_err.contains("see `plasma config --help`"),
        "{bad_arg_err}"
    );

    let bad_val = env
        .cmd()
        .args(["config", "set", "image_model", "no-slash"])
        .current_dir(home)
        .output()?;
    assert!(!bad_val.status.success());
    let bad_val_err = String::from_utf8_lossy(&bad_val.stderr);
    assert!(
        bad_val_err.contains("invalid value (not saved):"),
        "{bad_val_err}"
    );

    plasma(&env, &["config", "set", "model", "openai/gpt-5"], &[])?;
    let file = home.join(".plasma/config.toml");
    let saved = std::fs::read_to_string(&file)?;
    let bad_model = env
        .cmd()
        .args(["config", "set", "model", "noslash"])
        .current_dir(home)
        .output()?;
    assert!(!bad_model.status.success());
    let bad_model_err = String::from_utf8_lossy(&bad_model.stderr);
    assert!(
        bad_model_err.contains("invalid value (not saved):")
            && bad_model_err.contains("model must be <provider>/<model>"),
        "{bad_model_err}"
    );
    assert_eq!(std::fs::read_to_string(&file)?, saved);
    assert_eq!(
        plasma(&env, &["config", "get", "model"], &[])?.trim(),
        "openai/gpt-5"
    );

    let proj = home.join("proj");
    std::fs::create_dir_all(proj.join(".plasma"))?;
    std::fs::write(
        proj.join(".plasma/config.toml"),
        "[resources]\nenabled = false\n",
    )?;
    let proj_err = env.cmd().args(["config"]).current_dir(&proj).output()?;
    assert!(!proj_err.status.success());
    assert!(
        String::from_utf8_lossy(&proj_err.stderr).contains("[resources] is only allowed in"),
        "{}",
        String::from_utf8_lossy(&proj_err.stderr)
    );
    Ok(())
}

#[test]
fn config_host_resources_reads_replaces_and_unsets_flat_resources_keys() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    std::fs::create_dir_all(home.join(".plasma"))?;
    let cfg = home.join(".plasma/config.toml");
    std::fs::write(
        &cfg,
        "[resources]\nenabled = true\nmemory = \"60%\"\ncpu = \"70%\"\nmax_processes = 128\n",
    )?;
    assert_eq!(
        plasma(&env, &["config", "get", "resources.host.memory"], &[])?.trim(),
        "60%"
    );
    assert_eq!(
        plasma(&env, &["config", "get", "resources.host.cpu"], &[])?.trim(),
        "70%"
    );
    assert_eq!(
        plasma(
            &env,
            &["config", "get", "resources.host.max_processes"],
            &[]
        )?
        .trim(),
        "128"
    );

    plasma(
        &env,
        &["config", "set", "resources.host.memory", "80%"],
        &[],
    )?;
    let saved: toml::Table = toml::from_str(&std::fs::read_to_string(&cfg)?)?;
    assert!(
        saved["resources"]
            .as_table()
            .and_then(|t| t.get("memory"))
            .is_none()
    );
    assert_eq!(
        plasma(&env, &["config", "get", "resources.host.memory"], &[])?.trim(),
        "80%"
    );

    plasma(&env, &["config", "unset", "resources.host.cpu"], &[])?;
    assert_eq!(
        plasma(&env, &["config", "get", "resources.host.cpu"], &[])?.trim(),
        "(unset)"
    );
    Ok(())
}

#[test]
fn config_set_allows_missing_search_env_and_staged_searxng_setup() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(
        home.join(".plasma/config.toml"),
        "[web.search]\nprovider = \"brave\"\nkey_env = \"BRAVE_API_KEY\"\n",
    )?;
    plasma(&env, &["config", "set", "model", "openai/gpt-5"], &[])?;
    assert_eq!(
        plasma(&env, &["config", "get", "model"], &[])?.trim(),
        "openai/gpt-5"
    );

    plasma(
        &env,
        &["config", "set", "web.search.provider", "searxng"],
        &[],
    )?;
    assert_eq!(
        plasma(&env, &["config", "get", "web.search.provider"], &[])?.trim(),
        "searxng"
    );
    plasma(
        &env,
        &["config", "set", "web.search.url", "http://localhost:8080"],
        &[],
    )?;
    assert_eq!(
        plasma(&env, &["config", "get", "web.search.url"], &[])?.trim(),
        "http://localhost:8080"
    );

    let bad_provider = env
        .cmd()
        .args(["config", "set", "web.search.provider", "bogus"])
        .current_dir(home)
        .output()?;
    assert!(!bad_provider.status.success());

    let bad_url = env
        .cmd()
        .args(["config", "set", "web.search.url", "ftp://localhost:8080"])
        .current_dir(home)
        .output()?;
    assert!(!bad_url.status.success());
    Ok(())
}

#[cfg(unix)]
#[test]
fn sandbox_missing_id_reports_friendly_error_when_sandboxes_dir_absent() -> R {
    let env = common::TestEnv::new()?;
    let id = "00000000-0000-4000-8000-000000000001";
    let out = env
        .cmd()
        .args(["sandbox", "status", id])
        .current_dir(env.home())
        .output()?;
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!(
            "no sandbox found with ID {id}; see `plasma sandbox list`"
        )),
        "{stderr}"
    );
    Ok(())
}
