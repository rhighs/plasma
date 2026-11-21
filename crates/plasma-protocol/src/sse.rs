//! Server-sent events: an incremental frame decoder and a reconnecting client.
//!
//! The decoder owns the SSE grammar the server uses (`data:` frames separated
//! by a blank line, comments for the heartbeat) and a hard per-frame cap. The
//! client owns the handshake (`server.connected` must arrive first); each
//! subscribe re-reads the registration file so a restarted server's URL and
//! password are picked up. The caller owns the reconnect policy.

use crate::client::{Endpoint, Registration, http_client, is_event_stream, join, response_error};
use crate::error::{Error, Result};
use crate::types::Event;
use bytes::Bytes;
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The hard cap for one frame, in normalized bytes before the terminating blank line.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// The server sends a heartbeat every 15 s. Three missed heartbeats mean the
/// connection is half-open, and the stream fails so the client reconnects.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(45);

/// One decoded item from the byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A complete event with its joined `data:` payload.
    Data(String),
    /// A frame larger than the cap; it was dropped and the stream continues.
    Oversized,
}

/// An incremental SSE decoder.
///
/// Call [`SseDecoder::push`] with each chunk; it returns the frames that
/// completed inside it. A trailing partial frame stays buffered until the
/// blank line arrives and is discarded by [`SseDecoder::finish`].
pub struct SseDecoder {
    buffer: Vec<u8>,
    max_frame_bytes: usize,
    skipped_line_nonempty: Option<bool>,
    pending_cr: bool,
}

impl SseDecoder {
    /// A decoder with the 16 MiB cap.
    pub fn new() -> Self {
        Self::with_limit(MAX_FRAME_BYTES)
    }

    /// A decoder with an explicit cap, for tests.
    pub fn with_limit(max_frame_bytes: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_frame_bytes,
            skipped_line_nonempty: None,
            pending_cr: false,
        }
    }

    /// The configured cap.
    pub fn limit(&self) -> usize {
        self.max_frame_bytes
    }

    /// Feed one chunk, returning every frame that completed.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Frame> {
        let mut frames = Vec::new();
        for &byte in chunk {
            self.push_byte(byte, &mut frames);
        }
        frames
    }

    /// Discard any partial frame. An incomplete frame at EOF yields no event.
    pub fn finish(&mut self) -> Vec<Frame> {
        self.buffer.clear();
        self.skipped_line_nonempty = None;
        self.pending_cr = false;
        Vec::new()
    }

    fn push_byte(&mut self, byte: u8, frames: &mut Vec<Frame>) {
        // A CR is either part of CRLF or a bare line terminator. Holding it
        // lets a CRLF split across chunks normalize identically.
        if self.pending_cr {
            self.pending_cr = false;
            self.line_break(frames);
            if byte == b'\n' {
                return;
            }
        }
        if byte == b'\r' {
            self.pending_cr = true;
            return;
        }
        if byte == b'\n' {
            self.line_break(frames);
            return;
        }
        if let Some(nonempty) = &mut self.skipped_line_nonempty {
            *nonempty = true;
            return;
        }
        self.buffer.push(byte);
        if self.buffer.len() > self.max_frame_bytes {
            self.skipped_line_nonempty = Some(true);
            self.buffer.clear();
            frames.push(Frame::Oversized);
        }
    }

    fn line_break(&mut self, frames: &mut Vec<Frame>) {
        // Only a blank line can end an oversized frame.
        if let Some(nonempty) = self.skipped_line_nonempty {
            self.skipped_line_nonempty = nonempty.then_some(false);
            return;
        }
        // A blank line ends the frame. `buffer` holds complete lines including
        // their newline, so either "no bytes yet" or a trailing newline means
        // the line that just ended was empty.
        if self.buffer.is_empty() || self.buffer.last() == Some(&b'\n') {
            self.complete(frames);
            return;
        }
        if self.buffer.len() == self.max_frame_bytes {
            self.buffer.clear();
            // This line has ended, so the next skipped line starts empty.
            self.skipped_line_nonempty = Some(false);
            frames.push(Frame::Oversized);
            return;
        }
        self.buffer.push(b'\n');
    }

    fn complete(&mut self, frames: &mut Vec<Frame>) {
        let text = String::from_utf8_lossy(&self.buffer).into_owned();
        self.buffer.clear();
        if let Some(data) = parse_frame(&text) {
            frames.push(Frame::Data(data));
        }
    }
}

impl Default for SseDecoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Join the `data:` lines of one frame. Comments, `retry:` and other fields are
/// ignored; a frame with no data yields nothing.
fn parse_frame(frame: &str) -> Option<String> {
    let mut data: Vec<&str> = Vec::new();
    for line in frame.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with(':') || line.is_empty() {
            continue;
        }
        let Some(value) = line.strip_prefix("data:") else {
            continue;
        };
        data.push(value.strip_prefix(' ').unwrap_or(value));
    }
    if data.is_empty() {
        return None;
    }
    Some(data.join("\n"))
}

