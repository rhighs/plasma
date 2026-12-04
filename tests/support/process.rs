#[cfg(windows)]
pub fn alive(pid: &str) -> bool {
    let list = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output();
    assert!(list.as_ref().is_ok_and(|o| o.status.success()), "{list:?}");
    list.is_ok_and(|o| {
        String::from_utf8_lossy(&o.stdout).lines().any(|line| {
            line.split(',')
                .nth(1)
                .is_some_and(|id| id.trim_matches('"') == pid)
        })
    })
}

#[cfg(unix)]
pub fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
