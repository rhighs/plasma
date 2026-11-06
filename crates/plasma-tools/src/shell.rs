use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

use crate::permission::check;
use crate::{Chunk, Ctx, Error, Output, Stream};

const DEFAULT_TIMEOUT: u64 = 120_000;
const MAX_TIMEOUT: u64 = 600_000;
const HARD_CAP: usize = 4 * 1024 * 1024;
const KEEP: usize = 30 * 1024;

#[derive(Deserialize)]
pub(crate) struct ShellArgs {
    command: String,
    timeout: Option<u64>,
}

/// Runs `sh -c` in its own process group. Timeout, cancellation and the
/// output cap kill the whole group; so does a normal exit, so a background
/// child never outlives the call.
pub(crate) async fn run(args: ShellArgs, ctx: &Ctx) -> Result<Output, Error> {
    check(ctx, "shell", &args.command, false).await?;
    let timeout = Duration::from_millis(args.timeout.unwrap_or(DEFAULT_TIMEOUT).min(MAX_TIMEOUT));
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(&args.command)
        .current_dir(&ctx.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::Failed(format!("cannot start sh: {err}")))?;
    let pid = child.id();
    let (tx, mut rx) = mpsc::channel(64);
    if let Some(out) = child.stdout.take() {
        tokio::spawn(pump(out, Stream::Stdout, tx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(pump(err, Stream::Stderr, tx.clone()));
    }
    drop(tx);

    let deadline = Instant::now() + timeout;
    let mut kept = String::new();
    let mut total = 0;
    let mut status = None;
    let mut closed = false;
    let failure = loop {
        if closed && status.is_some() {
            break None;
        }
        tokio::select! {
            chunk = rx.recv(), if !closed => match chunk {
                Some(chunk) => {
                    total += chunk.data.len();
                    if total > HARD_CAP {
                        break Some(Error::OutputCap(HARD_CAP));
                    }
                    keep(&mut kept, &chunk.data);
                    if let Some(out) = &ctx.out {
                        let _ = out.send(chunk).await;
                    }
                }
                None => closed = true,
            },
            exit = child.wait(), if status.is_none() => {
                status = Some(exit.map_err(|err| Error::Failed(err.to_string()))?);
                kill_group(pid);
            }
            () = ctx.cancel.cancelled() => break Some(Error::Cancelled),
            () = sleep_until(deadline) => break Some(Error::Timeout(timeout)),
        }
    };
    if let Some(err) = failure {
        kill_group(pid);
        let _ = child.kill().await;
        return Err(err);
    }
    let exit = status.and_then(|s| s.code());
    let mut text = if total > kept.len() {
        format!("(first {} bytes dropped)\n{kept}", total - kept.len())
    } else {
        kept
    };
    match exit {
        Some(0) => {}
        Some(code) => text.push_str(&format!("\n(exit {code})")),
        None => text.push_str("\n(killed by a signal)"),
    }
    Ok(Output {
        text,
        change: None,
        exit,
    })
}

async fn pump(mut src: impl AsyncRead + Unpin, stream: Stream, tx: mpsc::Sender<Chunk>) {
    let mut buf = vec![0; 8192];
    let mut pending = Vec::new();
    loop {
        let n = match src.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        pending.extend_from_slice(&buf[..n]);
        let valid = match std::str::from_utf8(&pending) {
            Ok(s) => s.len(),
            Err(err) if err.error_len().is_none() => err.valid_up_to(),
            Err(_) => pending.len(),
        };
        let data = String::from_utf8_lossy(&pending[..valid]).into_owned();
        pending.drain(..valid);
        if !data.is_empty() && tx.send(Chunk { stream, data }).await.is_err() {
            return;
        }
    }
    if !pending.is_empty() {
        let data = String::from_utf8_lossy(&pending).into_owned();
        let _ = tx.send(Chunk { stream, data }).await;
    }
}

fn keep(kept: &mut String, data: &str) {
    kept.push_str(data);
    if kept.len() > 2 * KEEP {
        let mut cut = kept.len() - KEEP;
        while !kept.is_char_boundary(cut) {
            cut += 1;
        }
        kept.drain(..cut);
    }
}

#[cfg(unix)]
fn kill_group(pid: Option<u32>) {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) {
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_group(_: Option<u32>) {}