/// Where each connection attempt resolves its endpoint.
#[derive(Debug, Clone)]
pub enum EventSource {
    /// A fixed endpoint from the stdin handshake.
    Endpoint(Endpoint),
    /// A registration file, re-read before every attempt.
    Registration {
        path: PathBuf,
        allow_plaintext: bool,
    },
}

/// A `GET /api/event` client.
pub struct EventClient {
    http: reqwest::Client,
    source: EventSource,
    idle_timeout: Duration,
    oversized: u64,
    malformed: u64,
    subscription: Option<Subscription>,
}

struct Subscription {
    stream: Pin<Box<dyn futures_util::Stream<Item = reqwest::Result<Bytes>> + Send>>,
    decoder: SseDecoder,
    pending: VecDeque<Event>,
    idle_timeout: Duration,
    saw_connected: bool,
    live_drops: LiveFrameDrops,
}

/// Which frame losses have occurred after the connection marker.
#[derive(Clone, Copy, Default)]
pub struct LiveFrameDrops {
    pub malformed: bool,
    pub oversized: bool,
}

/// Frames dropped while reading, counted per read.
#[derive(Default)]
struct Dropped {
    oversized: u64,
    malformed: u64,
}

impl EventClient {
    /// Build a client for one event source.
    pub fn new(source: EventSource) -> Result<Self> {
        Ok(Self {
            http: http_client()?,
            source,
            idle_timeout: IDLE_TIMEOUT,
            oversized: 0,
            malformed: 0,
            subscription: None,
        })
    }

    /// Build a client that re-reads `path` before every connection attempt.
    pub fn from_registration(path: impl Into<PathBuf>, allow_plaintext: bool) -> Result<Self> {
        Self::new(EventSource::Registration {
            path: path.into(),
            allow_plaintext,
        })
    }

    /// Override how long a silent stream may stay open, for tests.
    pub fn with_idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }

    /// How many oversized frames have been dropped.
    pub fn oversized_frames(&self) -> u64 {
        self.oversized
    }

    /// How many frames could not be decoded as an event and were skipped.
    pub fn malformed_frames(&self) -> u64 {
        self.malformed
    }

    /// Loss flags for the current subscription, excluding pre-handshake drops.
    pub fn live_frame_drops(&self) -> LiveFrameDrops {
        self.subscription
            .as_ref()
            .map_or_else(LiveFrameDrops::default, |subscription| {
                subscription.live_drops
            })
    }

    fn count(&mut self, dropped: &Dropped) {
        self.oversized = self.oversized.saturating_add(dropped.oversized);
        self.malformed = self.malformed.saturating_add(dropped.malformed);
    }

    /// Open one connection attempt.
    ///
    /// The attempt only succeeds once a `server.connected` event has arrived.
    /// That event stays queued and is returned by the first [`EventClient::next`].
    pub async fn subscribe(&mut self) -> Result<()> {
        self.subscription = None;
        self.open().await
    }

    /// Read the next event.
    ///
    /// A closed stream or a failed read clears the subscription and returns a
    /// retryable error.
    pub async fn next(&mut self) -> Result<Event> {
        let mut dropped = Dropped::default();
        let outcome = {
            let Some(subscription) = self.subscription.as_mut() else {
                return Err(Error::Retryable(NOT_CONNECTED.to_string()));
            };
            read_next(subscription, &mut dropped).await
        };
        self.count(&dropped);
        match outcome {
            Ok(Some(event)) => Ok(event),
            Ok(None) => {
                self.subscription = None;
                Err(Error::Retryable(CLOSED.to_string()))
            }
            Err(error) => {
                self.subscription = None;
                Err(error)
            }
        }
    }

    fn resolve(&self) -> Result<Endpoint> {
        match &self.source {
            EventSource::Endpoint(endpoint) => Ok(endpoint.clone()),
            EventSource::Registration {
                path,
                allow_plaintext,
            } => Registration::read(path)?.endpoint(*allow_plaintext),
        }
    }

    async fn open(&mut self) -> Result<()> {
        let endpoint = self.resolve()?;
        let url = join(endpoint.url(), crate::client::EVENT_SUBSCRIBE.path)?;
        let mut request = self.http.get(url).header(ACCEPT, "text/event-stream");
        if let Some(authorization) = endpoint.authorization() {
            request = request.header(AUTHORIZATION, authorization);
        }
        let response = tokio::time::timeout(self.idle_timeout, request.send())
            .await
            .map_err(|_| {
                Error::Retryable(format!("{SILENT} for {}s", self.idle_timeout.as_secs()))
            })?
            .map_err(|error| Error::Retryable(format!("{REQUEST_FAILED}: {error}")))?;
        let status = response.status().as_u16();
        if status != crate::client::EVENT_SUBSCRIBE.success {
            return Err(response_error(response).await);
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        if !is_event_stream(&content_type) {
            return Err(Error::Malformed(format!(
                "event stream returned content type {content_type:?}"
            )));
        }
        let mut subscription = Subscription {
            stream: Box::pin(response.bytes_stream()),
            decoder: SseDecoder::new(),
            pending: VecDeque::new(),
            idle_timeout: self.idle_timeout,
            saw_connected: false,
            live_drops: LiveFrameDrops::default(),
        };
        let mut dropped = Dropped::default();
        let mut first = read_next(&mut subscription, &mut dropped).await;
        // `server.connected` resyncs everything, so a drop before it needs no reset.
        while let Ok(Some(event)) = &first
            && event.id.starts_with(CLIENT_RESET)
        {
            first = read_next(&mut subscription, &mut dropped).await;
        }
        self.count(&dropped);
        let first = first?;
        let Some(first) = first else {
            return Err(Error::Retryable(format!(
                "{CLOSED} before server.connected"
            )));
        };
        if first.event_type != "server.connected" {
            return Err(Error::Malformed(format!(
                "event stream started with {} instead of server.connected",
                first.event_type
            )));
        }
        subscription.pending.push_front(first);
        self.subscription = Some(subscription);
        Ok(())
    }
}

