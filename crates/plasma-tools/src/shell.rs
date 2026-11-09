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
const KEEP: usize = 30 * 1024;

#[derive(Deserialize)]
pub(crate) struct ShellArgs {
    command: String,
    timeout: Option<u64>,
    cwd: Option<String>,
}

/// Runs `sh -c` in its own process group. Timeout, cancellation, dropping the
/// call and a normal exit all kill the whole group, so a background child
/// never outlives the call. Output beyond the kept tail is drained and dropped.
pub(crate) async fn run(args: ShellArgs, ctx: &Ctx) -> Result<Output, Error> {
    let (dir, outside) = match &args.cwd {
        Some(cwd) => {
            let t = crate::fs::resolve(ctx, cwd);
            if !t.path.is_dir() {
                return Err(Error::Failed(format!("{} is not a directory", t.subject)));
            }
            (t.path, t.outside)
        }
        None => (ctx.cwd.clone(), false),
    };
    check(ctx, "shell", &args.command, outside).await?;
    let timeout = Duration::from_millis(args.timeout.unwrap_or(DEFAULT_TIMEOUT).min(MAX_TIMEOUT));
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(&args.command)
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::Failed(format!("cannot start sh: {err}")))?;
    let mut group = Group(child.id());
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
                    keep(&mut kept, &chunk.data);
                    if let Some(out) = &ctx.out {
                        let _ = out.send(chunk).await;
                    }
                }
                None => closed = true,
            },
            exit = child.wait(), if status.is_none() => {
                status = Some(exit.map_err(|err| Error::Failed(err.to_string()))?);
                kill_group(group.0.take());
            }
            () = ctx.cancel.cancelled() => break Some(Error::Cancelled),
            () = sleep_until(deadline) => break Some(Error::Timeout(timeout, String::new())),
        }
    };
    let mut text = if total > kept.len() {
        format!("(first {} bytes dropped)\n{kept}", total - kept.len())
    } else {
        kept
    };
    if let Some(err) = failure {
        kill_group(group.0.take());
        let _ = child.kill().await;
        return Err(match err {
            Error::Timeout(d, _) => Error::Timeout(d, text),
            err => err,
        });
    }
    let exit = status.and_then(|s| s.code());
    match exit {
        Some(0) => {}
        Some(code) => text.push_str(&format!("\n(exit {code})")),
        None => text.push_str("\n(killed by a signal)"),
    }
    Ok(Output {
        text,
        exit,
        ..Output::default()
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

struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        kill_group(self.0.take());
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
