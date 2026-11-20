//! Owner-only, redacted diagnostics.
//!
//! The log lives next to the rest of the client's data, is created with mode
//! 0600, rotates once at a fixed size and never records transcript bodies
//! unless the operator opts in. Every line is redacted before it reaches the
//! file: a password that appears in a handshake error or an `Authorization`
//! header must not survive here.

use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Rotate once the file reaches two mebibytes.
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

/// A logger rooted at one file. `path` is `None` when no home directory is
/// known, which makes every call a no-op instead of a failure.
#[derive(Debug, Clone)]
pub struct Logger {
    path: Option<PathBuf>,
    transcript: bool,
    cap: u64,
    client: String,
}

impl Logger {
    /// The real log, with transcript bodies off unless explicitly enabled.
    pub fn init() -> Self {
        let Some(path) = path() else {
            return Self::disabled();
        };
        let transcript = std::env::var("PLASMA_LOG_TRANSCRIPT")
            .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
        Self::new(path, transcript, MAX_LOG_BYTES)
    }

    pub fn disabled() -> Self {
        Self {
            path: None,
            transcript: false,
            cap: MAX_LOG_BYTES,
            client: client_id(),
        }
    }

    pub fn new(path: PathBuf, transcript: bool, cap: u64) -> Self {
        Self {
            path: Some(path),
            transcript,
            cap: cap.max(1),
            client: client_id(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn transcript_enabled(&self) -> bool {
        self.transcript
    }

    /// The id that prefixes every line, so clients sharing the file stay apart.
    pub fn client(&self) -> &str {
        &self.client
    }

    /// Append one diagnostic line. Redaction happens here, not at the call site.
    pub fn event(&self, message: &str) {
        let line = format!("{} {} {}\n", timestamp(), self.client, redact(message));
        let _ = self.append(&line);
    }

    /// Log execution problems, not the routine lifecycle of every prompt.
    /// Reading this log during a session shouldn't make every successful
    /// turn change it again.
    pub fn session_event(&self, event: &plasma_protocol::Event) {
        let kind = event.event_type.as_str();
        match kind {
            "session.execution.started" | "session.execution.succeeded" => return,
            "session.status"
                if matches!(event.data["status"]["type"].as_str(), Some("busy" | "idle")) =>
            {
                return;
            }
            "session.status" => {}
            _ if kind.starts_with("session.execution") => {}
            _ => return,
        }
        let sid = event.data["sessionID"].as_str().unwrap_or("-");
        self.event(&format!("event {kind} {sid}"));
    }

    /// Append a transcript body. Off by default, and still redacted.
    pub fn transcript(&self, body: &str) {
        if !self.transcript {
            return;
        }
        self.event(&format!("transcript {}", redact(body)));
    }

    fn append(&self, line: &str) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
            #[cfg(unix)]
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
        self.rotate_if_needed(path)?;
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(path)?;
        // `mode` only applies on creation; a pre-existing file is narrowed too.
        // Windows has no mode bits: the profile directory's ACL is the boundary.
        #[cfg(unix)]
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        file.write_all(line.as_bytes())
    }

    fn rotate_if_needed(&self, path: &Path) -> io::Result<()> {
        let size = std::fs::metadata(path).map_or(0, |metadata| metadata.len());
        if size < self.cap {
            return Ok(());
        }
        let rotated = path.with_file_name(format!(
            "{}.1",
            path.file_name()
                .map_or_else(|| "tui.log".into(), |name| name.to_string_lossy())
        ));
        if std::fs::remove_file(&rotated).is_ok() || !rotated.exists() {
            std::fs::rename(path, &rotated)?;
        }
        Ok(())
    }
}

/// The process id plus a per-process counter.
fn client_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "client={}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The longest connection error cause kept in one line.
const MAX_CAUSE_CHARS: usize = 240;

/// One connection change: `phase` is `subscribe` or `read`, and the cause is
/// redacted before it is cut, so a cut never exposes part of a secret.
pub fn connection_line(phase: &str, status: &str, attempt: u32, error: Option<&str>) -> String {
    let line = format!("connection {status} attempt={attempt} phase={phase}");
    let Some(error) = error else {
        return line;
    };
    let cause = redact(error);
    let cause = match cause.char_indices().nth(MAX_CAUSE_CHARS) {
        Some((end, _)) => format!("{}…", &cause[..end]),
        None => cause,
    };
    format!("{line} cause={cause:?}")
}

/// `$XDG_DATA_HOME/plasma/log/tui.log`, else
/// `<home>/.local/share/plasma/log/tui.log`.
pub fn path() -> Option<PathBuf> {
    if let Some(directory) = std::env::var_os("XDG_DATA_HOME") {
        return Some(
            PathBuf::from(directory)
                .join("plasma")
                .join("log")
                .join("tui.log"),
        );
    }
    crate::config::home().map(|home| {
        home.join(".local")
            .join("share")
            .join("plasma")
            .join("log")
            .join("tui.log")
    })
}

/// The message printed after a panic restored the terminal.
pub fn crash_message(path: Option<&Path>) -> String {
    match path {
        Some(path) => format!("plasma-tui crashed. Diagnostics: {}", path.display()),
        None => "plasma-tui crashed.".to_string(),
    }
}

/// Compose a panic hook after the terminal's own hook, so the restore runs
/// first, the report is written to the log, and the last line names the file.
///
/// The process exits after the report. Tokio catches a panic in a spawned task
/// and keeps the main loop running; after the restore that loop would draw
/// onto a cooked terminal with a dead effect or event task.
pub fn install_panic_hook(logger: Logger) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        logger.event(&format!("panic: {info}"));
        let _ = writeln!(std::io::stderr(), "{}", crash_message(logger.path()));
        std::process::exit(PANIC_EXIT_CODE);
    }));
}

