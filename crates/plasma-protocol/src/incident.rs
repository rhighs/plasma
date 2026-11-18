//! The local, metadata-only handoff from the TUI to `plasma incident`.

use serde::{Deserialize, Serialize};

pub const TUI_SAMPLE_FILE: &str = "tui-incident.json";
pub const TUI_SAMPLE_MAX_BYTES: u64 = 1024;
pub const TUI_SAMPLE_MAX_AGE_MS: u64 = 5_000;

pub fn valid_session_id(id: &str) -> bool {
    if let Some(suffix) = id.strip_prefix("ses_") {
        return suffix.len() == 17 && suffix.bytes().all(|b| b.is_ascii_hexdigit());
    }
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TuiSample {
    pub session_id: String,
    pub sampled_ms: u64,
    pub pid: u32,
    pub connection: Connection,
    pub reconnect_attempt: u32,
    pub screen: Screen,
    pub session_status: Option<Status>,
    /// Largest aggregate sequence observed for the active session during this
    /// connection and selection. Not a global SSE id or proof of continuity.
    pub observed_session_seq: Option<u64>,
    pub transcript: Option<TranscriptSample>,
    pub pending_request_count: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TranscriptSample {
    pub loaded: bool,
    pub retained_messages: usize,
    pub truncated: bool,
    pub fullscreen_offset_rows: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    Inline,
    Fullscreen,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Idle,
    Running,
}
