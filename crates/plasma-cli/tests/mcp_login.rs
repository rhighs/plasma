#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma_raw(home: &Path, cwd: &Path, args: &[&str]) -> R<Output> {
    let xdg_cfg = home.join("xdg-config");
    let xdg_data = home.join("xdg-data");
    Ok(Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", xdg_cfg)
        .env("XDG_DATA_HOME", xdg_data)
        .output()?)
}

fn pid_alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

const LIVE_STDIO_MCP: &str = r#"
echo $$ > "$PIDFILE"
while IFS= read -r req; do
    id=${req#*'"id":'}
    id=${id%%,*}
    case "$req" in
        *'"method":"server/discover"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"supportedVersions":["2026-07-28"]}}\n' "$id" ;;
        *'"method":"tools/list"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[]}}\n' "$id" ;;
    esac
done
"#;

#[test]
fn mcp_login_failure_cleans_up_spawned_stdio_subprocess() -> R {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let work = root.join("work");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(root.join(".plasma"))?;

    let script = work.join("dummy-mcp.sh");
    std::fs::write(&script, LIVE_STDIO_MCP)?;
    let pidfile = work.join("dummy.pid");

    // Local HTTP server that returns 401 on /mcp and 500 on OAuth metadata
    // discovery so `plasma mcp login bad_oauth` fails cleanly.
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let Ok(n) = conn.read(&mut buf) else {
                continue;
            };
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("POST /mcp ") {
                let _ = conn.write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            } else {
                let _ = conn.write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        }
    });

    std::fs::write(
        root.join(".plasma/config.toml"),
        format!(
            "[mcp.dummy]\n\
             command = \"/bin/sh\"\n\
             args = [\"{}\"]\n\
             env = {{ PIDFILE = \"{}\" }}\n\
             timeout_s = 2\n\n\
             [mcp.bad_oauth]\n\
             url = \"http://{addr}/mcp\"\n\
             timeout_s = 2\n",
            script.display(),
            pidfile.display()
        ),
    )?;

    // 1. Failing login against a stdio server starts it and must kill & reap it.
    let out = plasma_raw(&root, &work, &["mcp", "login", "dummy"])?;
    assert!(!out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("HTTP"), "{stderr}");
    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    assert!(!pid.is_empty(), "dummy stdio MCP server never started");
    assert!(
        !pid_alive(&pid),
        "dummy stdio MCP subprocess {pid} leaked after `plasma mcp login` failed"
    );

    // 2. Failing OAuth login against an HTTP target alongside the stdio server
    // must fail cleanly and never spawn or leak the sibling stdio server.
    std::fs::remove_file(&pidfile)?;
    let out = plasma_raw(&root, &work, &["mcp", "login", "bad_oauth"])?;
    assert!(!out.status.success(), "{out:?}");
    assert!(
        !pidfile.exists(),
        "sibling stdio server must not be spawned during `plasma mcp login bad_oauth`"
    );

    Ok(())
}

#[test]
fn mcp_test_fails_cleanly_on_hung_server_and_reaps_subprocess() -> R {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let work = root.join("work");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(root.join(".plasma"))?;

    let pidfile = work.join("hung.pid");
    std::fs::write(
        root.join(".plasma/config.toml"),
        format!(
            "[mcp.hung]\n\
             command = \"/bin/sh\"\n\
             args = [\"-c\", \"echo $$ > '{}'; exec sleep 30\"]\n\
             timeout_s = 1\n",
            pidfile.display()
        ),
    )?;

    let started = Instant::now();
    let out = plasma_raw(&root, &work, &["mcp", "test", "hung"])?;
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "plasma mcp test hung took {:?}",
        started.elapsed()
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("failed: timed out after 1s"), "{stdout}");

    let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
    assert!(!pid.is_empty(), "hung stdio MCP server never started");
    assert!(
        !pid_alive(&pid),
        "hung stdio MCP subprocess {pid} leaked after `plasma mcp test`"
    );
    Ok(())
}
