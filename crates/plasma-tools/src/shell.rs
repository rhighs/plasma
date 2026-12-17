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
use tokio::time::{Instant, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::flavor;
use crate::limits::{CgroupLease, ShellControl};
use crate::{Chunk, Ctx, Error, Output, Stream};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DEFAULT_TIMEOUT: u64 = 120_000;
pub(crate) const MAX_TIMEOUT: u64 = 600_000;
const KEEP: usize = 30 * 1024;
const LOG_CAP: usize = 5 * 1024 * 1024;
const TAIL_LINES: usize = 40;
const DRAIN: Duration = Duration::from_millis(200);

#[derive(Deserialize)]
pub(crate) struct ShellArgs {
    command: String,
    timeout: Option<u64>,
    cwd: Option<String>,
}

pub struct BgEnd {
    pub error: Option<String>,
    pub exit: Option<i32>,
    pub cancelled: bool,
    pub timed_out: bool,
    pub tail: String,
}

pub type Bg = Pin<Box<dyn Future<Output = BgEnd> + Send>>;

fn workdir(args: &ShellArgs, ctx: &Ctx) -> Result<(PathBuf, bool), Error> {
    match &args.cwd {
        Some(cwd) => {
            let t = crate::fs::resolve(ctx, cwd)?;
            if ctx.confine_writes && t.outside {
                return Err(Error::Failed(format!(
                    "shell cwd outside worktree {} is not allowed; stay inside your worktree",
                    ctx.root.display()
                )));
            }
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
    control: &ShellControl,
) -> Result<
    (
        tokio::process::Child,
        Group,
        Option<CgroupLease>,
        mpsc::Receiver<Chunk>,
    ),
    Error,
> {
    let dir = crate::fs::simplify_path(dir);
    let mut cmd = Command::from(flavor::shell_command(command));
    cmd.current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::Failed(format!("cannot start {}: {err}", flavor::get().program())))?;
    let pid = child.id();
    let cgroup = pid
        .zip(control.limits)
        .and_then(|(pid, limits)| CgroupLease::attach(pid, limits));
    if let (Some(pid), Some(on_spawn)) = (pid, &control.on_spawn) {
        on_spawn(pid);
    }
    let group = Group {
        pid,
        #[cfg(windows)]
        job: kill_on_close_job(&child),
    };
    let (tx, rx) = mpsc::channel(64);
    if let Some(out) = child.stdout.take() {
        tokio::spawn(pump(out, Stream::Stdout, tx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(pump(err, Stream::Stderr, tx));
    }
    Ok((child, group, cgroup, rx))
}

pub type LoggedShell = Pin<Box<dyn Future<Output = (Result<Output, Error>, BgEnd)> + Send>>;

pub(crate) async fn start_logged(
    args: ShellArgs,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
    foreground: bool,
    detach: Option<CancellationToken>,
    control: ShellControl,
) -> Result<LoggedShell, Error> {
    prepare_logged(args, ctx, log, cancel, foreground, detach, control).await?()
}

pub(crate) async fn prepare_logged(
    args: ShellArgs,
    ctx: &Ctx,
    log: &Path,
    cancel: CancellationToken,
    foreground: bool,
    detach: Option<CancellationToken>,
    control: ShellControl,
) -> Result<impl FnOnce() -> Result<LoggedShell, Error> + Send + use<>, Error> {
    let (dir, _) = workdir(&args, ctx)?;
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
    let explicit_timeout = args
        .timeout
        .map(|ms| Duration::from_millis(ms.min(MAX_TIMEOUT)));
    let initial_timeout = if foreground {
        Some(foreground_timeout(&args))
    } else {
        explicit_timeout
    };
    let out = if foreground { ctx.out.clone() } else { None };
    Ok(move || {
        let process = launch(&args.command, &dir, &control)?;
        let run: LoggedShell = Box::pin(collect(
            process,
            cancel,
            initial_timeout,
            explicit_timeout,
            detach,
            out,
            Some(file),
            control,
        ));
        Ok(run)
    })
}

fn foreground_timeout(args: &ShellArgs) -> Duration {
    Duration::from_millis(args.timeout.unwrap_or(DEFAULT_TIMEOUT).min(MAX_TIMEOUT))
}

pub(crate) async fn run(
    args: ShellArgs,
    ctx: &Ctx,
    control: ShellControl,
) -> Result<Output, Error> {
    let (dir, _) = workdir(&args, ctx)?;
    let timeout = foreground_timeout(&args);
    let process = launch(&args.command, &dir, &control)?;
    collect(
        process,
        ctx.cancel.clone(),
        Some(timeout),
        Some(timeout),
        None,
        ctx.out.clone(),
        None,
        control,
    )
    .await
    .0
}

#[expect(
    clippy::too_many_arguments,
    reason = "shell collection coordinates process handles, timeouts, detach, logging, and governor control"
)]
async fn collect(
    (mut child, mut group, _cgroup, mut rx): (
        tokio::process::Child,
        Group,
        Option<CgroupLease>,
        mpsc::Receiver<Chunk>,
    ),
    cancel: CancellationToken,
    initial_timeout: Option<Duration>,
    explicit_timeout: Option<Duration>,
    detach: Option<CancellationToken>,
    mut out: Option<mpsc::Sender<Chunk>>,
    file: Option<tokio::fs::File>,
    control: ShellControl,
) -> (Result<Output, Error>, BgEnd) {
    let started = Instant::now();
    let mut timeout = initial_timeout;
    let mut deadline = timeout.and_then(|d| started.checked_add(d));
    let mut detached = detach.is_none();
    let mut kept = String::new();
    let mut total = 0;
    let mut log = file.map(|f| LogWriter::new(f, LOG_CAP));
    let mut status = None;
    let mut drain_at = started;
    let mut closed = false;
    let mut probe = tokio::time::interval(Duration::from_secs(1));
    probe.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let failure = loop {
        if closed && status.is_some() {
            break None;
        }
        tokio::select! {
            chunk = rx.recv(), if !closed => match chunk {
                Some(chunk) => {
                    total += chunk.data.len();
                    keep(&mut kept, &chunk.data);
                    if let Some(log) = &mut log {
                        log.push(&chunk.data).await;
                    }
                    if let Some(out) = &out {
                        let _ = out.send(chunk).await;
                    }
                }
                None => closed = true,
            },
            _ = probe.tick(), if cfg!(any(target_os = "macos", target_os = "linux")) && status.is_none() => {
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                if let Some(reason) = stopped_shell(group.pid) {
                    break Some(Error::Failed(reason));
                }
            }
            exit = child.wait(), if status.is_none() => {
                match exit {
                    Ok(exit) => status = Some(exit),
                    Err(err) => break Some(Error::Failed(err.to_string())),
                }
                drain_at = Instant::now() + DRAIN;
                reap_group(&mut group);
            }
            () = sleep_until(drain_at), if status.is_some() => break None,
            () = cancel.cancelled() => break Some(Error::Cancelled),
            () = async {
                if let Some(b) = &control.breach {
                    b.cancelled().await;
                } else {
                    std::future::pending().await
                }
            }, if status.is_none() => break Some(Error::Failed(control.take_breach_reason())),
            () = async {
                if let Some(d) = &detach {
                    d.cancelled().await;
                } else {
                    std::future::pending().await
                }
            }, if !detached => {
                detached = true;
                out = None;
                timeout = explicit_timeout;
                deadline = explicit_timeout.and_then(|d| started.checked_add(d));
            }
            () = async { match deadline {
                Some(d) => sleep_until(d).await,
                None => std::future::pending().await,
            } } => break Some(Error::Timeout(timeout.unwrap_or_default(), String::new())),
        }
    };
    if failure.is_some() {
        let doomed = std::mem::take(&mut group);
        #[cfg(windows)]
        let _ = tokio::task::spawn_blocking(move || drop(doomed)).await;
        #[cfg(unix)]
        drop(doomed);
        let _ = child.kill().await;
    }
    trim_kept(&mut kept);
    let exit = status.and_then(|s| s.code());
    let lines: Vec<&str> = kept.lines().collect();
    let end = BgEnd {
        error: match &failure {
            Some(Error::Failed(reason)) => Some(reason.clone()),
            _ => None,
        },
        exit,
        cancelled: matches!(failure, Some(Error::Cancelled)),
        timed_out: matches!(failure, Some(Error::Timeout(..))),
        tail: lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"),
    };
    if let Some(log) = log {
        log.finish().await;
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

pub(crate) fn sleep_secs(command: &str) -> Option<f64> {
    let c = command.trim();
    let lower = c.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("sleep") {
        r.starts_with(char::is_whitespace).then_some(r.trim_start())
    } else if let Some(r) = lower.strip_prefix("start-sleep") {
        let mut r = r
            .starts_with(char::is_whitespace)
            .then_some(r.trim_start())?;
        for flag in ["-seconds", "-s"] {
            if let Some(after) = r.strip_prefix(flag)
                && after.starts_with(char::is_whitespace)
            {
                r = after.trim_start();
                break;
            }
        }
        Some(r)
    } else if let Some(r) = lower.strip_prefix("timeout") {
        let mut r = r
            .starts_with(char::is_whitespace)
            .then_some(r.trim_start())?;
        if let Some(after) = r.strip_prefix("/t")
            && after.starts_with(char::is_whitespace)
        {
            r = after.trim_start();
        }
        Some(r)
    } else {
        None
    }?;
    let end = rest
        .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
        .unwrap_or(rest.len());
    let n = rest[..end].parse::<f64>().ok()?;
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
    let tail = tail.strip_prefix("/nobreak").map_or(tail, str::trim_start);
    let ok = tail.is_empty()
        || tail
            .strip_prefix("&&")
            .or_else(|| tail.strip_prefix(';'))
            .or_else(|| cfg!(windows).then(|| tail.strip_prefix('&')).flatten())
            .is_some_and(|r| !r.trim().is_empty());
    ok.then_some(n * unit)
}

struct LogWriter {
    file: tokio::fs::File,
    cap: usize,
    written: usize,
    capped: bool,
}

impl LogWriter {
    fn new(file: tokio::fs::File, cap: usize) -> Self {
        Self {
            file,
            cap,
            written: 0,
            capped: false,
        }
    }

    async fn push(&mut self, data: &str) {
        if self.capped {
            return;
        }
        let mut n = data.len().min(self.cap.saturating_sub(self.written));
        while !data.is_char_boundary(n) {
            n -= 1;
        }
        if n > 0 {
            let _ = self.file.write_all(&data.as_bytes()[..n]).await;
        }
        self.written += n;
        self.capped = n < data.len();
    }

    async fn finish(mut self) {
        if self.capped {
            let _ = self.file.write_all(b"\n(log truncated at 5 MB)\n").await;
        }
        let _ = self.file.flush().await;
    }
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
        let data = take_utf8(&mut pending);
        if !data.is_empty() && tx.send(Chunk { stream, data }).await.is_err() {
            return;
        }
    }
    if !pending.is_empty() {
        let data = String::from_utf8_lossy(&pending).into_owned();
        let _ = tx.send(Chunk { stream, data }).await;
    }
}

fn take_utf8(pending: &mut Vec<u8>) -> String {
    let mut data = String::new();
    let mut off = 0;
    while off < pending.len() {
        match std::str::from_utf8(&pending[off..]) {
            Ok(s) => {
                data.push_str(s);
                off = pending.len();
                break;
            }
            Err(err) => {
                let valid = err.valid_up_to();
                if valid > 0 {
                    if let Ok(s) = std::str::from_utf8(&pending[off..off + valid]) {
                        data.push_str(s);
                    }
                    off += valid;
                }
                match err.error_len() {
                    Some(len) => {
                        data.push('\u{FFFD}');
                        off += len;
                    }
                    None => break,
                }
            }
        }
    }
    pending.drain(..off);
    data
}

fn trim_kept(kept: &mut String) {
    if kept.len() > KEEP {
        let mut cut = kept.len() - KEEP;
        while !kept.is_char_boundary(cut) {
            cut += 1;
        }
        kept.drain(..cut);
    }
}

fn keep(kept: &mut String, data: &str) {
    kept.push_str(data);
    if kept.len() > 2 * KEEP {
        trim_kept(kept);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn stopped_shell(pid: Option<u32>) -> Option<String> {
    use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, waitid};
    let pid = Pid::from_raw(i32::try_from(pid?).ok()?)?;
    let stop = waitid(
        WaitId::Pid(pid),
        WaitIdOptions::STOPPED | WaitIdOptions::NOHANG,
    )
    .ok()??
    .stopping_signal()?;
    let reason = if stop == Signal::TTIN.as_raw() {
        "SIGTTIN"
    } else if stop == Signal::TTOU.as_raw() {
        "SIGTTOU"
    } else {
        return Some(format!(
            "shell stopped by signal {stop}; terminated the stopped job"
        ));
    };
    Some(format!(
        "shell stopped by {reason} while accessing the terminal; use a noninteractive command or run it in your own terminal"
    ))
}

#[derive(Default)]
struct Group {
    pid: Option<u32>,
    #[cfg(windows)]
    job: Option<win32job::Job>,
}

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            drop(job);
            return;
        }
        kill_group(self.pid.take());
    }
}

#[cfg(windows)]
fn kill_on_close_job(child: &tokio::process::Child) -> Option<win32job::Job> {
    let handle = child.raw_handle()?;
    let mut info = win32job::ExtendedLimitInfo::new();
    info.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&info).ok()?;
    job.assign_process(handle as isize).ok()?;
    Some(job)
}

