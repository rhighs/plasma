use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::flavor;
use crate::permission::check;
use crate::{Chunk, Ctx, Error, Output, Stream};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DEFAULT_TIMEOUT: u64 = 120_000;
pub(crate) const MAX_TIMEOUT: u64 = 600_000;
const KEEP: usize = 30 * 1024;
const LOG_CAP: usize = 5 * 1024 * 1024;
const TAIL_LINES: usize = 40;
/// How long output may stay silent after the shell exits before it is taken
/// as complete: a daemon in its own session can hold the pipes open for good.
const DRAIN: Duration = Duration::from_millis(200);

#[derive(Deserialize)]
pub(crate) struct ShellArgs {
    command: String,
    timeout: Option<u64>,
    cwd: Option<String>,
}

pub struct BgEnd {
    pub exit: Option<i32>,
    pub cancelled: bool,
    pub timed_out: bool,
    pub tail: String,
}

pub type Bg = Pin<Box<dyn Future<Output = BgEnd> + Send>>;

fn workdir(args: &ShellArgs, ctx: &Ctx) -> Result<(PathBuf, bool), Error> {
    match &args.cwd {
        Some(cwd) => {
            let t = crate::fs::resolve(ctx, cwd);
            if !t.path.is_dir() {
                return Err(Error::Failed(format!("{} is not a directory", t.subject)));
            }
            Ok((t.path, t.outside))
        }
        None => Ok((ctx.cwd.clone(), false)),
    }
}

fn launch(
    command: &str,
    dir: &Path,
) -> Result<(tokio::process::Child, Group, mpsc::Receiver<Chunk>), Error> {
    let mut cmd = Command::from(flavor::shell_command(command));
    cmd.current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::Failed(format!("cannot start {}: {err}", flavor::get().program())))?;
    let group = Group(child.id());
    let (tx, rx) = mpsc::channel(64);
    if let Some(out) = child.stdout.take() {
        tokio::spawn(pump(out, Stream::Stdout, tx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(pump(err, Stream::Stderr, tx.clone()));
    }
    Ok((child, group, rx))
}

pub(crate) fn is_background(args: &serde_json::Value) -> bool {
    args.get("run_in_background")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

/// Checks permission and starts the command exactly as a foreground call
/// would, then returns its completion. The command writes `log` (capped) and
/// ends on exit, `cancel`, or the call's own `timeout`; dropping the returned
/// future kills the process group. The call's cancellation does not apply.
pub(crate) async fn start_bg(
    args: ShellArgs,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
) -> Result<Bg, Error> {
    let run = start_logged(args, ctx, log, cancel, false).await?;
    Ok(Box::pin(async move { run.await.1 }))
}

pub type LoggedShell = Pin<Box<dyn Future<Output = (Result<Output, Error>, BgEnd)> + Send>>;

pub(crate) async fn start_logged(
    args: ShellArgs,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
    foreground: bool,
) -> Result<LoggedShell, Error> {
    prepare_logged(args, ctx, log, cancel, foreground).await?()
}

pub(crate) async fn prepare_logged(
    args: ShellArgs,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
    foreground: bool,
) -> Result<impl FnOnce() -> Result<LoggedShell, Error> + Send + use<>, Error> {
    let (dir, outside) = workdir(&args, ctx)?;
    check(ctx, "shell", &args.command, outside).await?;
    if let Some(parent) = log.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| Error::Failed(format!("cannot create {}: {err}", parent.display())))?;
    }
    let mut opts = tokio::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let file = opts
        .open(log)
        .await
        .map_err(|err| Error::Failed(format!("cannot create {}: {err}", log.display())))?;
    let timeout = if foreground {
        Some(foreground_timeout(&args))
    } else {
        args.timeout.map(Duration::from_millis)
    };
    let out = if foreground { ctx.out.clone() } else { None };
    Ok(move || {
        let process = launch(&args.command, &dir)?;
        let deadline = timeout.map(|d| Instant::now() + d);
        let run: LoggedShell =
            Box::pin(collect(process, cancel, deadline, timeout, out, Some(file)));
        Ok(run)
    })
}

fn foreground_timeout(args: &ShellArgs) -> Duration {
    Duration::from_millis(args.timeout.unwrap_or(DEFAULT_TIMEOUT).min(MAX_TIMEOUT))
}

/// Runs the shell in its own process group (on Windows, killed with its tree).
/// Dropping the future kills the group.
pub(crate) async fn run(args: ShellArgs, ctx: &Ctx) -> Result<Output, Error> {
    let (dir, outside) = workdir(&args, ctx)?;
    check(ctx, "shell", &args.command, outside).await?;
    let timeout = foreground_timeout(&args);
    let process = launch(&args.command, &dir)?;
    collect(
        process,
        ctx.cancel.clone(),
        Some(Instant::now() + timeout),
        Some(timeout),
        ctx.out.clone(),
        None,
    )
    .await
    .0
}

