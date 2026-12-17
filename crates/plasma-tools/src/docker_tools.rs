use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_util::sync::CancellationToken;

use crate::docker::Runner;
use crate::{Error, Output, ToolSpec};

const OUTPUT: usize = 30_000;
const FILE_BYTES: usize = 4 * 1024 * 1024;
const NAMES: [&str; 4] = ["shell", "read", "write", "edit"];

pub fn supports(name: &str) -> bool {
    NAMES.contains(&name)
}

pub fn specs() -> Vec<ToolSpec> {
    crate::all().into_iter().filter(|s| supports(s.name)).map(|mut s| {
        match s.name {
            "shell" => {
                s.description = "Run a foreground sh command in the sandbox. cwd must be under /workspace. No stdin, background, or wait. Timeout in ms (default 120000, max 600000); interruption stops the whole sandbox.";
                s.schema["required"] = json!(["command"]);
                if let Some(props) = s.schema["properties"].as_object_mut() {
                    props.remove("wait");
                    props.remove("run_in_background");
                }
            }
            "write" => s.description = "Create or atomically replace a UTF-8 file under /workspace (4 MiB maximum).",
            "edit" => s.description = "Replace exact text in a UTF-8 file under /workspace (4 MiB maximum); old must match uniquely unless all is true.",
            "read" => s.description = "Read numbered lines of a UTF-8 file under /workspace (4 MiB maximum). offset is 1-based or negative from the end. At most 2000 lines per call.",
            _ => unreachable!(),
        }
        s.schema["additionalProperties"] = json!(false);
        s
    }).collect()
}

fn request(name: &str, args: &Value) -> Result<Duration, Error> {
    let (keys, strings): (&[&str], &[&str]) = match name {
        "shell" => (&["command", "timeout", "cwd"], &["command"]),
        "read" => (&["path", "offset", "limit"], &["path"]),
        "write" => (&["path", "content"], &["path", "content"]),
        "edit" => (&["path", "old", "new", "all"], &["path", "old", "new"]),
        _ => return Err(Error::Unknown(name.into())),
    };
    let obj = args
        .as_object()
        .ok_or_else(|| Error::Args("expected an object".into()))?;
    for key in obj.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(Error::Args(format!("unsupported {name} field: {key}")));
        }
    }
    for &key in strings {
        let s = args[key]
            .as_str()
            .ok_or_else(|| Error::Args(format!("expected string: {key}")))?;
        let max = if key == "command" {
            120_000
        } else {
            FILE_BYTES
        };
        if s.len() > max || s.contains('\0') {
            return Err(Error::Args(format!("{key} too large or contains NUL")));
        }
    }
    if name == "edit" && (args["old"].as_str() == Some("") || args["old"] == args["new"]) {
        return Err(Error::Args(
            "old must be nonempty and different from new".into(),
        ));
    }
    if obj.get("offset").is_some_and(|v| v.as_i64().is_none())
        || obj.get("limit").is_some_and(|v| v.as_u64().is_none())
        || obj.get("all").is_some_and(|v| !v.is_boolean())
    {
        return Err(Error::Args("invalid offset, limit or all".into()));
    }
    if let Some(path) = obj.get(if name == "shell" { "cwd" } else { "path" }) {
        let path = path
            .as_str()
            .ok_or_else(|| Error::Args("expected a workspace path".into()))?;
        let rel = path.strip_prefix("/workspace/").unwrap_or(path);
        if path.is_empty()
            || path.contains('\0')
            || path.len() > 4096
            || (rel.starts_with('/') && !(name == "shell" && path == "/workspace"))
            || rel.split('/').any(|p| p == "..")
            || (name != "shell" && matches!(rel.rsplit('/').next(), Some("" | ".")))
        {
            return Err(Error::Args(
                "expected a path under /workspace without '..'".into(),
            ));
        }
    }
    let ms = match obj.get("timeout") {
        None => 120_000,
        Some(v) => v
            .as_u64()
            .filter(|v| (1..=600_000).contains(v))
            .ok_or_else(|| Error::Args("timeout must be 1..600000 milliseconds".into()))?,
    };
    Ok(Duration::from_millis(ms))
}

const HELPER: &str = r#"
import ctypes, json, os, secrets, stat, subprocess, sys

op, maximum, output = sys.argv[1:]
maximum, output = int(maximum), int(output)
a = json.load(sys.stdin.buffer)

