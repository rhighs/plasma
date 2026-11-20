//! Diagnostics: owner-only files, redaction, rotation, and transcript bodies
//! staying off unless the operator opts in.

use plasma_tui::logging::{self, Logger, MAX_LOG_BYTES};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn directory(label: &str) -> Result<PathBuf, std::io::Error> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "plasma-tui-log-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

#[test]
fn successful_turn_does_not_touch_diagnostic_log() -> Result<(), Box<dyn std::error::Error>> {
    let dir = directory("turn")?;
    let path = dir.join("tui.log");
    let logger = Logger::new(path.clone(), false, MAX_LOG_BYTES);
    logger.event("connection Connected");
    let before = std::fs::read_to_string(&path)?;
    let mtime = std::fs::metadata(&path)?.modified()?;
    let log = |kind, status| -> Result<(), serde_json::Error> {
        logger.session_event(&serde_json::from_value(serde_json::json!({
            "id": "event", "type": kind, "data": {
                "sessionID": "fixture", "status": {"type": status}, "error": "not logged"
            }
        }))?);
        Ok(())
    };
    log("session.execution.started", "")?;
    log("session.status", "busy")?;
    log("session.execution.succeeded", "")?;
    log("session.status", "idle")?;
    assert_eq!(std::fs::read_to_string(&path)?, before);
    assert_eq!(std::fs::metadata(&path)?.modified()?, mtime);

    log("session.status", "retry")?;
    log("session.execution.failed", "")?;
    log("session.execution.interrupted", "")?;
    let after = std::fs::read_to_string(&path)?;
    // Every line opens with its timestamp and the logging client's tag.
    let events: Vec<_> = after[before.len()..]
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ' ');
            parts.next()?;
            parts.next()?;
            Some(parts.next()?.to_owned())
        })
        .collect();
    assert_eq!(
        events,
        [
            "event session.status fixture",
            "event session.execution.failed fixture",
            "event session.execution.interrupted fixture",
        ]
    );
    std::fs::remove_file(path)?;
    std::fs::remove_dir(dir)?;
    Ok(())
}

// Windows has no mode bits to assert; the profile ACL is the boundary there.
#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path)
        .map(|metadata| metadata.permissions().mode() & 0o777)
        .unwrap_or(0)
}

#[test]
fn authorization_values_never_survive_redaction() {
    let fixture = concat!(
        "Authorization: Basic cGxhc21hOnN1cGVyc2VjcmV0\n",
        "{\"authorization\":\"Bearer eyJhbGciOiJIUzI1NiJ9.secret\"}\n",
        "password=hunter2 token=abc123\n",
        "api_key: sk-abcdefgh12345678\n",
        "sent Bearer abc.def.ghi and Basic dXNlcjpwYXNz\n",
        "env PLASMA_PASSWORD=pw1 X-Api-Key: abc456 GITHUB_TOKEN=notaprefix\n",
    );
    let redacted = logging::redact(fixture);
    for secret in [
        "cGxhc21hOnN1cGVyc2VjcmV0",
        "eyJhbGciOiJIUzI1NiJ9.secret",
        "hunter2",
        "abc123",
        "sk-abcdefgh12345678",
        "abc.def.ghi",
        "dXNlcjpwYXNz",
        "pw1",
        "abc456",
        "notaprefix",
    ] {
        assert!(!redacted.contains(secret), "{secret} survived: {redacted}");
    }
    assert!(redacted.contains("[redacted]"));
    assert!(redacted.contains("Authorization"));
    assert!(redacted.contains("password"));
    assert!(redacted.contains("\"authorization\":"));
    assert!(redacted.contains("Bearer [redacted]"));
    assert_eq!(logging::redact("keypassword"), "keypassword");
}

