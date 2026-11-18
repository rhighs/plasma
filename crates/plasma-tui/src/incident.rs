//! Publish a small periodic sample off the reducer's state, never its contents.

use plasma_protocol::incident::{
    Connection, Screen, Status, TUI_SAMPLE_FILE, TranscriptSample, TuiSample, valid_session_id,
};
use plasma_tui_core::{AppState, ConnectionStatus, Msg, ScreenMode, SessionStatus};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(crate) struct Sampler {
    path: Option<PathBuf>,
    last_sample: Option<std::time::Instant>,
    observed_session_seq: Option<u64>,
}

impl Sampler {
    pub(crate) fn new() -> Self {
        let root = std::env::var_os("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| crate::config::home().map(|home| home.join(".local/share")));
        Self {
            path: root.map(|root| root.join("plasma").join(TUI_SAMPLE_FILE)),
            ..Self::default()
        }
    }

    pub(crate) fn observe(&mut self, state: &AppState, msg: &Msg) {
        match msg {
            Msg::Connection { .. } => self.reset_cursor(),
            Msg::Event(event) if event.event_type == "stream.reset" => self.reset_cursor(),
            Msg::Event(event) if state.connection.is_connected() => {
                if let Some(durable) = &event.durable
                    && state.active_session() == Some(durable.aggregate_id.as_str())
                {
                    self.observed_session_seq = self.observed_session_seq.max(Some(durable.seq));
                }
            }
            _ => {}
        }
    }

    pub(crate) fn reset_cursor(&mut self) {
        self.observed_session_seq = None;
    }

    pub(crate) fn publish(&mut self, state: &AppState) {
        let (Some(path), Some(session_id)) = (
            &self.path,
            state.active_session().filter(|id| valid_session_id(id)),
        ) else {
            return;
        };
        let now = std::time::Instant::now();
        if self
            .last_sample
            .is_some_and(|last| now - last < Duration::from_secs(1))
        {
            return;
        }
        self.last_sample = Some(now);
        let sampled_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok());
        let Some(sampled_ms) = sampled_ms else { return };
        let sample = TuiSample {
            session_id: session_id.to_owned(),
            sampled_ms,
            pid: std::process::id(),
            connection: match state.connection.status() {
                ConnectionStatus::Disconnected => Connection::Disconnected,
                ConnectionStatus::Connecting => Connection::Connecting,
                ConnectionStatus::Connected => Connection::Connected,
                ConnectionStatus::Reconnecting => Connection::Reconnecting,
            },
            reconnect_attempt: state.connection.attempt(),
            screen: match state.screen {
                ScreenMode::Inline => Screen::Inline,
                ScreenMode::Fullscreen => Screen::Fullscreen,
            },
            session_status: state
                .sessions
                .status(session_id)
                .map(|status| match status {
                    SessionStatus::Idle => Status::Idle,
                    SessionStatus::Running => Status::Running,
                }),
            observed_session_seq: self.observed_session_seq,
            transcript: Some(TranscriptSample {
                loaded: state.transcript.is_loaded(session_id),
                retained_messages: state.transcript.len(session_id),
                truncated: state.transcript.truncated(session_id),
                fullscreen_offset_rows: matches!(state.screen, ScreenMode::Fullscreen)
                    .then(|| state.scroll.offset()),
            }),
            pending_request_count: Some(state.requests.pending_for(session_id)),
        };
        let _ = write_sample(path, &sample);
    }
}

fn write_sample(path: &Path, sample: &TuiSample) -> io::Result<()> {
    let bytes = serde_json::to_vec(sample)?;
    if bytes.len() as u64 > plasma_protocol::incident::TUI_SAMPLE_MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension(format!("{}.partial", crate::wiring::process_tag()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&partial)?;
    let result = file
        .write_all(&bytes)
        .and_then(|()| std::fs::rename(&partial, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use plasma_tui_core::update;
    use serde_json::json;

    #[test]
    fn cursor_is_scoped_to_the_active_session_and_stream() -> serde_json::Result<()> {
        let id = "ses_0123456789abcdef0";
        let mut state = AppState {
            active_session: Some(id.into()),
            ..AppState::default()
        };
        let mut sampler = Sampler::default();
        let event = |aggregate_id: &str, seq| -> serde_json::Result<Msg> {
            Ok(Msg::Event(Box::new(serde_json::from_value(json!({
                "id": "private fixture value", "type": "message.updated",
                "durable": {"aggregateID": aggregate_id, "seq": seq, "version": 1},
            }))?)))
        };
        sampler.observe(&state, &event(id, 2)?);
        assert_eq!(sampler.observed_session_seq, None);
        let connect = Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        };
        sampler.observe(&state, &connect);
        update(&mut state, connect);
        for msg in [event(id, 8)?, event("other", 12)?, event(id, 3)?] {
            sampler.observe(&state, &msg);
        }
        assert_eq!(sampler.observed_session_seq, Some(8));
        sampler.observe(
            &state,
            &Msg::Event(Box::new(serde_json::from_value(json!({
                "id": "reset", "type": "stream.reset",
            }))?)),
        );
        assert_eq!(sampler.observed_session_seq, None);
        sampler.observe(&state, &event(id, 10)?);
        sampler.observe(
            &state,
            &Msg::Connection {
                status: ConnectionStatus::Reconnecting,
                attempt: 1,
                error: None,
            },
        );
        assert_eq!(sampler.observed_session_seq, None);
        Ok(())
    }
}