/// The exit status after a panic, matching Rust's default for a panicking
/// main thread.
pub const PANIC_EXIT_CODE: i32 = 101;

fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Keys whose `:`/`=` value is always a secret.
const SECRET_KEYS: &[&str] = &[
    "authorization",
    "password",
    "passwd",
    "secret",
    "client_secret",
    "client-secret",
    "api_key",
    "api-key",
    "apikey",
    "access_key",
    "access-key",
    "auth_token",
    "auth-token",
    "access_token",
    "access-token",
    "refresh_token",
    "refresh-token",
    "token",
];

/// Prefixes that can only belong to a credential.
const SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "sk_live_",
    "sk_test_",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "AKIA",
    "npm_",
];

const REPLACEMENT: &str = "[redacted]";

/// Strip credentials out of one line.
///
/// Covers `Authorization: Basic …`, `Bearer …`/`Basic …` tokens, every
/// `secret=…`-shaped pair and the common key prefixes. Values are replaced, the
/// key and any surrounding quoting are kept so the line still reads.
pub fn redact(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let Some(found) = next_secret(input, &lower, index) else {
            out.push_str(&input[index..]);
            break;
        };
        out.push_str(&input[index..found.start]);
        out.push_str(&found.replacement);
        index = found.end;
    }
    out
}

struct Found {
    start: usize,
    end: usize,
    replacement: String,
}

fn next_secret(input: &str, lower: &str, from: usize) -> Option<Found> {
    let mut best: Option<Found> = None;
    for key in SECRET_KEYS {
        if let Some(found) = secret_pair(input, lower, from, key) {
            keep_earliest(&mut best, found);
        }
    }
    for prefix in SECRET_PREFIXES {
        if let Some(found) = secret_token(lower, from, prefix) {
            keep_earliest(&mut best, found);
        }
    }
    if let Some(found) = marked_token(input, lower, from) {
        keep_earliest(&mut best, found);
    }
    best
}

fn keep_earliest(best: &mut Option<Found>, candidate: Found) {
    let replace = best
        .as_ref()
        .is_none_or(|current| candidate.start < current.start);
    if replace {
        *best = Some(candidate);
    }
}

/// `key: value` or `key=value`, with or without JSON quoting.
fn secret_pair(input: &str, lower: &str, from: usize, key: &str) -> Option<Found> {
    let mut search = from;
    let (start, after_key, value_start, mut end, quote) = loop {
        let start = find_key(lower, key, search)?;
        let after_key = start + key.len();
        if let Some((value_start, quote)) = assignment(lower, after_key) {
            let (end, quote) = scan_value(lower, value_start, quote);
            if end > value_start {
                break (start, after_key, value_start, end, quote);
            }
        }
        search = after_key;
    };
    let value = &lower[value_start..end];
    // `Authorization: Basic abc` and `token: Bearer abc` hide two tokens.
    if quote.is_none() && matches!(value, "basic" | "bearer" | "token") {
        let mut next = end;
        let bytes = lower.as_bytes();
        while next < bytes.len() && bytes[next].is_ascii_whitespace() {
            next += 1;
        }
        let (token_end, _) = scan_value(lower, next, None);
        if token_end > next {
            end = token_end;
        }
    }
    if let Some(quote) = quote
        && lower.as_bytes().get(end) == Some(&(quote as u8))
    {
        end += 1;
    }
    let separator = &input[after_key..value_start];
    let replacement = format!("{}{separator}{REPLACEMENT}", &input[start..after_key]);
    let quoted = quote.map_or_else(String::new, |quote| quote.to_string());
    Some(Found {
        start,
        end,
        replacement: format!("{replacement}{quoted}"),
    })
}