#[cfg(unix)]
fn kill_group(pid: Option<u32>) {
    use rustix::process::{Pid, Signal, kill_process_group};
    if let Some(pid) = pid
        .and_then(|p| i32::try_from(p).ok())
        .and_then(Pid::from_raw)
    {
        let _ = kill_process_group(pid, Signal::KILL);
    }
}

fn reap_group(group: &mut Group) {
    #[cfg(unix)]
    kill_group(group.pid.take());
    #[cfg(windows)]
    if let Some(job) = group.job.take() {
        drop(job);
        group.pid = None;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn log_writer_does_not_append_ascii_after_multibyte_cap() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("out.log");
        let file = tokio::fs::File::create(&path).await?;
        let mut log = LogWriter::new(file, 5);
        log.push("abcd").await;
        log.push("€").await;
        log.push("z").await;
        log.finish().await;
        assert_eq!(
            std::fs::read_to_string(&path)?,
            "abcd\n(log truncated at 5 MB)\n"
        );
        Ok(())
    }

    #[tokio::test]
    async fn pump_preserves_split_multibyte_utf8_after_invalid_byte() -> std::io::Result<()> {
        let (mut writer, reader) = tokio::io::duplex(64);
        let (tx, mut rx) = mpsc::channel(8);
        let task = tokio::spawn(pump(reader, Stream::Stdout, tx));
        writer.write_all(&[b'a', 0xFF, b'b', 0xE2, 0x82]).await?;
        writer.flush().await?;
        let first = rx.recv().await.map(|c| c.data).unwrap_or_default();
        assert_eq!(first, "a\u{FFFD}b");
        writer.write_all(&[0xAC, b'!']).await?;
        drop(writer);
        let mut rest = String::new();
        while let Some(c) = rx.recv().await {
            rest.push_str(&c.data);
        }
        let _ = task.await;
        assert_eq!(rest, "€!");
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn detaching_a_logged_shell_clears_implicit_foreground_timeout()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let cancel = CancellationToken::new();
        let detach = CancellationToken::new();
        let process = launch(
            "sleep 0.25; echo survived",
            dir.path(),
            &ShellControl::default(),
        )?;
        let detach_bg = detach.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            detach_bg.cancel();
        });
        let (res, end) = collect(
            process,
            cancel,
            Some(Duration::from_millis(120)),
            None,
            Some(detach),
            None,
            None,
            ShellControl::default(),
        )
        .await;
        assert!(
            !end.timed_out,
            "detached shell must not hit implicit timeout"
        );
        assert_eq!(end.exit, Some(0));
        assert!(end.tail.contains("survived"), "tail={:?}", end.tail);
        assert!(res.is_ok(), "{res:?}");

        let cancel = CancellationToken::new();
        let detach = CancellationToken::new();
        let process = launch("sleep 2", dir.path(), &ShellControl::default())?;
        detach.cancel();
        let (res, end) = collect(
            process,
            cancel,
            Some(Duration::from_millis(120)),
            Some(Duration::from_millis(120)),
            Some(detach),
            None,
            None,
            ShellControl::default(),
        )
        .await;
        assert!(
            end.timed_out,
            "explicit timeout must still apply after detach"
        );
        assert!(matches!(res, Err(Error::Timeout(..))), "{res:?}");
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn huge_explicit_timeout_is_clamped_and_never_panics_instant_add()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("huge.log");
        let cancel = CancellationToken::new();
        let ctx = Ctx {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            cancel: cancel.clone(),
            ask: std::sync::Arc::new(|_| Box::pin(async { crate::Reply::Cancel })),
            out: None,
            read: None,
            confine_writes: false,
            web: std::sync::Arc::default(),
        };
        let input = serde_json::json!({
            "command": "echo clamped-ok",
            "timeout": u64::MAX,
        });
        let launch = crate::shell_prepare_bg(input, &ctx, &log, cancel).await?;
        let end = launch()?.await;
        assert!(!end.timed_out);
        assert_eq!(end.exit, Some(0));
        assert!(end.tail.contains("clamped-ok"), "tail={:?}", end.tail);
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn governor_breach_terminates_shell_process_group_with_budget_error()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::sync::{Arc, Mutex};
        let dir = tempfile::tempdir()?;
        let cancel = CancellationToken::new();
        let breach = CancellationToken::new();
        let reason = Arc::new(Mutex::new(None));
        let spawned = Arc::new(tokio::sync::Notify::new());
        let spawned_tx = Arc::clone(&spawned);
        let control = ShellControl {
            on_spawn: Some(Arc::new(move |_| spawned_tx.notify_one())),
            limits: None,
            breach: Some(breach.clone()),
            breach_reason: Some(Arc::clone(&reason)),
        };
        let ctx = Ctx {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            cancel,
            ask: Arc::new(|_| Box::pin(async { crate::Reply::Cancel })),
            out: None,
            read: None,
            confine_writes: false,
            web: Arc::default(),
        };
        let run = tokio::spawn(async move {
            crate::shell_run_with(json!({ "command": "sleep 30" }), &ctx, control).await
        });
        spawned.notified().await;
        *reason.lock().unwrap() =
            Some("command exceeded memory budget (used 5GiB > limit 4GiB)".into());
        breach.cancel();
        let err = run.await?.unwrap_err();
        assert!(
            matches!(&err, Error::Failed(msg) if msg.contains("command exceeded memory budget")),
            "{err:?}"
        );
        Ok(())
    }
}
