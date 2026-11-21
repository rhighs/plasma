//! Local incident bundles never include raw database records or log lines.

#[cfg(unix)]
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

#[cfg(unix)]
use serde_json::{Value, json};

#[cfg(unix)]
use plasma_protocol::incident::{
    TUI_SAMPLE_FILE, TUI_SAMPLE_MAX_AGE_MS, TUI_SAMPLE_MAX_BYTES, TuiSample,
};

pub(crate) const USAGE: &str = "usage: plasma incident <session-id|last> --output <new-file>";

pub fn run(data: &Path, args: &[String]) -> Result<u8, String> {
    let [selector, flag, output] = args else {
        return Err(USAGE.into());
    };
    if flag != "--output" || selector.starts_with('-') || selector.len() > 64 || output == "-" {
        return Err(USAGE.into());
    }
    capture(data, selector, Path::new(output))
}

#[cfg(not(unix))]
fn capture(_: &Path, _: &str, _: &Path) -> Result<u8, String> {
    Err("private incident capture is not supported on this platform".into())
}

#[cfg(unix)]
fn capture(data: &Path, selector: &str, output: &Path) -> Result<u8, String> {
    use std::os::unix::fs::OpenOptionsExt;

    let at = crate::now_ms();
    let snapshot = plasma_store::Reader::open_read_only(data)
        .and_then(|reader| reader.incident(selector))
        .map_err(|_| "cannot read the local store snapshot")?;
    let store = snapshot
        .val
        .ok_or("session not found; use the full id or last")?;
    let tui = read_tui_sample(
        &data.join(TUI_SAMPLE_FILE),
        store["session"]["id"].as_str(),
        crate::now_ms,
    );
    let bundle = json!({
        "schema_version": 1,
        "capture_started_ms": at,
        "store_head": snapshot.at,
        "store": store,
        "processes": {
            "capture_cli_version": crate::VERSION,
            "server_registration": registration(&data.join("server.toml")),
            "live_server_identity": "unavailable_not_probed",
            "live_tui_identity": "unavailable_not_verified",
        },
        "live": {
            "tui_transcript_text": "not_captured",
            "tui_sample": tui,
            "client_sse_cursor": "unavailable_not_published",
            "server_sse_delivery_cursor": "unavailable_not_published",
            "provider_and_tool_waits": "unavailable_current_state_not_published_see_durable_step",
            "pending_permissions_and_questions": "unavailable_current_state_not_published_see_recorded_pending_requests",
        },
        "logs": {
            "server": log_tail(&data.join("log/server.log"), server_event),
            "tui": log_tail(&data.join("log/tui.log"), tui_event),
        },
    });
    let mut body =
        serde_json::to_vec_pretty(&bundle).map_err(|_| "cannot encode incident bundle")?;
    body.push(b'\n');
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(output)
        .map_err(|e| format!("cannot create new incident file: {e}"))?;
    file.write_all(&body)
        .map_err(|e| format!("cannot write incident file (may be partial): {e}"))?;
    Ok(0)
}

#[cfg(unix)]
fn read_tui_sample(path: &Path, session_id: Option<&str>, now_ms: impl FnOnce() -> u64) -> Value {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let read = || -> Option<TuiSample> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(TUI_SAMPLE_MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > TUI_SAMPLE_MAX_BYTES {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    };
    let Some(sample) = read() else {
        return json!({"unavailable": "missing_or_invalid_sample"});
    };
    if session_id != Some(sample.session_id.as_str()) {
        return json!({"unavailable": "sample_for_different_session"});
    }
    if now_ms()
        .checked_sub(sample.sampled_ms)
        .is_none_or(|age| age > TUI_SAMPLE_MAX_AGE_MS)
    {
        return json!({"unavailable": "stale_or_future_sample"});
    }
    json!({"source": "tui_sample_not_live_verified", "sample": sample})
}

#[cfg(unix)]
fn regular_file(path: &Path) -> std::io::Result<std::fs::File> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    std::fs::File::open(path)
}

#[cfg(unix)]
fn registration(path: &Path) -> Value {
    fn read(path: &Path) -> Option<Value> {
        let mut text = String::new();
        regular_file(path)
            .ok()?
            .take(4097)
            .read_to_string(&mut text)
            .ok()?;
        if text.len() > 4096 {
            return None;
        }
        let reg: toml::Value = toml::from_str(&text).ok()?;
        let version = reg
            .get("version")
            .and_then(toml::Value::as_str)
            .and_then(version);
        let pid = reg
            .get("pid")
            .and_then(toml::Value::as_integer)
            .filter(|p| (2..=i64::from(i32::MAX)).contains(p));
        let started = reg
            .get("started")
            .and_then(toml::Value::as_integer)
            .filter(|t| *t > 0);
        Some(
            json!({"source": "registration_not_live_verified", "pid": pid, "version": version, "started_ms": started}),
        )
    }
    read(path).unwrap_or_else(|| json!({"unavailable": "missing_or_unreadable_registration"}))
}

#[cfg(unix)]
fn version(value: &str) -> Option<&str> {
    let valid = value.len() <= 24
        && value.split('.').count() == 3
        && value
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    valid.then_some(value)
}

