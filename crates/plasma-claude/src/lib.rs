//! Run one Claude Code turn with `Runner::start`, then drain `next_event` until
//! it returns `None`. Inspect `Event::Result` for Claude-level errors. Use the
//! init event's session ID in `Options::resume` to continue a session.
//!
//! Claude runs its own tools. Plasma tools need a separate MCP adapter configured
//! with `Options::mcp_config` and permission rules in `Options::allowed_tools`.
//! There is no interactive permission callback or Plasma dispatcher bridge.
//! The CLI inherits settings and authentication; this crate does not sandbox it.
//! Unanswered permissions are denied, requiring Claude Code 2.1.259 or newer.
//! The caller must enforce timeouts and cancel or drop the runner on errors.
//!
//! On Unix cancellation kills the process group; elsewhere it kills only the
//! child. Stderr is bounded and included in exit errors; output lines are capped.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::task::JoinHandle;

const MAX_LINE: usize = 16 * 1024 * 1024;
const STDERR_KEEP: usize = 16 * 1024;

/// Options for one non-interactive Claude Code turn. Authentication is inherited
/// from the environment and Claude's own configuration.
#[derive(Debug, Clone)]
pub struct Options {
    pub executable: PathBuf,
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub resume: Option<String>,
    pub system_prompt: Option<String>,
    /// Claude built-in tool names; an empty list disables built-in tools.
    pub tools: Option<Vec<String>>,
    /// Tool permission patterns pre-approved by Claude, including MCP tools.
    pub allowed_tools: Vec<String>,
    /// A Claude MCP configuration file path or JSON string.
    pub mcp_config: Option<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl Options {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            executable: "claude".into(),
            cwd: cwd.into(),
            model: None,
            resume: None,
            system_prompt: None,
            tools: None,
            allowed_tools: Vec::new(),
            mcp_config: None,
            env: Vec::new(),
        }
    }
}

/// The complete JSON object is retained, including fields added by the CLI.
/// `Stream` contains partial API events; `Assistant` contains complete messages.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    System(Value),
    Assistant(Value),
    User(Value),
    Stream(Value),
    Result(Value),
    Other(Value),
}