/// Read the next event. A frame that does not decode as an event is counted
/// and replaced by a `stream.reset` like an oversized one, so one bad frame
/// never drops the events already decoded from the same chunk or forces a
/// reconnect, and the caller still learns that an event may be missing.
async fn read_next(
    subscription: &mut Subscription,
    dropped: &mut Dropped,
) -> Result<Option<Event>> {
    loop {
        if let Some(event) = subscription.pending.pop_front() {
            return Ok(Some(event));
        }
        let next = tokio::time::timeout(subscription.idle_timeout, subscription.stream.next())
            .await
            .map_err(|_| {
                Error::Retryable(format!(
                    "{SILENT} for {}s",
                    subscription.idle_timeout.as_secs()
                ))
            })?;
        let Some(chunk) = next else {
            subscription.decoder.finish();
            return Ok(None);
        };
        let chunk = chunk.map_err(|error| Error::Retryable(format!("{READ_FAILED}: {error}")))?;
        for frame in subscription.decoder.push(&chunk) {
            match frame {
                Frame::Data(data) => match serde_json::from_str::<Event>(&data) {
                    Ok(event) => {
                        // The first read can decode frames on both sides of the marker.
                        subscription.saw_connected |= event.event_type == "server.connected";
                        subscription.pending.push_back(event);
                    }
                    Err(_) => {
                        dropped.malformed = dropped.malformed.saturating_add(1);
                        subscription.live_drops.malformed |= subscription.saw_connected;
                        push_reset(&mut subscription.pending);
                    }
                },
                Frame::Oversized => {
                    dropped.oversized = dropped.oversized.saturating_add(1);
                    subscription.live_drops.oversized |= subscription.saw_connected;
                    push_reset(&mut subscription.pending);
                }
            }
        }
    }
}

const CLIENT_RESET: &str = "client-reset:";

const NOT_CONNECTED: &str = "event stream is not connected";
const CLOSED: &str = "event stream closed";
const REQUEST_FAILED: &str = "event stream request failed";
const READ_FAILED: &str = "event stream read failed";
const SILENT: &str = "event stream silent";

/// A fixed, payload-free label for a stream failure, safe to log: it never
/// carries a response body, URL or credential.
pub fn cause(err: &Error) -> String {
    match err {
        Error::Unauthorized(_) => "http_401".to_string(),
        Error::NotFound(_) => "http_404".to_string(),
        Error::Conflict(_) => "http_409".to_string(),
        Error::Rejected { status, .. } => format!("http_{status}"),
        Error::Endpoint(_) => "endpoint".to_string(),
        Error::Registration(_) => "registration".to_string(),
        Error::Malformed(_) => "malformed".to_string(),
        Error::Retryable(msg) => {
            let kind = if msg.starts_with(SILENT) {
                "timeout"
            } else if msg.starts_with(CLOSED) {
                "eof"
            } else if msg.starts_with(REQUEST_FAILED) {
                "connect"
            } else if msg.starts_with(READ_FAILED) {
                "read"
            } else if msg.starts_with(NOT_CONNECTED) {
                "not_connected"
            } else {
                "http_5xx"
            };
            kind.to_string()
        }
    }
}

/// A dropped frame may have carried an event, so the caller sees the same
/// `stream.reset` the server sends when it loses events. Consecutive drops
/// share one reset.
fn push_reset(pending: &mut VecDeque<Event>) {
    static RESETS: AtomicU64 = AtomicU64::new(0);
    if pending
        .back()
        .is_some_and(|event| event.event_type == "stream.reset")
    {
        return;
    }
    pending.push_back(Event {
        id: format!(
            "{CLIENT_RESET}{}",
            RESETS.fetch_add(1, Ordering::Relaxed) + 1
        ),
        event_type: "stream.reset".to_string(),
        created: 0.0,
        data: serde_json::Value::Null,
        durable: None,
        metadata: None,
        location: None,
    });
}