def perform():
    path = a.get('cwd', '.') if op == 'shell' else a['path']
    if path == '/workspace': path = '.'
    if path.startswith('/workspace/'): path = path[len('/workspace/'):]
    parts = [p for p in path.split('/') if p not in ('', '.')]
    if path.startswith('/') or '..' in parts: raise ValueError('invalid workspace path')
    directory = os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY
    parent = os.open('/workspace', directory)
    for part in (parts if op == 'shell' else parts[:-1]):
        if op == 'write':
            try: os.mkdir(part, dir_fd=parent)
            except FileExistsError: pass
        child = os.open(part, directory, dir_fd=parent)
        os.close(parent)
        parent = child
    if op == 'shell':
        os.fchdir(parent)
        if ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) != 0:
            raise ValueError('cannot supervise shell descendants')
        rc = subprocess.call(['/bin/sh', '-c', a['command']], stdin=subprocess.DEVNULL, stderr=1)
        stopped = False
        while True:
            for p in os.listdir('/proc'):
                try:
                    with open('/proc/%s/stat' % p) as f: ppid = int(f.read().rsplit(')', 1)[1].split()[1])
                    if ppid == os.getpid():
                        os.kill(int(p), 9)
                        stopped = True
                except (OSError, ValueError, IndexError): pass
            try: os.waitpid(-1, 0)
            except ChildProcessError: break
        if stopped: print('(background processes stopped)')
        return rc if rc >= 0 else 128 - rc
    name = parts[-1]
    try:
        f = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    except FileNotFoundError:
        if op != 'write': raise
        mode = 0o644
    else:
        info = os.fstat(f)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise ValueError('expected a regular, non-linked file')
        with os.fdopen(f, 'rb') as src:
            mode = info.st_mode & 0o777
            if op != 'write':
                raw = src.read(maximum + 1)
                if len(raw) > maximum or b'\0' in raw: raise ValueError('file too large or binary')
                text = raw.decode('utf-8')
    if op == 'read':
        lines = text.split('\n')
        if not lines[-1]: lines.pop()
        start = a.get('offset', 1)
        start = max(1, len(lines) + 1 + start if start < 0 else start)
        limit = min(2000, a.get('limit', 2000))
        used = 0
        for i in range(start, min(start + limit, len(lines) + 1)):
            line = lines[i-1]
            if line.endswith('\r'): line = line[:-1]
            row = (str(i) + '\t' + line[:2000] + ('...' if len(line) > 2000 else '') + '\n').encode()
            if used + len(row) > output - 100:
                print('(more lines; continue with offset %d)' % i, flush=True)
                break
            sys.stdout.buffer.write(row)
            used += len(row)
        else:
            if not used: print('(no lines in range)')
            if start + limit <= len(lines): print('(more lines; continue with offset %d)' % (start + limit))
        return 0
    if op == 'edit':
        old, new = a['old'], a['new']
        first = text.find(old)
        if first < 0: raise ValueError('old text not found')
        if not a.get('all') and text.find(old, first + 1) >= 0: raise ValueError('old text is not unique')
        count = text.count(old)
        if len(raw) + count * (len(new.encode()) - len(old.encode())) > maximum:
            raise ValueError('result exceeds file size limit')
        data = text.replace(old, new).encode()
    else:
        data = a['content'].encode()
    temp = '.plasma-' + secrets.token_hex(16)
    f = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=parent)
    try:
        with os.fdopen(f, 'wb') as dst:
            dst.write(data)
            os.fchmod(f, mode)
        os.replace(temp, name, src_dir_fd=parent, dst_dir_fd=parent)
    finally:
        try: os.unlink(temp, dir_fd=parent)
        except FileNotFoundError: pass
    print('Wrote %d bytes' % len(data))
    return 0

try:
    rc = perform()
except (OSError, ValueError) as err:
    print('tool error:', err, file=sys.stderr)
    sys.exit(64)
print('plasma-status:%d' % rc, file=sys.stderr)
"#;

async fn capture(
    mut stream: impl AsyncRead + Unpin,
    cap: usize,
) -> std::io::Result<(Vec<u8>, usize)> {
    let mut kept = Vec::new();
    let mut total = 0usize;
    let mut buf = [0; 8192];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            return Ok((kept, total));
        }
        total = total.saturating_add(n);
        kept.extend_from_slice(&buf[..n]);
        if kept.len() >= cap * 2 {
            kept.drain(..kept.len() - cap);
        }
        if n < buf.len() {
            tokio::task::yield_now().await;
        }
    }
}