impl Event {
    pub fn parse(line: &[u8]) -> Result<Self, Error> {
        let value: Value = serde_json::from_slice(line).map_err(Error::Json)?;
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or(Error::MissingType)?;
        Ok(match kind {
            "system" => Self::System(value),
            "assistant" => Self::Assistant(value),
            "user" => Self::User(value),
            "stream_event" => Self::Stream(value),
            "result" => Self::Result(value),
            _ => Self::Other(value),
        })
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    MissingType,
    LineTooLong,
    MissingResult { stderr: String },
    Exit { status: ExitStatus, stderr: String },
    InputTask(tokio::task::JoinError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "Claude process I/O: {e}"),
            Self::Json(e) => write!(f, "invalid Claude stream JSON: {e}"),
            Self::MissingType => write!(f, "Claude stream event has no string type"),
            Self::LineTooLong => write!(f, "Claude stream line exceeds {MAX_LINE} bytes"),
            Self::MissingResult { stderr } => {
                write!(f, "Claude stream ended without a result: {stderr}")
            }
            Self::Exit { status, stderr } => write!(f, "Claude exited with {status}: {stderr}"),
            Self::InputTask(e) => write!(f, "Claude input task failed: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// A single turn. Drain `next_event` through `None` to check the exit status.
/// Dropping or cancelling the runner terminates its process group on Unix.
pub struct Runner {
    child: Child,
    pid: Option<u32>,
    stdout: BufReader<ChildStdout>,
    line: Vec<u8>,
    input: Option<JoinHandle<io::Result<()>>>,
    stderr_task: JoinHandle<()>,
    stderr: Arc<Mutex<Vec<u8>>>,
    result_seen: bool,
    finished: bool,
}

impl Runner {
    pub fn start(options: &Options, prompt: impl Into<String>) -> Result<Self, Error> {
        let mut cmd = Command::new(&options.executable);
        cmd.args([
            "--print",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompts",
            "none",
        ])
        .current_dir(&options.cwd)
        .envs(options.env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        if let Some(model) = &options.model {
            cmd.arg("--model").arg(model);
        }
        if let Some(resume) = &options.resume {
            cmd.arg("--resume").arg(resume);
        }
        if let Some(system) = &options.system_prompt {
            cmd.arg("--system-prompt").arg(system);
        }
        if let Some(tools) = &options.tools {
            cmd.arg("--tools").arg(tools.join(","));
        }
        if let Some(config) = &options.mcp_config {
            cmd.arg("--mcp-config").arg(config);
        }
        if !options.allowed_tools.is_empty() {
            cmd.arg("--allowed-tools")
                .arg(options.allowed_tools.join(","));
        }
        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("missing stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing stdout"))?;
        let mut stderr_pipe = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("missing stderr"))?;
        let prompt = prompt.into();
        let input = tokio::spawn(async move {
            let mut stdin = stdin;
            stdin.write_all(prompt.as_bytes()).await?;
            stdin.shutdown().await
        });
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let tail = Arc::clone(&stderr);
        let stderr_task = tokio::spawn(async move {
            let mut buf = [0; 4096];
            while let Ok(n @ 1..) = stderr_pipe.read(&mut buf).await {
                let mut tail = tail.lock().unwrap_or_else(|e| e.into_inner());
                tail.extend_from_slice(&buf[..n]);
                let excess = tail.len().saturating_sub(STDERR_KEEP);
                tail.drain(..excess);
            }
        });
        Ok(Self {
            child,
            pid,
            stdout: BufReader::new(stdout),
            line: Vec::new(),
            input: Some(input),
            stderr_task,
            stderr,
            result_seen: false,
            finished: false,
        })
    }

    /// Reads one JSON line. Safe to cancel and call again; partial bytes are retained.
    pub async fn next_event(&mut self) -> Result<Option<Event>, Error> {
        if self.finished {
            return Ok(None);
        }
        loop {
            let buf = self.stdout.fill_buf().await?;
            if buf.is_empty() {
                if !self.line.is_empty() {
                    let line = std::mem::take(&mut self.line);
                    let event = Event::parse(&line)?;
                    self.result_seen |= matches!(event, Event::Result(_));
                    return Ok(Some(event));
                }
                let status = self.child.wait().await?;
                self.pid = None;
                if let Some(input) = &mut self.input {
                    let result = input.await.map_err(Error::InputTask)?;
                    self.input = None;
                    if status.success() {
                        result?;
                    }
                }
                let _ = tokio::time::timeout(
                    std::time::Duration::from_millis(100),
                    &mut self.stderr_task,
                )
                .await;
                let stderr =
                    String::from_utf8_lossy(&self.stderr.lock().unwrap_or_else(|e| e.into_inner()))
                        .into_owned();
                self.finished = true;
                if !status.success() {
                    return Err(Error::Exit { status, stderr });
                }
                if !self.result_seen {
                    return Err(Error::MissingResult { stderr });
                }
                return Ok(None);
            }
            let len = buf
                .iter()
                .position(|b| *b == b'\n')
                .map_or(buf.len(), |n| n + 1);
            if self.line.len().saturating_add(len) > MAX_LINE {
                return Err(Error::LineTooLong);
            }
            self.line.extend_from_slice(&buf[..len]);
            let complete = buf[len - 1] == b'\n';
            self.stdout.consume(len);
            if complete {
                let line = std::mem::take(&mut self.line);
                let event = Event::parse(&line)?;
                self.result_seen |= matches!(event, Event::Result(_));
                return Ok(Some(event));
            }
        }
    }

    pub async fn cancel(&mut self) -> Result<(), Error> {
        self.kill();
        self.child.wait().await?;
        self.pid = None;
        self.finished = true;
        Ok(())
    }

    fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid.and_then(|pid| i32::try_from(pid).ok()) {
            use nix::sys::signal::{Signal, killpg};
            use nix::unistd::Pid;
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
        let _ = self.child.start_kill();
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        if self.pid.is_some() {
            self.kill();
        }
        if let Some(input) = &self.input {
            input.abort();
        }
        self.stderr_task.abort();
    }
}
