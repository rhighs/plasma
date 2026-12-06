use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Logger {
    path: Option<PathBuf>,
    cap: u64,
    client: String,
}

impl Logger {
    pub fn init() -> Self {
        let Some(path) = path() else {
            return Self::disabled();
        };
        Self::new(path, MAX_LOG_BYTES)
    }

    pub fn disabled() -> Self {
        Self {
            path: None,
            cap: MAX_LOG_BYTES,
            client: client_id(),
        }
    }

    pub fn new(path: PathBuf, cap: u64) -> Self {
        let _ = prepare_parent(&path);
        #[cfg(unix)]
        if path.exists() {
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Self {
            path: Some(path),
            cap: cap.max(1),
            client: client_id(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn client(&self) -> &str {
        &self.client
    }

    pub fn event(&self, message: &str) {
        let line = format!("{} {} {}\n", timestamp(), self.client, redact(message));
        let _ = self.append(&line);
    }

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

    fn append(&self, line: &str) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let fresh = self.rotate_if_needed(path)?;
        if fresh {
            prepare_parent(path)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = match options.open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                prepare_parent(path)?;
                options.open(path)?
            }
            Err(error) => return Err(error),
        };
        #[cfg(unix)]
        if fresh {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(line.as_bytes())
    }

    fn rotate_if_needed(&self, path: &Path) -> io::Result<bool> {
        let Ok(metadata) = std::fs::metadata(path) else {
            return Ok(true);
        };
        if metadata.len() < self.cap {
            return Ok(false);
        }
        let rotated = path.with_file_name(format!(
            "{}.1",
            path.file_name()
                .map_or_else(|| "tui.log".into(), |name| name.to_string_lossy())
        ));
        if std::fs::remove_file(&rotated).is_ok() || !rotated.exists() {
            std::fs::rename(path, &rotated)?;
        }
        Ok(true)
    }
}

fn prepare_parent(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn client_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "client={}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn path() -> Option<PathBuf> {
    crate::config::data_root("XDG_DATA_HOME", ".local/share")
        .map(|root| root.join("plasma").join("log").join("tui.log"))
}

pub fn crash_message(path: Option<&Path>) -> String {
    match path {
        Some(path) => format!("plasma-tui crashed. Diagnostics: {}", path.display()),
        None => "plasma-tui crashed.".to_string(),
    }
}

pub fn install_panic_hook(logger: Logger) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        logger.event(&format!("panic: {info}"));
        let _ = writeln!(std::io::stderr(), "{}", crash_message(logger.path()));
        std::process::exit(PANIC_EXIT_CODE);
    }));
}

pub const PANIC_EXIT_CODE: i32 = 101;

fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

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

fn secret_token(lower: &str, from: usize, prefix: &str) -> Option<Found> {
    let needle = prefix.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search = from;
    while let Some(start) = find_prefix(lower, &needle, search) {
        let mut end = start + prefix.len();
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'-'))
        {
            end += 1;
        }
        if end.saturating_sub(start + prefix.len()) >= 8 {
            return Some(Found {
                start,
                end,
                replacement: REPLACEMENT.to_string(),
            });
        }
        search = end.max(start + 1);
    }
    None
}

fn marked_token(input: &str, lower: &str, from: usize) -> Option<Found> {
    let bytes = lower.as_bytes();
    let mut search = from;
    loop {
        let mut best: Option<(usize, usize)> = None;
        for marker in ["bearer", "basic"] {
            if let Some(start) = find_word(lower, marker, search)
                && best.is_none_or(|(current, _)| start < current)
            {
                best = Some((start, marker.len()));
            }
        }
        let (start, len) = best?;
        let after_marker = start + len;
        if bytes.get(after_marker).is_some_and(u8::is_ascii_whitespace) {
            let mut index = after_marker;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            let (end, _) = scan_value(lower, index, None);
            if end > index {
                return Some(Found {
                    start,
                    end,
                    replacement: format!("{} {REPLACEMENT}", &input[start..after_marker]),
                });
            }
        }
        search = after_marker;
    }
}

fn find_prefix(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let mut search = from;
    while search <= haystack.len() {
        let offset = haystack.get(search..)?.find(needle)?;
        let start = search + offset;
        let before = start == 0 || !is_word_byte(haystack.as_bytes()[start - 1]);
        if before {
            return Some(start);
        }
        search = start + needle.len();
    }
    None
}

fn find_word(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    find_bounded(haystack, needle, from, is_word_byte)
}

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

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn redacts_prefixed_credentials_and_later_matches() {
        for raw in [
            "key sk-proj-1234567890abcdef done",
            "ghp_abcdefghijklmnopqrstuvwxyz0123",
            "AKIAIOSFODNN7EXAMPLE",
            "xoxb-1234567890-abcdef",
            "npm_1234567890abcdef",
        ] {
            let out = redact(raw);
            assert!(
                out.contains("[redacted]"),
                "expected redaction for {raw}: {out}"
            );
            assert!(!out.contains("1234567890"), "leaked secret in {out}");
            assert!(!out.contains("IOSFODNN7"), "leaked secret in {out}");
            assert!(!out.contains("abcdef"), "leaked secret in {out}");
        }
        let out = redact("sk-short and sk-live1234567890");
        assert!(out.contains("sk-short"), "{out}");
        assert!(!out.contains("sk-live1234567890"), "{out}");
        assert!(out.contains("[redacted]"), "{out}");
        let out = redact("bearer, bearer topsecretvalue");
        assert!(!out.contains("topsecretvalue"), "{out}");
        assert!(out.contains("bearer [redacted]"), "{out}");
    }
}
