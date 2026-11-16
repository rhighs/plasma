#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

#[test]
fn bfm_memory_and_mem_forward_arguments_stdio_and_exit_status() {
    let dir = tempfile::tempdir().unwrap();
    let bfm = dir.path().join("bfm");
    fs::write(
        &bfm,
        "#!/bin/sh\nprintf 'arg: <%s>\\n' \"$@\"\nread line\nprintf 'stdin: %s\\n' \"$line\"\nprintf 'bfm error\\n' >&2\nexit 7\n",
    )
    .unwrap();
    fs::set_permissions(&bfm, fs::Permissions::from_mode(0o755)).unwrap();

    for alias in ["bfm", "memory", "mem"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_plasma"))
            .args([alias, "--help", "two words"])
            .env("PATH", dir.path())
            .env("HOME", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"hello\n").unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(7));
        assert_eq!(
            output.stdout,
            b"arg: <--help>\narg: <two words>\nstdin: hello\n"
        );
        assert_eq!(output.stderr, b"bfm error\n");
    }
}

#[test]
fn status_identifies_the_external_backend_without_changing_its_result() {
    let dir = tempfile::tempdir().unwrap();
    let bfm = dir.path().join("bfm");
    fs::write(
        &bfm,
        "#!/bin/sh\nprintf 'arg: <%s>\\n' \"$@\"\nprintf 'bfm is not running\\nrecord: absent\\n'\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&bfm, fs::Permissions::from_mode(0o755)).unwrap();
    for alias in ["bfm", "memory", "mem"] {
        let output = Command::new(env!("CARGO_BIN_EXE_plasma"))
            .args([alias, "status", "--config", "two words"])
            .env("PATH", dir.path())
            .env("HOME", dir.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stdout, b"arg: <status>\narg: <--config>\narg: <two words>\nbfm is not running\nrecord: absent\n");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("delegating status to external `bfm` from PATH"));
        assert!(error.contains("using its own configuration"));
        assert!(error.contains("does not establish BFM service or MCP health"));
        assert!(error.contains("plasma mcp test bfm"));
    }
}

#[test]
fn missing_bfm_executable_is_reported_without_legacy_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let memory = dir.path().join("memory");
    fs::write(
        &memory,
        "#!/bin/sh\nprintf 'legacy memory ran\\n'\nexit 7\n",
    )
    .unwrap();
    fs::set_permissions(&memory, fs::Permissions::from_mode(0o755)).unwrap();
    for alias in ["bfm", "memory", "mem"] {
        let output = Command::new(env!("CARGO_BIN_EXE_plasma"))
            .arg(alias)
            .env("PATH", dir.path())
            .env("HOME", dir.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("cannot start external `bfm`"));
        assert!(error.contains("executable not found in PATH"));
        assert!(error.contains("install the BFM CLI separately"));
    }
}

#[test]
fn unexecutable_bfm_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let bfm = dir.path().join("bfm");
    fs::write(&bfm, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&bfm, fs::Permissions::from_mode(0o644)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("bfm")
        .env("PATH", dir.path())
        .env("HOME", dir.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("cannot start external `bfm` from PATH"));
    assert!(error.contains("check the BFM CLI installation and executable permissions"));
}
