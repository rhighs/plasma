#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

#[test]
fn memory_and_mem_forward_arguments_stdio_and_exit_status() {
    let dir = tempfile::tempdir().unwrap();
    let memory = dir.path().join("memory");
    fs::write(
        &memory,
        "#!/bin/sh\nprintf 'arg: <%s>\\n' \"$@\"\nread line\nprintf 'stdin: %s\\n' \"$line\"\nprintf 'memory error\\n' >&2\nexit 7\n",
    )
    .unwrap();
    fs::set_permissions(&memory, fs::Permissions::from_mode(0o755)).unwrap();

    for alias in ["memory", "mem"] {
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
        assert_eq!(output.stderr, b"memory error\n");
    }
}

#[test]
fn missing_memory_executable_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("mem")
        .env("PATH", dir.path())
        .env("HOME", dir.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot start memory"));
}
