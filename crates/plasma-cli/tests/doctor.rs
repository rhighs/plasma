#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Command, Output, Stdio};

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const MCP: &str = r#"
while IFS= read -r req; do
    case "$req" in
        *'"method":"server/discover"'*)
            res='{"supportedVersions":["2026-07-28"]}' ;;
        *'"method":"initialize"'*)
            res='{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"}}' ;;
        *'"method":"tools/list"'*)
            res='{"tools":[{"name":"echo","description":"Echo text.","inputSchema":{"type":"object"}}]}' ;;
        *) continue ;;
    esac
    id=${req#*'"id":'}
    id=${id%%,*}
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$res"
done
"#;

const HUNG: &str = r#"
echo $$ > "$PIDFILE"
IFS= read -r req
id=${req#*'"id":'}
id=${id%%,*}
printf '{"jsonrpc":"2.0","id":%s,"result":{"supportedVersions":["2026-07-28"]}}\n' "$id"
exec sleep 30
"#;

const HEALTHY: &str = "[mcp.healthy]\ncommand = '/bin/sh'\nargs = ['fake-mcp.sh']\n";
const BROKEN: &str = "[mcp.broken]\ncommand = './missing-mcp'\n";

fn doctor(env: &common::TestEnv, mcp: &str) -> R<Output> {
    doctor_with(env, "fake/m", mcp)
}

fn doctor_with(env: &common::TestEnv, model: &str, mcp: &str) -> R<Output> {
    Ok(doctor_cmd(env, model, mcp)?.output()?)
}

fn doctor_cmd(env: &common::TestEnv, model: &str, mcp: &str) -> R<Command> {
    let home = env.home();
    let work = home.join("work");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(work.join("fake-mcp.sh"), MCP)?;
    std::fs::write(
        home.join(".plasma/config.toml"),
        format!(
            "model = '{model}'\n\
             [web.search]\nprovider = 'none'\n\
             [providers.fake]\nwire = 'openai-chat'\nbase_url = 'http://127.0.0.1:9/v1'\n\
             auth = {{ env = 'PLASMA_DOCTOR_TEST_KEY' }}\n\
             [[providers.fake.models]]\nid = 'm'\n\
             {mcp}"
        ),
    )?;
    let mut cmd = env.cmd();
    cmd.arg("doctor").current_dir(work);
    Ok(cmd)
}

fn pid_alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn has_row(text: &str, prefix: &[&str]) -> bool {
    text.lines().any(|line| {
        line.split_whitespace()
            .take(prefix.len())
            .eq(prefix.iter().copied())
    })
}

#[test]
fn doctor_prints_the_full_report_when_an_mcp_check_fails() -> R {
    let env = common::TestEnv::new()?;
    let out = doctor(&env, &format!("{BROKEN}{HEALTHY}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(text.contains("mcp:"), "{text}");
    assert!(has_row(&text, &["broken", "failed:"]), "{text}");
    assert!(has_row(&text, &["healthy", "1", "tools,"]), "{text}");
    assert!(text.contains("tokens added to the prefix"), "{text}");
    assert!(text.contains("providers:"), "{text}");
    assert!(text.contains("effort:"), "{text}");
    Ok(())
}

#[test]
fn doctor_fails_on_model_error() -> R {
    let env = common::TestEnv::new()?;
    let out = doctor_with(&env, "ghost/m", HEALTHY)?;
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(has_row(&text, &["configured", "ghost/m"]), "{text}");
    assert!(has_row(&text, &["healthy", "1", "tools,"]), "{text}");
    assert!(text.contains("providers:"), "{text}");
    assert!(has_row(&text, &["fake", "config"]), "{text}");
    Ok(())
}

#[test]
fn doctor_succeeds_when_all_mcp_checks_pass() -> R {
    let env = common::TestEnv::new()?;
    let out = doctor(&env, HEALTHY)?;
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(has_row(&text, &["healthy", "1", "tools,"]), "{text}");
    Ok(())
}

#[test]
fn doctor_succeeds_without_mcp_servers() -> R {
    let env = common::TestEnv::new()?;
    let out = doctor(&env, "")?;
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(
        has_row(
            &text,
            &["fake", "config", "openai-chat", "http://127.0.0.1:9/v1"]
        ),
        "{text}"
    );
    assert!(
        has_row(&text, &["openai", "preset", "openai-responses"]),
        "{text}"
    );
    assert!(!text.contains("providers dir"), "{text}");
    Ok(())
}

#[test]
fn doctor_reports_timeout_failure_reason_and_reaps_hung_mcp_server() -> R {
    let env = common::TestEnv::new()?;
    let pidfile = env.home().join("work/hung.pid");
    let hung = format!(
        "[mcp.hung]\n\
         command = '/bin/sh'\n\
         args = ['-c', '''{HUNG}''']\n\
         env = {{ PIDFILE = '{}' }}\n\
         timeout_s = 1\n",
        pidfile.display()
    );
    let started = std::time::Instant::now();
    let out = doctor(&env, &format!("{hung}{HEALTHY}"))?;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "doctor stalled on hung MCP server for {:?}",
        started.elapsed()
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        has_row(&text, &["hung", "failed:", "timed", "out", "after", "1s"]),
        "{text}"
    );
    assert!(has_row(&text, &["healthy", "1", "tools,"]), "{text}");

    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    assert!(!pid.is_empty(), "hung MCP server never started");
    assert!(
        !pid_alive(&pid),
        "hung MCP server {pid} leaked after `plasma doctor`"
    );
    Ok(())
}

#[test]
fn doctor_leaves_no_mcp_server_when_the_reader_closes_before_the_mcp_section() -> R {
    let env = common::TestEnv::new()?;
    let pidfile = env.home().join("work/mcp.pid");
    let server = format!(
        "[mcp.healthy]\ncommand = '/bin/sh'\n\
         args = ['-c', 'echo $$ > \"$PIDFILE\"; . ./fake-mcp.sh; exec sleep 30']\n\
         env = {{ PIDFILE = '{}' }}\n",
        pidfile.display()
    );
    let mut child = doctor_cmd(&env, "fake/m", &server)?
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    BufReader::new(stdout)
        .lines()
        .find(|l| l.as_ref().is_ok_and(|l| l.starts_with("prefix ")))
        .ok_or("no prefix row")??;
    let out = child.wait_with_output()?;
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    assert!(!pid.is_empty(), "the MCP server never started");
    assert!(!pid_alive(&pid), "MCP server {pid} leaked");
    Ok(())
}