async fn collect(
    (mut child, mut group, mut rx): (tokio::process::Child, Group, mpsc::Receiver<Chunk>),
    cancel: CancellationToken,
    deadline: Option<Instant>,
    timeout: Option<Duration>,
    out: Option<mpsc::Sender<Chunk>>,
    mut file: Option<tokio::fs::File>,
) -> (Result<Output, Error>, BgEnd) {
    let mut kept = String::new();
    let mut total = 0;
    let mut written = 0;
    let mut capped = false;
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
                    if let Some(file) = &mut file {
                        let mut n = chunk.data.len().min(LOG_CAP.saturating_sub(written));
                        while !chunk.data.is_char_boundary(n) {
                            n -= 1;
                        }
                        if n > 0 {
                            let _ = file.write_all(&chunk.data.as_bytes()[..n]).await;
                        }
                        written += n;
                        capped |= n < chunk.data.len();
                    }
                    if let Some(out) = &out {
                        let _ = out.send(chunk).await;
                    }
                }
                None => closed = true,
            },
            exit = child.wait(), if status.is_none() => {
                match exit {
                    Ok(exit) => status = Some(exit),
                    Err(err) => break Some(Error::Failed(err.to_string())),
                }
                reap_group(group.0.take());
            }
            () = sleep(DRAIN), if status.is_some() => break None,
            () = cancel.cancelled() => break Some(Error::Cancelled),
            () = async { match deadline {
                Some(d) => sleep_until(d).await,
                None => std::future::pending().await,
            } } => break Some(Error::Timeout(timeout.unwrap_or_default(), String::new())),
        }
    };
    if failure.is_some() {
        kill_group(group.0.take());
        let _ = child.kill().await;
    }
    let exit = status.and_then(|s| s.code());
    let lines: Vec<&str> = kept.lines().collect();
    let end = BgEnd {
        exit,
        cancelled: matches!(failure, Some(Error::Cancelled)),
        timed_out: matches!(failure, Some(Error::Timeout(..))),
        tail: lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"),
    };
    if let Some(mut file) = file {
        if capped {
            let _ = file.write_all(b"\n(log truncated at 5 MB)\n").await;
        }
        let _ = file.flush().await;
    }
    let kept_len = kept.len();
    let truncated = total > kept_len;
    let mut text = if truncated {
        format!("(first {} bytes dropped)\n{kept}", total - kept.len())
    } else {
        kept
    };
    if let Some(err) = failure {
        return (
            Err(match err {
                Error::Timeout(d, _) => Error::Timeout(d, text),
                err => err,
            }),
            end,
        );
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    match (exit, status) {
        (Some(code), _) => text.push_str(&format!("Exit code: {code}")),
        (None, Some(st)) => text.push_str(&format!("Exit code: killed by {}", signal(&st))),
        (None, None) => text.push_str("Exit code: unknown"),
    }
    (
        Ok(Output {
            text,
            exit,
            metadata: json!({
                "exit": exit,
                "signal": status.as_ref().and_then(signal_number),
                "timed_out": false,
                "truncated": truncated,
                "omitted_bytes": total.saturating_sub(kept_len),
                "output_bytes": total,
            }),
            ..Output::default()
        }),
        end,
    )
}

pub(crate) fn long_sleep(command: &str) -> bool {
    let c = command.trim();
    let Some(rest) = c
        .strip_prefix("sleep")
        .filter(|r| r.starts_with(char::is_whitespace))
    else {
        return false;
    };
    let rest = rest.trim_start();
    let end = rest
        .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
        .unwrap_or(rest.len());
    let Ok(n) = rest[..end].parse::<f64>() else {
        return false;
    };
    let mut tail = &rest[end..];
    let mut unit = 1.0;
    if let Some(u) = tail.chars().next().filter(|u| matches!(u, 's' | 'm' | 'h')) {
        unit = match u {
            'm' => 60.0,
            'h' => 3600.0,
            _ => 1.0,
        };
        tail = &tail[1..];
    }
    let tail = tail.trim_start();
    let ok = tail.is_empty()
        || tail
            .strip_prefix("&&")
            .or_else(|| tail.strip_prefix(';'))
            .is_some_and(|r| !r.trim().is_empty());
    ok && n * unit >= 30.0
}

async fn pump(mut src: impl AsyncRead + Unpin, stream: Stream, tx: mpsc::Sender<Chunk>) {
    let mut buf = vec![0; 8192];
    let mut pending = Vec::new();
    loop {
        let n = tokio::select! {
            r = src.read(&mut buf) => match r {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            },
            () = tx.closed() => return,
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

/// Kills what a shell that has exited left in its group; Windows keeps no
/// group, and its pid may already be reused.
fn reap_group(pid: Option<u32>) {
    if cfg!(unix) {
        kill_group(pid);
    }
}

#[cfg(windows)]
fn kill_group(pid: Option<u32>) {
    use std::os::windows::process::CommandExt;
    if let Some(pid) = pid {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(unix)]
fn signal(st: &std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match st.signal() {
        Some(1) => "SIGHUP".into(),
        Some(2) => "SIGINT".into(),
        Some(3) => "SIGQUIT".into(),
        Some(6) => "SIGABRT".into(),
        Some(9) => "SIGKILL".into(),
        Some(11) => "SIGSEGV".into(),
        Some(13) => "SIGPIPE".into(),
        Some(14) => "SIGALRM".into(),
        Some(15) => "SIGTERM".into(),
        Some(n) => format!("signal {n}"),
        None => "a signal".into(),
    }
}

fn signal_number(st: &std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        st.signal()
    }
    #[cfg(not(unix))]
    {
        let _ = st;
        None
    }
}

#[cfg(not(unix))]
fn signal(_: &std::process::ExitStatus) -> String {
    "a signal".into()
}
