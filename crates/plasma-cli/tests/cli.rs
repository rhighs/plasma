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

#[cfg(target_os = "macos")]
#[test]
fn private_worker_leaves_a_ping_without_starting_a_session() -> R {
    let env = common::TestEnv::new()?;
    let base = env.home().join("data/plasma");
    let dir = base.join("monitors/ses_owner/health");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("job.json"),
        serde_json::to_vec(
            &serde_json::json!({"program":"/bin/echo", "args":["test ready"], "dir":env.home(), "path":null}),
        )?,
    )?;
    std::fs::write(dir.join("status.json"), r#"{"detail":""}"#)?;
    let tick = || {
        env.cmd()
            .args(["_monitor-tick", "ses_owner", "health"])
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

#[test]
fn login_rejects_bare_key_flag_and_accepts_key_before_provider() -> R {
    use std::io::Write;
    use std::process::Stdio;

    let env = common::TestEnv::new()?;
    let bare = env.cmd().args(["login", "--key"]).output()?;
    assert!(!bare.status.success());
    let stderr = String::from_utf8_lossy(&bare.stderr);
    assert!(stderr.contains("missing provider"), "{stderr}");

    let mut child = env
        .cmd()
        .args(["login", "--key", "anthropic"])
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
