use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::rpc::{self, Fail, Kind};

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Fail>>>>>;

const STDERR_KEEP: usize = 2048;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A server child process in its own process group (on Windows, killed with
/// `taskkill /T`). Dropping the link kills the whole tree, so nothing outlives the kernel.
pub(crate) struct Link {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    dead: Arc<AtomicBool>,
    gone: Arc<Notify>,
    why: Arc<Mutex<String>>,
    pid: Option<u32>,
    _child: Child,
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
        let mut cmd = crate::launch::command(command, args, env).map_err(Fail::Closed)?;
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = tokio::process::Command::new(command);
            c.args(args);
            c
        };
        cmd.envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir(cwd)
            .stdin(Stdio::piped())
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
        let pid = child.id();
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(mut stdin), Some(stdout), Some(mut stderr)) = pipes else {
            return Err(Fail::Closed("the child has no stdio pipes".into()));
        };
        let (out, mut lines) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Arc::default();
        let dead = Arc::new(AtomicBool::new(false));
        let gone = Arc::new(Notify::new());
        let why = Arc::new(Mutex::new(String::new()));
        tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });
        let tail = Arc::new(Mutex::new(String::new()));
        {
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
            });
        }
        {
            let (pending, dead, gone, why, out) = (
                Arc::clone(&pending),
                Arc::clone(&dead),
                Arc::clone(&gone),
                Arc::clone(&why),
                out.clone(),
            );
            tokio::spawn(async move {
                let mut rd = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = rd.next_line().await {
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
                let stderr = tail.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let stderr = stderr.trim();
                let msg = if stderr.is_empty() {
                    "the process exited".to_owned()
                } else {
                    format!("the process exited: {stderr}")
                };
                *why.lock().unwrap_or_else(PoisonError::into_inner) = msg.clone();
                dead.store(true, Ordering::Release);
                let all: Vec<_> = pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .drain()
                    .collect();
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
            pid,
            _child: child,
        })
    }

    fn closed_err(&self) -> Fail {
        Fail::Closed(
            self.why
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        )
    }

    pub(crate) async fn call(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        if self.dead.load(Ordering::Acquire) {
            return Err(self.closed_err());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, tx);
        if self
            .out
            .send(rpc::request(id, method, &params).to_string())
            .is_err()
        {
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
}

impl Drop for Link {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok()) {
            use nix::sys::signal::{Signal, killpg};
            use nix::unistd::Pid;
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
        #[cfg(windows)]
        if let Some(pid) = self.pid {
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
}
