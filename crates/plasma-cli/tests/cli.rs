mod common;

use std::process::{Command, Output};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn config(env: &common::TestEnv) -> R<Output> {
    Ok(env.cmd().arg("config").current_dir(env.home()).output()?)
}

fn line_starting_with(out: &Output, prefix: &str) -> String {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.starts_with(prefix))
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn development_version_tracks_the_commit() -> R {
    let env = common::TestEnv::new()?;
    let out = env.cmd().arg("--version").output()?;
    assert!(out.status.success());
    let got = String::from_utf8(out.stdout)?.trim().to_owned();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let git = |args: &[&str]| -> R<String> {
        let out = Command::new("git").args(args).current_dir(&root).output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
        }
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    };
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("v{version}");
    let tagged = git(&["tag", "--points-at", "HEAD"])?
        .lines()
        .any(|candidate| candidate == tag);
    let want = if tagged {
        format!("plasma {version}")
    } else {
        let count = git(&["rev-list", "--count", "HEAD"])?;
        let commit = git(&["rev-parse", "--short=10", "HEAD"])?;
        format!("plasma {version}-dev.{count}+{commit}")
    };
    assert_eq!(got, want);
    Ok(())
}

#[test]
fn the_subagent_cap_is_unlimited_until_set_and_must_be_positive() -> R {
    let env = common::TestEnv::new()?;
    assert_eq!(
        line_starting_with(&config(&env)?, "agents "),
        "agents     unlimited"
    );
    std::fs::create_dir_all(env.home().join(".plasma"))?;
    let file = env.home().join(".plasma/config.toml");
    std::fs::write(&file, "[agents]\nmax_concurrent = 4\n")?;
    assert_eq!(
        line_starting_with(&config(&env)?, "agents "),
        "agents     at most 4 subagents at once"
    );
    std::fs::write(&file, "[agents]\nmax_concurrent = 0\n")?;
    let out = config(&env)?;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("agents.max_concurrent"));
    Ok(())
}

#[test]
fn web_search_is_on_by_default_and_none_turns_it_off() -> R {
    let env = common::TestEnv::new()?;
    let out = config(&env)?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        line_starting_with(&out, "web "),
        "web        web_fetch on; web_search exa (keyless)"
    );
    std::fs::create_dir_all(env.home().join(".plasma"))?;
    std::fs::write(
        env.home().join(".plasma/config.toml"),
        "[web.search]\nprovider = \"none\"\n",
    )?;
    let out = config(&env)?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        line_starting_with(&out, "web "),
        "web        web_fetch on; web_search off"
    );
    Ok(())
}

#[test]
fn monitor_is_not_a_user_command() -> R {
    let env = common::TestEnv::new()?;
    let output = env.cmd().args(["monitor", "list"]).output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown argument `monitor`"));
    assert_eq!(std::fs::read_dir(env.home())?.count(), 0);
    Ok(())
}

#[test]
fn login_stores_an_api_key_for_a_known_provider_only() -> R {
    use std::io::Write;
    use std::process::Stdio;

    let env = common::TestEnv::new()?;
    for (args, want) in [
        (&["login"][..], "usage: plasma login <provider>"),
        (
            &["login", "anthropic", "--key"],
            "usage: plasma login <provider>",
        ),
        (&["login", "chatgpt"], "no provider named chatgpt"),
    ] {
        let out = env.cmd().args(args).current_dir(env.home()).output()?;
        assert!(!out.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(want), "{args:?}: {stderr}");
    }

    let mut child = env
        .cmd()
        .args(["login", "anthropic"])
        .current_dir(env.home())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "sk-ant-test-key")?;
    }
    let out = child.wait_with_output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let saved = std::fs::read_to_string(env.home().join("data/plasma/credentials/anthropic"))?;
    assert_eq!(saved.trim(), "sk-ant-test-key");
    Ok(())
}

#[test]
fn a_closed_stdout_ends_one_shot_commands_quietly() -> R {
    let env = common::TestEnv::new()?;
    for args in [
        &["--help"][..],
        &["--version"],
        &["config"],
        &["config", "path"],
        &["doctor"],
        &["mcp", "list"],
    ] {
        let out = env
            .cmd()
            .args(args)
            .current_dir(env.home())
            .stdout(std::io::pipe()?.1)
            .output()?;
        assert_eq!(out.status.code(), Some(0), "{args:?}: {out:?}");
        assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
    }
    Ok(())
}

#[test]
fn logout_succeeds_only_when_a_saved_login_was_removed() -> R {
    let env = common::TestEnv::new()?;
    let creds = env.home().join("data/plasma/credentials");
    std::fs::create_dir_all(creds.join("stuck"))?;
    std::fs::create_dir_all(creds.join("mcp-oauth-stuck.toml"))?;
    std::fs::write(creds.join("anthropic"), "test-key")?;
    std::fs::write(creds.join("mcp-oauth-docs.toml"), "")?;
    for (args, want) in [
        (&["logout", "anthropic"][..], None),
        (
            &["logout", "anthropic"],
            Some("no saved login for anthropic"),
        ),
        (&["logout", "nosuch"], Some("no saved login for nosuch")),
        (&["logout", "stuck"], Some("credentials/stuck: ")),
        (&["mcp", "logout", "docs"], None),
        (&["mcp", "logout", "docs"], Some("no saved login for docs")),
        (
            &["mcp", "logout", "nosuch"],
            Some("no saved login for nosuch"),
        ),
        (
            &["mcp", "logout", "stuck"],
            Some("credentials/mcp-oauth-stuck.toml: "),
        ),
    ] {
        let out = env.cmd().args(args).current_dir(env.home()).output()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr).replace('\\', "/");
        let name = args.last().ok_or("no name")?;
        assert_eq!(
            out.status.code(),
            Some(i32::from(want.is_some())),
            "{args:?}"
        );
        assert!(stderr.contains(want.unwrap_or_default()), "{stderr}");
        assert_eq!(
            stdout.contains(&format!("logged out of {name}")),
            want.is_none(),
            "{args:?}: {stdout}"
        );
    }
    assert!(!creds.join("anthropic").exists());
    assert!(!creds.join("mcp-oauth-docs.toml").exists());
    Ok(())
}
