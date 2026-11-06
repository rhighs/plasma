//! Server-sent events: an incremental frame decoder and a reconnecting client.
//!
//! The decoder owns the SSE grammar the server uses (`data:` frames separated
//! by a blank line, comments for the heartbeat) and a hard per-frame cap. The
//! client owns the handshake (`server.connected` must arrive first), the
//! connection state and the reconnect policy; each reconnect re-reads the
//! registration file so a restarted server's URL and password are picked up.

use crate::client::{Endpoint, Registration, http_client, is_event_stream, join, response_error};
use crate::error::{Error, Result};
use crate::types::Event;
use bytes::Bytes;
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

/// The hard cap for one frame, counted in bytes before the terminating blank line.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// The default reconnect delay before the first retry.
const DEFAULT_RETRY_DELAY: Duration = Duration::from_secs(1);
/// The reconnect delay ceiling.
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
/// The server sends a heartbeat every 15 s. Three missed heartbeats mean the
/// connection is half-open, and the stream fails so the client reconnects.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(45);

/// What the connection is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    /// No live stream.
    Disconnected,
    /// The first attempt is in flight.
    Connecting,
    /// `server.connected` arrived; the stream is live.
    Connected,
    /// A retry is in flight.
    Reconnecting,
}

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
    skipping: bool,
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
            skipping: false,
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
        self.skipping = false;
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
        if self.skipping {
            return;
        }
        self.buffer.push(byte);
        if self.buffer.len() > self.max_frame_bytes {
            self.skipping = true;
            self.buffer.clear();
            frames.push(Frame::Oversized);
        }
    }

    fn line_break(&mut self, frames: &mut Vec<Frame>) {
        // A blank line ends the frame. `buffer` holds complete lines including
        // their newline, so either "no bytes yet" or a trailing newline means
        // the line that just ended was empty.
        if self.buffer.is_empty() || self.buffer.last() == Some(&b'\n') {
            self.complete(frames);
            return;
        }
        if !self.skipping {
            self.buffer.push(b'\n');
        }
    }

    fn complete(&mut self, frames: &mut Vec<Frame>) {
        if self.skipping {
            self.skipping = false;
            self.buffer.clear();
            return;
        }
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

/// A reconnecting `GET /api/event` client.
pub struct EventClient {
    http: reqwest::Client,
    source: EventSource,
    state: ConnectionState,
    attempt: u32,
    retry_delay: Duration,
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
            state: ConnectionState::Disconnected,
            attempt: 0,
            retry_delay: DEFAULT_RETRY_DELAY,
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

    /// Override the base reconnect delay. Zero makes reconnects immediate.
    pub fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    /// Override how long a silent stream may stay open, for tests.
    pub fn with_idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }

    /// The current connection state.
    pub fn state(&self) -> ConnectionState {
        self.state
    }

    /// How many reconnect attempts have failed in a row.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// How many oversized frames have been dropped.
    pub fn oversized_frames(&self) -> u64 {
        self.oversized
    }

    /// How many frames could not be decoded as an event and were skipped.
    pub fn malformed_frames(&self) -> u64 {
        self.malformed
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
        self.state = if self.attempt == 0 {
            ConnectionState::Connecting
        } else {
            ConnectionState::Reconnecting
        };
        match self.open().await {
            Ok(()) => Ok(()),
            Err(error) => {
                self.subscription = None;
                self.state = ConnectionState::Disconnected;
                Err(error)
            }
        }
    }

    /// Read the next event.
    ///
    /// A closed stream or a failed read clears the subscription, marks the
    /// connection disconnected and returns a retryable error.
    pub async fn next(&mut self) -> Result<Event> {
        let mut dropped = Dropped::default();
        let outcome = {
            let Some(subscription) = self.subscription.as_mut() else {
                self.state = ConnectionState::Disconnected;
                return Err(Error::Retryable(
                    "event stream is not connected".to_string(),
                ));
            };
            read_next(subscription, &mut dropped).await
        };
        self.count(&dropped);
        match outcome {
            Ok(Some(event)) => Ok(event),
            Ok(None) => {
                self.subscription = None;
                self.state = ConnectionState::Disconnected;
                Err(Error::Retryable("event stream closed".to_string()))
            }
            Err(error) => {
                self.subscription = None;
                self.state = ConnectionState::Disconnected;
                Err(error)
            }
        }
    }

    /// Drop the live stream without treating it as a failure.
    pub fn disconnect(&mut self) {
        self.subscription = None;
        self.state = ConnectionState::Disconnected;
    }

    /// Reconnect with exponential backoff, resolving the endpoint again.
    pub async fn reconnect(&mut self) -> Result<()> {
        self.disconnect();
        self.state = ConnectionState::Reconnecting;
        let delay = self.retry_delay_for(self.attempt);
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        self.attempt = self.attempt.saturating_add(1);
        self.subscribe().await
    }

    fn retry_delay_for(&self, attempt: u32) -> Duration {
        let factor = 1u32.checked_shl(attempt.min(5)).unwrap_or(32);
        self.retry_delay.saturating_mul(factor).min(MAX_RETRY_DELAY)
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
        let response = request
            .send()
            .await
            .map_err(|error| Error::Retryable(format!("event stream request failed: {error}")))?;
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
        };
        let mut dropped = Dropped::default();
        let first = read_next(&mut subscription, &mut dropped).await;
        self.count(&dropped);
        let first = first?;
        let Some(first) = first else {
            return Err(Error::Retryable(
                "event stream closed before server.connected".to_string(),
            ));
        };
        if first.event_type != "server.connected" {
            return Err(Error::Malformed(format!(
                "event stream started with {} instead of server.connected",
                first.event_type
            )));
        }
        subscription.pending.push_front(first);
        self.subscription = Some(subscription);
        self.state = ConnectionState::Connected;
        self.attempt = 0;
        Ok(())
    }
}

/// Read the next event. A frame that does not decode as an event is counted
/// and skipped like an oversized one, so one bad frame never drops the events
/// already decoded from the same chunk or forces a reconnect.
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
                    "event stream silent for {}s",
                    subscription.idle_timeout.as_secs()
                ))
            })?;
        let Some(chunk) = next else {
            subscription.decoder.finish();
            return Ok(None);
        };
        let chunk = chunk
            .map_err(|error| Error::Retryable(format!("event stream read failed: {error}")))?;
        for frame in subscription.decoder.push(&chunk) {
            match frame {
                Frame::Data(data) => match serde_json::from_str::<Event>(&data) {
                    Ok(event) => subscription.pending.push_back(event),
                    Err(_) => dropped.malformed = dropped.malformed.saturating_add(1),
                },
                Frame::Oversized => dropped.oversized = dropped.oversized.saturating_add(1),
            }
        }
    }
}