fn bounded_text(bytes: &[u8], cap: usize) -> String {
    let slice = &bytes[bytes.len().saturating_sub(cap)..];
    let text = String::from_utf8_lossy(slice);
    let mut start = text.len().saturating_sub(cap);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

fn pipe_error() -> Error {
    Error::Failed("missing Docker CLI pipe".into())
}

async fn interrupt(r: &Runner, why: String) -> Error {
    let mut cmd = Command::from(r.cmd());
    cmd.args(["kill", &r.container])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let state = match timeout(Duration::from_secs(10), cmd.status()).await {
        Ok(Ok(s)) if s.success() => "sandbox stopped; resume it before running another tool",
        _ => "sandbox stop unconfirmed; verify the container state before resuming",
    };
    Error::Failed(format!("{why}; {state}"))
}

pub async fn run(
    r: &Runner,
    name: &str,
    args: Value,
    cancel: CancellationToken,
) -> Result<Output, Error> {
    let duration = request(name, &args)?;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let cancel = cancel.child_token();
    let _guard = cancel.clone().drop_guard();
    let deadline = Instant::now() + duration;
    let validation = r.clone();
    tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Cancelled),
        () = sleep_until(deadline) => return Err(Error::Failed("sandbox validation timed out".into())),
        result = tokio::task::spawn_blocking(move || validation.validate()) => {
            result.map_err(|e| Error::Failed(e.to_string()))?.map_err(Error::Failed)?;
        }
    }
    let mut cmd = Command::from(r.cmd());
    cmd.args([
        "exec",
        "-i",
        "--user",
        "1000:1000",
        "--workdir",
        "/workspace",
        &r.container,
        "/usr/bin/env",
        "-i",
        "PATH=/usr/local/bin:/usr/bin:/bin",
        "HOME=/tmp",
        "LC_ALL=C",
        "python3",
        "-I",
        "-S",
        "-X",
        "utf8",
        "-c",
        HELPER,
        name,
    ])
    .arg(FILE_BYTES.to_string())
    .arg(OUTPUT.to_string())
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    let r = r.clone();
    let shell = name == "shell";
    let input = serde_json::to_vec(&args).map_err(|e| Error::Args(e.to_string()))?;
    tokio::spawn(async move {
        if cancel.is_cancelled() { return Err(Error::Cancelled); }
        if Instant::now() >= deadline { return Err(Error::Failed("sandbox tool timed out before launch".into())); }
        let mut child = cmd.spawn().map_err(|e| Error::Failed(e.to_string()))?;
        let mut stdin = child.stdin.take().ok_or_else(pipe_error)?;
        let stdout = child.stdout.take().ok_or_else(pipe_error)?;
        let stderr = child.stderr.take().ok_or_else(pipe_error)?;
        let completion = async {
            let send = async move { stdin.write_all(&input).await?; stdin.shutdown().await };
            let (_, out, err, status) = tokio::try_join!(send, capture(stdout, OUTPUT), capture(stderr, 4096), child.wait())?;
            Ok::<_, std::io::Error>((out, bounded_text(&err.0, 4096), status))
        };
        let why = tokio::select! {
            biased;
            () = cancel.cancelled() => "tool cancelled".to_owned(),
            () = sleep_until(deadline) => "tool timed out".to_owned(),
            result = completion => match result {
                Err(e) => format!("Docker exec failed: {e}"),
                Ok((_, err, status)) if status.code() == Some(64) && err.starts_with("tool error:") => return Err(Error::Failed(err.trim_end().into())),
                Ok(((bytes, total), err, status)) => {
                    let code = err.trim_end().strip_prefix("plasma-status:").and_then(|s| s.parse::<u8>().ok());
                    if let Some(code) = code.filter(|_| status.success()) {
                        let text = bounded_text(&bytes, OUTPUT);
                        let omitted = total.saturating_sub(OUTPUT);
                        let text = if omitted > 0 { format!("(first {omitted} bytes dropped)\n{text}") } else { text };
                        let text = if shell { format!("{}\nExit code: {code}", text.trim_end_matches('\n')) } else {text};
                        return Ok(Output { text, exit: shell.then_some(i32::from(code)), metadata: json!({"truncated": omitted > 0, "output_bytes":total}), ..Output::default() });
                    }
                    format!("Docker exec ended without a tool result ({status}): {}", err.trim_end())
                }
            }
        };
        let _ = child.start_kill();
        Err(interrupt(&r, why).await)
    }).await.map_err(|e| Error::Failed(e.to_string()))?
}
