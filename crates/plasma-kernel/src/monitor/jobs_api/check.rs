use std::fs::{File, TryLockError};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::time::timeout;

use super::jobs::{Job, publish};

pub(super) fn line(input: &str) -> String {
    let mut text = String::new();
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' if chars.next_if_eq(&'[').is_some() => {
                chars.by_ref().find(|c| ('@'..='~').contains(c));
            }
            '\x1b'
                if chars
                    .next_if(|c| matches!(c, ']' | 'P' | 'X' | '^' | '_'))
                    .is_some() =>
            {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            '\r' | '\n' | '\t' => text.push(' '),
            '\u{061c}' => {}
            c => text.push(c),
        }
    }
    crate::skill::clean(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

async fn capture(mut pipe: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    const LIMIT: usize = 8192;
    let mut buf = [0; LIMIT];
    let mut kept = Vec::new();
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            return Ok(kept);
        }
        kept.extend_from_slice(&buf[..n.min(LIMIT - kept.len())]);
    }
}

async fn run(job: &Job, limit: Duration) -> io::Result<String> {
    let mut cmd = Command::new(&job.program);
    cmd.args(&job.args)
        .current_dir(&job.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(path) = &job.path {
        cmd.env("PATH", path);
    }
    let mut child = cmd.spawn()?;
    let pid = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("missing child pid"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing stdout"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("missing stderr"))?;
    let cleanup_on_exit = async {
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
        while rustix::io::retry_on_intr(|| waitid(WaitId::Pid(pid), options))?.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _ = kill_process_group(pid, Signal::KILL);
        Ok::<_, io::Error>(())
    };
    let result = timeout(limit, async {
        tokio::try_join!(cleanup_on_exit, capture(stdout), capture(stderr))
    })
    .await;
    if !matches!(result, Ok(Ok(_))) {
        let _ = kill_process_group(pid, Signal::KILL);
        child.start_kill()?;
    }
    let exit = child.wait().await?;
    let ((), out, err) = match result {
        Ok(result) => result?,
        Err(_) => return Ok(format!("timed out after {}s", limit.as_secs())),
    };
    let out = line(&String::from_utf8_lossy(&out));
    if exit.success() {
        return Ok(out);
    }
    let err = line(&String::from_utf8_lossy(&err));
    let message = if err.is_empty() { out } else { err };
    let code = exit.code().map_or_else(
        || "terminated by signal".into(),
        |code| format!("exit {code}"),
    );
    Ok(if message.is_empty() {
        code
    } else {
        line(&format!("{code}: {message}"))
    })
}

pub(super) async fn tick(dir: &Path, limit: Duration) -> io::Result<()> {
    let file = File::open(dir.join("job.json"))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    if file.metadata()?.nlink() == 0 {
        return Ok(());
    }
    let job = serde_json::from_reader(&file)?;
    let detail = run(&job, limit)
        .await
        .unwrap_or_else(|e| line(&format!("check failed: {e}")));
    publish(dir, detail).and(file.unlock())
}