/// The value start after `key`, following an optional closing quote, spaces and
/// one `:` or `=`, then an optional opening quote.
fn assignment(lower: &str, after_key: usize) -> Option<(usize, Option<char>)> {
    let bytes = lower.as_bytes();
    let mut index = after_key;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if matches!(bytes.get(index), Some(b'"' | b'\'')) {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
    }
    if !matches!(bytes.get(index), Some(b':' | b'=')) {
        return None;
    }
    index += 1;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let quote = match bytes.get(index) {
        Some(b'"') => Some('"'),
        Some(b'\'') => Some('\''),
        _ => None,
    };
    if quote.is_some() {
        index += 1;
    }
    Some((index, quote))
}

fn scan_value(lower: &str, start: usize, quote: Option<char>) -> (usize, Option<char>) {
    let bytes = lower.as_bytes();
    let mut index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(quote) = quote {
            if byte == b'\\' {
                index = (index + 2).min(bytes.len());
                continue;
            }
            if byte == quote as u8 {
                return (index, Some(quote));
            }
            index += 1;
            continue;
        }
        if byte.is_ascii_whitespace() || matches!(byte, b',' | b'}' | b']' | b';' | b'&') {
            break;
        }
        index += 1;
    }
    (index, quote)
}

/// A prefixed credential such as `sk-…`, from the prefix to the end of its token.
fn secret_token(lower: &str, from: usize, prefix: &str) -> Option<Found> {
    let start = find_word(lower, &prefix.to_ascii_lowercase(), from)?;
    let mut end = start + prefix.len();
    let bytes = lower.as_bytes();
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'-'))
    {
        end += 1;
    }
    if end.saturating_sub(start + prefix.len()) < 8 {
        return None;
    }
    Some(Found {
        start,
        end,
        replacement: REPLACEMENT.to_string(),
    })
}

/// `Bearer …` or `Basic …` without a key.
fn marked_token(input: &str, lower: &str, from: usize) -> Option<Found> {
    let mut best: Option<usize> = None;
    for marker in ["bearer", "basic"] {
        if let Some(start) = find_word(lower, marker, from) {
            best = Some(best.map_or(start, |current| current.min(start)));
        }
    }
    let start = best?;
    let bytes = lower.as_bytes();
    let mut index = start;
    while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let (end, _) = scan_value(lower, index, None);
    if end == index {
        return None;
    }
    Some(Found {
        start,
        end,
        replacement: format!(
            "{} {REPLACEMENT}",
            &input[start..start + marker_len(input, start)]
        ),
    })
}

fn marker_len(input: &str, start: usize) -> usize {
    input[start..]
        .find(char::is_whitespace)
        .unwrap_or(input.len() - start)
}

/// Find an ASCII needle at a word boundary.
fn find_word(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    find_bounded(haystack, needle, from, is_word_byte)
}

/// Find a secret key, which may end an identifier: `PLASMA_PASSWORD` and
/// `X-Api-Key` hold `password` and `api-key` after a `_` or `-`. Only an
/// alphanumeric byte before the key blocks a match.
fn find_key(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    find_bounded(haystack, needle, from, |byte: u8| {
        byte.is_ascii_alphanumeric()
    })
}

fn find_bounded(
    haystack: &str,
    needle: &str,
    from: usize,
    joins_left: fn(u8) -> bool,
) -> Option<usize> {
    let mut search = from;
    while search <= haystack.len() {
        let offset = haystack.get(search..)?.find(needle)?;
        let start = search + offset;
        let end = start + needle.len();
        let before = start == 0 || !joins_left(haystack.as_bytes()[start - 1]);
        let after = end >= haystack.len() || !is_word_byte(haystack.as_bytes()[end]);
        if before && after {
            return Some(start);
        }
        search = start + needle.len();
    }
    None
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}
