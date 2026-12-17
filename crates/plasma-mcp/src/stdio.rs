use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::rpc::{self, Fail, Kind};

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Fail>>>>>;

const STDERR_KEEP: usize = 2048;
const STDERR_DRAIN_TIMEOUT: Duration = Duration::from_millis(100);
const STDIN_GRACE: Duration = Duration::from_millis(200);
#[cfg(unix)]
const TERM_GRACE: Duration = Duration::from_millis(300);
const LINE_MAX: usize = 32 * 1024 * 1024;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const EDGE_KEEP: usize = 64;

enum LineRead {
    Line(String),
    TooLong { head: Vec<u8>, tail: Vec<u8> },
    Eof,
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    rd: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<LineRead> {
    buf.clear();
    let mut tail = Vec::new();
    let mut over = false;
    loop {
        let avail = rd.fill_buf().await?;
        if avail.is_empty() {
            if over {
                return Ok(LineRead::TooLong {
                    head: std::mem::take(buf),
                    tail,
                });
            }
            if buf.is_empty() {
                return Ok(LineRead::Eof);
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            return Ok(LineRead::Line(String::from_utf8_lossy(buf).into_owned()));
        }
        let nl = avail.iter().position(|&b| b == b'\n');
        let n = nl.unwrap_or(avail.len());
        if !over && buf.len().saturating_add(n) > max {
            over = true;
            tail.extend_from_slice(&buf[buf.len().saturating_sub(EDGE_KEEP)..]);
            buf.truncate(EDGE_KEEP);
        }
        if over {
            let room = EDGE_KEEP.saturating_sub(buf.len());
            buf.extend_from_slice(&avail[..n.min(room)]);
            tail.extend_from_slice(&avail[n.saturating_sub(EDGE_KEEP)..n]);
            tail.drain(..tail.len().saturating_sub(EDGE_KEEP));
        } else {
            buf.extend_from_slice(&avail[..n]);
        }
        let Some(i) = nl else {
            rd.consume(n);
            continue;
        };
        rd.consume(i + 1);
        if over {
            return Ok(LineRead::TooLong {
                head: std::mem::take(buf),
                tail,
            });
        }
        if buf.ends_with(b"\r") {
            buf.pop();
        }
        return Ok(LineRead::Line(String::from_utf8_lossy(buf).into_owned()));
    }
}

fn scan_id(b: &[u8]) -> Option<u64> {
    b.windows(4).enumerate().find_map(|(i, w)| {
        if w != b"\"id\"" {
            return None;
        }
        let rest = b[i + 4..].trim_ascii_start().strip_prefix(b":")?;
        let rest = rest.trim_ascii_start();
        let len = rest.iter().take_while(|c| c.is_ascii_digit()).count();
        std::str::from_utf8(&rest[..len]).ok()?.parse().ok()
    })
}

pub(crate) struct Link {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    dead: Arc<AtomicBool>,
    gone: Arc<Notify>,
    why: Arc<Mutex<String>>,
    child: Mutex<Option<Child>>,
    stdin_stop: CancellationToken,
}

#[cfg(unix)]
fn signal_tree(pid: Option<u32>, sig: rustix::process::Signal) {
    if let Some(pid) = pid
        .and_then(|p| i32::try_from(p).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, sig);
    }
}

fn kill_tree(pid: Option<u32>) {
    #[cfg(unix)]
    signal_tree(pid, rustix::process::Signal::KILL);
    #[cfg(windows)]
    if let Some(pid) = pid {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

impl Link {
    pub(crate) fn open(
        command: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        changed: mpsc::UnboundedSender<()>,
    ) -> Result<Self, Fail> {
        #[cfg(windows)]
        let mut cmd = crate::launch::command(command, args, env, cwd).map_err(Fail::Closed)?;
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = tokio::process::Command::new(command);
            c.args(args);
            c
        };
        cmd.envs(env.iter().map(|(k, v)| (k, v))).current_dir(cwd);
        Self::spawn(cmd, command, changed)
    }

    pub(crate) fn spawn(
        mut cmd: tokio::process::Command,
        command: &str,
        changed: mpsc::UnboundedSender<()>,
    ) -> Result<Self, Fail> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd
            .spawn()
            .map_err(|e| Fail::Closed(format!("cannot start {command}: {e}")))?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(mut stdin), Some(stdout), Some(mut stderr)) = pipes else {
            return Err(Fail::Closed("the child has no stdio pipes".into()));
        };
        let (out, mut lines) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Arc::default();
        let dead = Arc::new(AtomicBool::new(false));
        let gone = Arc::new(Notify::new());
        let why = Arc::new(Mutex::new(String::new()));
        let stdin_stop = CancellationToken::new();
        let stop = stdin_stop.clone();
        tokio::spawn(async move {
            while let Some(line) = tokio::select! {
                biased;
                () = stop.cancelled() => None,
                line = lines.recv() => line,
            } {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });
        let tail = Arc::new(Mutex::new(String::new()));
        let stderr_reader = {
            let tail = Arc::clone(&tail);
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                while let Ok(n @ 1..) = stderr.read(&mut buf).await {
                    let mut t = tail.lock().unwrap_or_else(PoisonError::into_inner);
                    t.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if t.len() > STDERR_KEEP {
                        let mut cut = t.len() - STDERR_KEEP;
                        while !t.is_char_boundary(cut) {
                            cut += 1;
                        }
                        t.drain(..cut);
                    }
                }
            })
        };
        {
            let (pending, dead, gone, why, out) = (
                Arc::clone(&pending),
                Arc::clone(&dead),
                Arc::clone(&gone),
                Arc::clone(&why),
                out.clone(),
            );
            tokio::spawn(async move {
                let mut rd = BufReader::new(stdout);
                let mut line_buf = Vec::new();
                loop {
                    match read_bounded_line(&mut rd, &mut line_buf, LINE_MAX).await {
                        Ok(LineRead::Line(line)) => {
                            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                                continue;
                            };
                            match rpc::kind(&msg) {
                                Kind::Response(id) => {
                                    let tx = pending
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner)
                                        .remove(&id);
                                    if let Some(tx) = tx {
                                        let _ = tx.send(rpc::outcome(&msg));
                                    }
                                }
                                Kind::Request(id, m) => {
                                    let _ = out.send(rpc::reply(id, m).to_string());
                                }
                                Kind::Notification(rpc::LIST_CHANGED) => {
                                    let _ = changed.send(());
                                }
                                Kind::Notification(_) | Kind::Other => {}
                            }
                        }
                        Ok(LineRead::TooLong { head, tail: end }) => {
                            let tx = scan_id(&head).or_else(|| scan_id(&end)).and_then(|id| {
                                pending
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .remove(&id)
                            });
                            if let Some(tx) = tx {
                                let _ = tx.send(Err(Fail::Proto(format!(
                                    "the response exceeded the {} MiB line limit",
                                    LINE_MAX / 1024 / 1024
                                ))));
                            }
                        }
                        Ok(LineRead::Eof) | Err(_) => break,
                    }
                }
                let _ = tokio::time::timeout(STDERR_DRAIN_TIMEOUT, stderr_reader).await;
                let msg = {
                    let tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
                    match tail.trim() {
                        "" => "the process exited".to_owned(),
                        stderr => format!("the process exited: {stderr}"),
                    }
                };
                *why.lock().unwrap_or_else(PoisonError::into_inner) = msg.clone();
                let all: Vec<_> = {
                    let mut map = pending.lock().unwrap_or_else(PoisonError::into_inner);
                    dead.store(true, Ordering::Release);
                    map.drain().collect()
                };
                for (_, tx) in all {
                    let _ = tx.send(Err(Fail::Closed(msg.clone())));
                }
                gone.notify_waiters();
            });
        }
        Ok(Self {
            out,
            pending,
            next: AtomicU64::new(1),
            dead,
            gone,
            why,
            child: Mutex::new(Some(child)),
            stdin_stop,
        })
    }

    fn closed_err(&self) -> Fail {
        let why = self
            .why
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Fail::Closed(if why.is_empty() {
            "the process exited".to_owned()
        } else {
            why
        })
    }

    pub(crate) async fn call(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        if cancel.is_cancelled() {
            return Err(Fail::Cancelled);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            if self.dead.load(Ordering::Acquire) {
                return Err(self.closed_err());
            }
            map.insert(id, tx);
        }
        if self
            .out
            .send(rpc::request(id, method, &params).to_string())
            .is_err()
        {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            return Err(self.closed_err());
        }
        let stop = |why: &str, fail: Fail| {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            let note = rpc::notification(
                "notifications/cancelled",
                &json!({ "requestId": id, "reason": why }),
            );
            let _ = self.out.send(note.to_string());
            fail
        };
        tokio::select! {
            res = rx => res.unwrap_or_else(|_| Err(self.closed_err())),
            () = cancel.cancelled() => Err(stop("cancelled", Fail::Cancelled)),
            () = tokio::time::sleep(limit) => Err(stop("timeout", Fail::Timeout(limit))),
        }
    }

    pub(crate) async fn notify(&self, method: &str, params: &Value) {
        let _ = self.out.send(rpc::notification(method, params).to_string());
    }

    pub(crate) async fn closed(&self) -> String {
        loop {
            let n = self.gone.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.dead.load(Ordering::Acquire) {
                return self
                    .why
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
            }
            n.await;
        }
    }
    pub(crate) fn close_sync(&self) {
        if let Some(mut child) = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            kill_tree(child.id());
            let _ = child.start_kill();
        }
    }

    pub(crate) async fn close(&self) {
        let child = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(mut child) = child else {
            return;
        };
        let pid = child.id();
        self.stdin_stop.cancel();
        #[cfg(unix)]
        if tokio::time::timeout(STDIN_GRACE, child.wait())
            .await
            .is_err()
        {
            signal_tree(pid, rustix::process::Signal::TERM);
            let _ = tokio::time::timeout(TERM_GRACE, child.wait()).await;
        }
        #[cfg(windows)]
        let _ = tokio::time::timeout(STDIN_GRACE, child.wait()).await;
        #[cfg(windows)]
        let _ = tokio::task::spawn_blocking(move || kill_tree(pid)).await;
        #[cfg(unix)]
        kill_tree(pid);
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(child) = self
            .child
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            kill_tree(child.id());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

    #[tokio::test]
    async fn read_bounded_line_enforces_maximum_line_length() -> TestResult {
        let input = b"first\nsecond\r\nthird";
        let mut rd = BufReader::new(&input[..]);
        let mut buf = Vec::new();
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::Line(ref s) if s == "first"
        ));
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::Line(ref s) if s == "second"
        ));
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::Line(ref s) if s == "third"
        ));
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::Eof
        ));

        let long = b"{\"id\":7,0123456789abcdefX\nnext\n";
        let mut rd = BufReader::new(&long[..]);
        let LineRead::TooLong { head, .. } = read_bounded_line(&mut rd, &mut buf, 16).await? else {
            return Err("expected an oversized line".into());
        };
        assert!(head.starts_with(b"{\"id\":7,0123456789"));
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::Line(ref s) if s == "next"
        ));

        let mut split = vec![b'a'; 200];
        split.extend_from_slice(b"\"id\": 9}\nnext\n");
        let mut rd = BufReader::with_capacity(8, &split[..]);
        let LineRead::TooLong { head, tail } = read_bounded_line(&mut rd, &mut buf, 16).await?
        else {
            return Err("expected an oversized line".into());
        };
        assert_eq!(head.len(), EDGE_KEEP);
        assert!(tail.len() <= EDGE_KEEP && tail.ends_with(b"\"id\": 9}"));
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::Line(ref s) if s == "next"
        ));

        let long_no_nl = [b'a'; 64];
        let mut rd = BufReader::with_capacity(8, &long_no_nl[..]);
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::TooLong { .. }
        ));
        assert!(matches!(
            read_bounded_line(&mut rd, &mut buf, 16).await?,
            LineRead::Eof
        ));
        Ok(())
    }

    #[test]
    fn scan_id_finds_a_numeric_json_rpc_id() {
        assert_eq!(scan_id(br#"{"id":12,"jsonrpc":"2.0","result":{"#), Some(12));
        assert_eq!(scan_id(br#"aaaa"},"jsonrpc":"2.0","id" : 3}"#), Some(3));
        assert_eq!(scan_id(br#"{"jsonrpc":"2.0","result":{"content":[{"#), None);
        assert_eq!(scan_id(br#"{"id":"abc","#), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn call_removes_pending_and_uses_fallback_message_when_out_channel_closed() -> TestResult
    {
        let (out, rx) = mpsc::unbounded_channel();
        drop(rx);
        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", ":"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let link = Link {
            out,
            pending: Arc::default(),
            next: AtomicU64::new(1),
            dead: Arc::new(AtomicBool::new(false)),
            gone: Arc::new(Notify::new()),
            why: Arc::new(Mutex::new(String::new())),
            child: Mutex::new(Some(child)),
            stdin_stop: CancellationToken::new(),
        };
        let err = link
            .call(
                "ping",
                json!({}),
                &CancellationToken::new(),
                Duration::from_secs(5),
            )
            .await
            .err()
            .ok_or("expected closed error")?;
        assert!(
            matches!(err, Fail::Closed(ref m) if !m.is_empty()),
            "expected non-empty closed error, got {err:?}"
        );
        assert!(
            link.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty(),
            "pending map leaked an entry after out.send failure"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn concurrent_calls_during_immediate_process_exit_never_hang_or_leak() -> TestResult {
        let dir = tempfile::tempdir()?;
        for _ in 0..20 {
            let (tx, _rx) = mpsc::unbounded_channel();
            let link = Arc::new(Link::open(
                "/bin/sh",
                &["-c".into(), ":".into()],
                &[],
                dir.path(),
                tx,
            )?);
            let calls: Vec<_> = (0..4)
                .map(|_| {
                    let link = Arc::clone(&link);
                    tokio::spawn(async move {
                        link.call(
                            "ping",
                            json!({}),
                            &CancellationToken::new(),
                            Duration::from_secs(5),
                        )
                        .await
                    })
                })
                .collect();
            for handle in calls {
                let res = tokio::time::timeout(Duration::from_secs(2), handle).await??;
                assert!(matches!(res, Err(Fail::Closed(ref m)) if !m.is_empty()));
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), link.closed()).await?;
            assert!(
                link.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_empty()
            );
        }
        Ok(())
    }
}