#[test]
fn json_credentials_and_escaped_values_are_redacted() {
    for value in [
        r#""synthetic-secret""#,
        r#""synthetic\"secret-tail""#,
        r#""synthetic\\\"secret-tail""#,
        r#""synthetic\\""#,
        r#""synthetic\nsecret-tail""#,
        r#""é合成\"secret-tail""#,
        r#""Bearer""#,
    ] {
        for key in ["password", "api_key", "authorization"] {
            let input = format!(r#"{{"{key}": {value}, "public": "kept"}}"#);
            assert_eq!(
                logging::redact(&input),
                format!(r#"{{"{key}": "[redacted]", "public": "kept"}}"#),
                "input: {input}"
            );
        }
    }
    assert_eq!(
        logging::redact("'password': 'synthetic\\'secret-tail'"),
        "'password': '[redacted]'"
    );
}

#[test]
fn invalid_mentions_do_not_hide_later_assignments() {
    for prefix in [
        "password field; ",
        "password? ",
        "password=; ",
        "password=\"\"; ",
    ] {
        assert_eq!(
            logging::redact(&format!("{prefix}password=synthetic-secret")),
            format!("{prefix}password=[redacted]")
        );
    }
    assert_eq!(
        logging::redact(r#"api_key field; {"api_key":"synthetic-secret"}"#),
        r#"api_key field; {"api_key":"[redacted]"}"#
    );
}

#[test]
fn the_log_is_owner_only_redacted_and_bodies_are_opt_in() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = directory("mode")?;
    let path = directory.join("tui.log");
    let logger = Logger::new(path.clone(), false, MAX_LOG_BYTES);
    logger.event("start session=sess_1");
    logger.event("Authorization: Basic cGxhc21hOnN1cGVyc2VjcmV0");
    logger.event(r#"password field; {"password":"synthetic\"secret-tail"}"#);
    #[cfg(unix)]
    assert_eq!(mode(&path), 0o600, "the log is owner-only");
    #[cfg(unix)]
    assert_eq!(mode(&directory), 0o700, "its directory is owner-only");
    let text = std::fs::read_to_string(&path)?;
    assert!(text.contains("start session=sess_1"));
    assert!(!text.contains("cGxhc21hOnN1cGVyc2VjcmV0"));
    assert!(!text.contains("synthetic"));
    assert!(!text.contains("secret-tail"));
    assert!(text.contains("[redacted]"));
    logger.transcript("assistant prose that must not be recorded");
    assert!(!std::fs::read_to_string(&path)?.contains("assistant prose"));

    let enabled = Logger::new(path.clone(), true, MAX_LOG_BYTES);
    assert!(enabled.transcript_enabled());
    enabled.transcript("assistant prose token=topsecret");
    let text = std::fs::read_to_string(&path)?;
    assert!(text.contains("assistant prose"));
    assert!(
        !text.contains("topsecret"),
        "even opt-in bodies are redacted"
    );
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

#[test]
fn the_log_rotates_once_at_its_cap() -> Result<(), Box<dyn std::error::Error>> {
    let directory = directory("rotation")?;
    let path = directory.join("tui.log");
    let logger = Logger::new(path.clone(), false, 64);
    for index in 0..8 {
        logger.event(&format!("line {index}"));
    }
    let rotated = directory.join("tui.log.1");
    assert!(rotated.exists(), "the previous file is kept once");
    let current = std::fs::read_to_string(&path)?;
    assert!(!current.is_empty());
    assert!(current.len() <= 128, "the live file stays near the cap");
    #[cfg(unix)]
    assert_eq!(mode(&path), 0o600);
    #[cfg(unix)]
    assert_eq!(mode(&rotated), 0o600);
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

#[test]
fn a_crash_message_names_the_log_file() {
    let path = PathBuf::from("/home/operator/.local/share/plasma/log/tui.log");
    let message = logging::crash_message(Some(&path));
    assert!(message.contains("crashed"));
    assert!(message.contains(&path.display().to_string()));
    assert!(!message.contains('\u{1b}'));
    assert_eq!(logging::crash_message(None), "plasma-tui crashed.");
}

#[test]
fn connection_failures_keep_their_cause_and_client_without_secrets()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = directory("connection")?;
    let path = directory.join("tui.log");
    let first = Logger::new(path.clone(), false, MAX_LOG_BYTES);
    let second = Logger::new(path.clone(), false, MAX_LOG_BYTES);
    assert_ne!(first.client(), second.client(), "each client is distinct");
    let auth = plasma_protocol::Error::Unauthorized(
        "Authorization: Basic c3ludGhldGljOnNlY3JldA== rejected".into(),
    );
    first.event(&logging::connection_line(
        "subscribe",
        "Reconnecting",
        2,
        Some(&auth.to_string()),
    ));
    second.event(&logging::connection_line(
        "read",
        "Reconnecting",
        1,
        Some(&plasma_protocol::Error::Retryable("event stream silent for 45s".into()).to_string()),
    ));
    second.event(&logging::connection_line(
        "read",
        "Reconnecting",
        3,
        Some(&format!(
            "retryable: event stream closed {}",
            "x".repeat(4096)
        )),
    ));
    first.event(&logging::connection_line("subscribe", "Connected", 0, None));
    let text = std::fs::read_to_string(&path)?;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].contains(first.client()));
    assert!(lines[0].contains("connection Reconnecting attempt=2 phase=subscribe"));
    assert!(lines[0].contains("unauthorized: Authorization: [redacted]"));
    assert!(!text.contains("c3ludGhldGljOnNlY3JldA"));
    assert!(lines[1].contains(second.client()));
    assert!(lines[1].contains("phase=read"));
    assert!(lines[1].contains("event stream silent for 45s"));
    assert!(lines[2].contains("event stream closed"));
    assert!(
        lines[2].len() < 512,
        "a cause is bounded: {}",
        lines[2].len()
    );
    assert!(lines[3].ends_with("connection Connected attempt=0 phase=subscribe"));
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}