#[cfg(unix)]
fn log_tail(path: &Path, project: fn(&str) -> Option<Value>) -> Value {
    fn read(path: &Path, project: fn(&str) -> Option<Value>) -> std::io::Result<Value> {
        const LIMIT: u64 = 16 * 1024;
        let mut file = regular_file(path)?;
        let len = file.metadata()?.len();
        let start = len.saturating_sub(LIMIT);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(len - start).read_to_end(&mut bytes)?;
        let mut lines = bytes
            .split_inclusive(|b| *b == b'\n')
            .skip(usize::from(start > 0));
        let mut events: Vec<_> = lines
            .by_ref()
            .filter_map(|line| project(std::str::from_utf8(line.strip_suffix(b"\n")?).ok()?))
            .collect();
        let truncated = start > 0 || events.len() > 16;
        events.drain(..events.len().saturating_sub(16));
        Ok(
            json!({"source": "log_breadcrumbs_not_live_state", "scanned_bytes": bytes.len(), "truncated": truncated, "events": events}),
        )
    }
    read(path, project).unwrap_or_else(|_| json!({"unavailable": "missing_or_unreadable_log"}))
}

#[cfg(unix)]
fn server_event(line: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(line).ok()?;
    let component = v["component"].as_str()?;
    let event = v["data"]["event"].as_str()?;
    match (component, event) {
        (
            "plasma_server",
            "server.start"
            | "server.stop"
            | "server.accept_failed"
            | "request.start"
            | "request.finish"
            | "request.unauthorized",
        )
        | (
            "plasma_kernel",
            "turn.start" | "turn.finish" | "step.start" | "step.retry" | "step.finish"
            | "tool.start" | "tool.finish",
        )
        | (
            "plasma_provider",
            "provider.request"
            | "provider.open_failed"
            | "provider.response"
            | "provider.http_error"
            | "provider.stream_finished"
            | "provider.stream_failed",
        ) => {}
        _ => return None,
    }
    Some(
        json!({"component": component, "event": event, "time_ms": v["time_ms"].as_u64(),
        "elapsed_ms": v["data"]["elapsed_ms"].as_u64(), "status_code": v["data"]["status"].as_u64()}),
    )
}

#[cfg(unix)]
fn tui_event(line: &str) -> Option<Value> {
    let (timestamp, message) = line.split_once(' ')?;
    let time_s = timestamp.parse::<u64>().ok()?;
    match message {
        "connection Connected" => {
            Some(json!({"event": "connection", "time_s": time_s, "state": "connected"}))
        }
        "connection Disconnected" => {
            Some(json!({"event": "connection", "time_s": time_s, "state": "disconnected"}))
        }
        "connection Connecting" => {
            Some(json!({"event": "connection", "time_s": time_s, "state": "connecting"}))
        }
        "connection Reconnecting" => {
            Some(json!({"event": "connection", "time_s": time_s, "state": "reconnecting"}))
        }
        _ => {
            let (ver, _) = message
                .strip_prefix("start plasma-tui ")?
                .split_once(" session=")?;
            Some(json!({"event": "start", "time_s": time_s, "version": version(ver)?}))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn tui_sample_accepts_only_recent_matching_allowlisted_metadata()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(TUI_SAMPLE_FILE);
        let id = "ses_0123456789abcdef0";
        let fixture = serde_json::to_vec(&json!({
            "session_id": id,
            "sampled_ms": 20_000,
            "pid": 42,
            "connection": "connected",
            "screen": "inline",
            "reconnect_attempt": 0,
            "session_status": "running",
            "observed_session_seq": 19,
            "transcript": {
                "loaded": true,
                "retained_messages": 4,
                "truncated": false,
                "text": "PRIVATE_FIXTURE_TEXT",
            },
            "pending_request_count": 2,
        }))?;
        let read = |now| read_tui_sample(&path, Some(id), || now);
        let invalid = "missing_or_invalid_sample";
        assert_eq!(read(20_000)["unavailable"], invalid);
        std::fs::write(&path, &fixture)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
        assert_eq!(read(20_000)["unavailable"], invalid);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let recent = read(25_000);
        assert_eq!(recent["source"], "tui_sample_not_live_verified");
        assert_eq!(recent["sample"]["connection"], "connected");
        assert_eq!(recent["sample"]["session_status"], "running");
        assert_eq!(recent["sample"]["observed_session_seq"], 19);
        assert_eq!(recent["sample"]["transcript"]["retained_messages"], 4);
        assert_eq!(recent["sample"]["pending_request_count"], 2);
        assert!(!recent.to_string().contains("PRIVATE_FIXTURE_TEXT"));
        assert_eq!(
            read_tui_sample(&path, Some("other"), || 20_001)["unavailable"],
            "sample_for_different_session"
        );
        for now in [19_999, 25_001] {
            assert_eq!(read(now)["unavailable"], "stale_or_future_sample");
        }
        let link = dir.path().join("link");
        symlink(&path, &link)?;
        assert_eq!(
            read_tui_sample(&link, Some(id), || 20_000)["unavailable"],
            invalid
        );
        let mut oversized = fixture;
        oversized.resize(TUI_SAMPLE_MAX_BYTES as usize + 1, b' ');
        std::fs::write(&path, oversized)?;
        assert_eq!(read(20_000)["unavailable"], invalid);
        Ok(())
    }
}
