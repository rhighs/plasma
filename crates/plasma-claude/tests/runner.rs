#![allow(clippy::unwrap_used)]

use plasma_claude::{Error, Event};

#[test]
fn parse_rejects_invalid_events_and_keeps_unknown_types() {
    assert!(matches!(Event::parse(b"{}"), Err(Error::MissingType)));
    assert!(matches!(Event::parse(b"[]"), Err(Error::MissingType)));
    assert!(matches!(Event::parse(b"{"), Err(Error::Json(_))));
    assert!(
        matches!(Event::parse(br#"{"type":"future","field":42}"#), Ok(Event::Other(value)) if value["field"] == 42)
    );
}

#[cfg(unix)]
mod subprocess {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use plasma_claude::{Error, Event, Options, Runner};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "plasma-claude-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::write(&path, include_str!("support/fake.sh")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }

        fn options(&self, mode: &str) -> Options {
            let mut options = Options::new(std::env::temp_dir());
            options.executable = self.0.clone();
            options.env.push(("FAKE_MODE".into(), mode.into()));
            options
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[tokio::test]
    async fn streams_messages_and_checks_exit() {
        let fixture = Fixture::new();
        let mut runner = Runner::start(&fixture.options("success"), "hello fixture").unwrap();
        assert!(
            matches!(runner.next_event().await.unwrap(), Some(Event::System(v)) if v["session_id"] == "session-1")
        );
        assert!(
            matches!(runner.next_event().await.unwrap(), Some(Event::Stream(v)) if v["event"]["delta"]["text"] == "hello")
        );
        assert!(
            matches!(runner.next_event().await.unwrap(), Some(Event::Assistant(v)) if v["message"]["content"][0]["name"] == "example")
        );
        assert!(
            matches!(runner.next_event().await.unwrap(), Some(Event::User(v)) if v["message"]["content"][0]["tool_use_id"] == "tool-1")
        );
        assert!(matches!(
            runner.next_event().await.unwrap(),
            Some(Event::Other(_))
        ));
        assert!(
            matches!(runner.next_event().await.unwrap(), Some(Event::Result(v)) if v["result"] == "done")
        );
        assert!(runner.next_event().await.unwrap().is_none());
        assert!(runner.next_event().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn passes_options_to_cli() {
        let fixture = Fixture::new();
        let mut options = fixture.options("args");
        options.model = Some("model".into());
        options.resume = Some("session".into());
        options.system_prompt = Some("system".into());
        options.tools = Some(vec![]);
        options.mcp_config = Some(r#"{"mcpServers":{}}"#.into());
        options.allowed_tools.push("mcp__plasma__read".into());
        let mut runner = Runner::start(&options, "").unwrap();
        assert!(matches!(
            runner.next_event().await,
            Ok(Some(Event::Result(_)))
        ));
        assert!(runner.next_event().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn detects_invalid_missing_and_failed_output() {
        let fixture = Fixture::new();
        let mut invalid = Runner::start(&fixture.options("invalid"), "").unwrap();
        assert!(matches!(invalid.next_event().await, Err(Error::Json(_))));
        let mut missing = Runner::start(&fixture.options("missing"), "").unwrap();
        assert!(matches!(
            missing.next_event().await,
            Ok(Some(Event::System(_)))
        ));
        assert!(matches!(
            missing.next_event().await,
            Err(Error::MissingResult { .. })
        ));
        let mut failed = Runner::start(&fixture.options("fail"), "").unwrap();
        assert!(
            matches!(failed.next_event().await, Err(Error::Exit { status, stderr }) if status.code() == Some(7) && stderr.contains("fixture failure"))
        );
    }

    #[tokio::test]
    async fn timeout_then_cancel_reaps_process() {
        let fixture = Fixture::new();
        let mut runner = Runner::start(&fixture.options("hang"), "").unwrap();
        assert!(matches!(
            runner.next_event().await,
            Ok(Some(Event::System(_)))
        ));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), runner.next_event())
                .await
                .is_err()
        );
        tokio::time::timeout(Duration::from_secs(2), runner.cancel())
            .await
            .unwrap()
            .unwrap();
        assert!(runner.next_event().await.unwrap().is_none());
    }
}
