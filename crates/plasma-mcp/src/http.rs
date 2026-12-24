use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use futures_util::StreamExt;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderName, HeaderValue, WWW_AUTHENTICATE,
};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::oauth::{self, Auth, Refresh};
use crate::rpc::{self, Fail, Kind};

const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";
const LAST_EVENT: &str = "last-event-id";
const ENDED: &str = "the stream ended before the response";
const BODY_MAX: usize = 32 * 1024 * 1024;
const ERROR_BODY_MAX: usize = 64 * 1024;

pub(crate) struct Link {
    http: Client,
    url: String,
    headers: Vec<(String, String)>,
    auth: Option<Arc<Auth>>,
    session: Mutex<Option<String>>,
    version: Mutex<Option<String>>,
    next: AtomicU64,
    changed: mpsc::UnboundedSender<()>,
    reader: Mutex<Option<JoinHandle<()>>>,
    #[cfg(test)]
    reader_body_pending: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    dead: Arc<AtomicBool>,
    gone: Arc<Notify>,
    why: Arc<Mutex<String>>,
}

fn challenge(res: &Response) -> String {
    res.headers()
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn is_sse(res: &Response) -> bool {
    res.headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"))
}

impl Link {
    pub(crate) fn open(
        http: Client,
        url: &str,
        headers: &[(String, String)],
        auth: Option<Arc<Auth>>,
        changed: mpsc::UnboundedSender<()>,
    ) -> Self {
        Self {
            http,
            url: url.to_owned(),
            headers: headers.to_vec(),
            auth,
            session: Mutex::new(None),
            version: Mutex::new(None),
            next: AtomicU64::new(1),
            changed,
            reader: Mutex::new(None),
            #[cfg(test)]
            reader_body_pending: Mutex::new(None),
            dead: Arc::new(AtomicBool::new(false)),
            gone: Arc::new(Notify::new()),
            why: Arc::new(Mutex::new(String::new())),
        }
    }

    pub(crate) fn set_version(&self, v: &str) {
        *self.version.lock().unwrap_or_else(PoisonError::into_inner) = Some(v.to_owned());
    }

    pub(crate) fn clear_session(&self) {
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn decorate(&self, mut rb: RequestBuilder) -> RequestBuilder {
        for (k, v) in &self.headers {
            if let (Ok(k), Ok(v)) = (HeaderName::try_from(k.as_str()), HeaderValue::try_from(v)) {
                rb = rb.header(k, v);
            }
        }
        if let Some(t) = self.auth.as_ref().and_then(|a| a.token()) {
            rb = rb.header(AUTHORIZATION, format!("Bearer {t}"));
        }
        if let Some(s) = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_deref()
        {
            rb = rb.header(SESSION, s);
        }
        if let Some(v) = self
            .version
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_deref()
        {
            rb = rb.header(VERSION, v);
        }
        rb
    }

    fn die(&self, reason: impl Into<String>) {
        let reason = reason.into();
        {
            let mut slot = self.why.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.is_empty() {
                *slot = reason;
            }
        }
        self.dead.store(true, Ordering::Release);
        self.gone.notify_waiters();
    }

    fn closed_reason(&self) -> String {
        let why = self
            .why
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if why.is_empty() {
            "connection closed".to_owned()
        } else {
            why
        }
    }

    fn broken(&self, msg: String, fatal: bool) -> Fail {
        if fatal {
            self.die(msg.clone());
            Fail::Closed(msg)
        } else {
            Fail::Proto(msg)
        }
    }

    async fn post(
        &self,
        body: &Value,
        extra: &[(String, String)],
        fatal: bool,
    ) -> Result<Response, Fail> {
        let req = || {
            let mut rb = self
                .http
                .post(&self.url)
                .header(ACCEPT, "application/json, text/event-stream")
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string());
            for (k, v) in extra {
                if let (Ok(k), Ok(v)) = (HeaderName::try_from(k.as_str()), HeaderValue::try_from(v))
                {
                    rb = rb.header(k, v);
                }
            }
            rb
        };
        self.send(req, fatal).await
    }

    async fn send(&self, req: impl Fn() -> RequestBuilder, fatal: bool) -> Result<Response, Fail> {
        let mut refreshed = false;
        loop {
            if let Some(a) = &self.auth
                && a.expiring()
                && let Some(t) = a.token()
            {
                let _ = a.refresh(&t).await;
            }
            let sent = self.auth.as_ref().and_then(|a| a.token());
            let res = self
                .decorate(req())
                .send()
                .await
                .map_err(|e| self.broken(e.to_string(), fatal))?;
            let status = res.status();
            if status == StatusCode::UNAUTHORIZED
                && let Some(a) = &self.auth
            {
                let challenge = challenge(&res);
                if let Some(t) = sent.filter(|_| !refreshed) {
                    refreshed = true;
                    match a.refresh(&t).await {
                        Refresh::Ok => continue,
                        Refresh::Transient(why) => {
                            return Err(Fail::Status {
                                status: 401,
                                text: format!("the token could not be refreshed: {why}"),
                                code: None,
                                data: None,
                            });
                        }
                        Refresh::Gone => {}
                    }
                }
                return Err(Fail::Auth(challenge));
            }
            if status == StatusCode::FORBIDDEN
                && let Some(a) = &self.auth
            {
                let challenge = challenge(&res);
                if oauth::param(&challenge, "error").as_deref() == Some("insufficient_scope") {
                    if let Some(scope) = oauth::param(&challenge, "scope") {
                        a.widen(&scope).await;
                    }
                    return Err(Fail::Auth(challenge));
                }
            }
            if status == StatusCode::NOT_FOUND
                && self
                    .session
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some()
            {
                self.clear_session();
                return Err(Fail::Expired);
            }
            if !status.is_success() {
                let text = read_capped_text(res, ERROR_BODY_MAX).await;
                let err = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| rpc::error_of(&v));
                return Err(Fail::Status {
                    status: status.as_u16(),
                    text: text.chars().take(300).collect(),
                    code: err.as_ref().map(|e| e.0),
                    data: err.and_then(|e| e.2),
                });
            }
            if let Some(s) = res.headers().get(SESSION).and_then(|v| v.to_str().ok()) {
                *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(s.to_owned());
            }
            return Ok(res);
        }
    }

    pub(crate) async fn call(
        &self,
        method: &str,
        params: Value,
        extra: &[(String, String)],
        modern: bool,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        self.call_inner(method, params, extra, modern, true, cancel, limit)
            .await
    }

    pub(crate) async fn listen_call(
        &self,
        method: &str,
        params: Value,
        extra: &[(String, String)],
        modern: bool,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        self.call_inner(method, params, extra, modern, false, cancel, limit)
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal HTTP call helper shared by normal and reconnectable subscription calls"
    )]
    async fn call_inner(
        &self,
        method: &str,
        params: Value,
        extra: &[(String, String)],
        modern: bool,
        fatal: bool,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        if self.dead.load(Ordering::Acquire) {
            return Err(Fail::Closed(self.closed_reason()));
        }
        if cancel.is_cancelled() {
            return Err(Fail::Cancelled);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let body = rpc::request(id, method, &params);
        let run = async {
            let res = self.post(&body, extra, fatal).await?;
            self.response(res, id, modern, fatal).await
        };
        let stop = |why: &str, fail: Fail| {
            if !modern {
                let note = rpc::notification(
                    "notifications/cancelled",
                    &json!({ "requestId": id, "reason": why }),
                );
                self.notify_value(note);
            }
            fail
        };
        tokio::select! {
            res = run => res,
            () = cancel.cancelled() => Err(stop("cancelled", Fail::Cancelled)),
            () = tokio::time::sleep(limit) => Err(stop("timeout", Fail::Timeout(limit))),
        }
    }

    async fn response(
        &self,
        mut res: Response,
        id: u64,
        modern: bool,
        fatal: bool,
    ) -> Result<Value, Fail> {
        if is_sse(&res) {
            let mut sse = Sse::default();
            loop {
                let mut body = res.bytes_stream();
                let why = loop {
                    let (events, end) = match body.next().await {
                        Some(Ok(chunk)) => (sse.push(&chunk)?, None),
                        Some(Err(e)) => (Vec::new(), Some(e.to_string())),
                        None => (sse.finish()?, Some(ENDED.to_owned())),
                    };
                    for data in events {
                        let Ok(msg) = serde_json::from_str::<Value>(&data) else {
                            continue;
                        };
                        if let Kind::Response(rid) = rpc::kind(&msg) {
                            if rid == id {
                                return rpc::outcome(&msg);
                            }
                        } else {
                            self.incoming(&msg);
                        }
                    }
                    if let Some(why) = end {
                        break why;
                    }
                };
                let Some(last) = sse.id.clone().filter(|_| !modern) else {
                    return Err(self.broken(why, fatal));
                };
                tokio::time::sleep(sse.retry.unwrap_or(RETRY_MIN)).await;
                let get = || {
                    self.http
                        .get(&self.url)
                        .header(ACCEPT, "text/event-stream")
                        .header(LAST_EVENT, &last)
                };
                res = match self.send(get, fatal).await {
                    Ok(res) if is_sse(&res) => res,
                    Ok(_) | Err(Fail::Expired | Fail::Status { .. }) => {
                        return Err(self.broken(ENDED.to_owned(), fatal));
                    }
                    Err(e) => return Err(e),
                };
                sse = sse.resumed();
            }
        }
        let mut body = res.bytes_stream();
        let mut buf = Vec::new();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|e| self.broken(e.to_string(), fatal))?;
            if buf.len().saturating_add(chunk.len()) > BODY_MAX {
                return Err(Fail::Proto("the response body is too large".into()));
            }
            buf.extend_from_slice(&chunk);
        }
        let msg: Value = serde_json::from_slice(&buf)
            .map_err(|e| Fail::Proto(format!("the response is not JSON: {e}")))?;
        match rpc::kind(&msg) {
            Kind::Response(rid) if rid == id => rpc::outcome(&msg),
            Kind::Response(rid) => Err(Fail::Proto(format!(
                "unexpected JSON-RPC response id {rid} (expected {id})"
            ))),
            Kind::Other if rpc::error_of(&msg).is_some() => rpc::outcome(&msg),
            _ => Err(Fail::Proto("expected a JSON-RPC response".into())),
        }
    }

    fn incoming(&self, msg: &Value) {
        match rpc::kind(msg) {
            Kind::Request(id, m) => self.notify_value(rpc::reply(id, m)),
            Kind::Notification(rpc::LIST_CHANGED) => {
                let _ = self.changed.send(());
            }
            _ => {}
        }
    }

    fn notify_value(&self, msg: Value) {
        let (http, url) = (self.http.clone(), self.url.clone());
        let rb = self
            .decorate(
                http.post(url)
                    .header(ACCEPT, "application/json, text/event-stream")
                    .header(CONTENT_TYPE, "application/json")
                    .body(msg.to_string()),
            )
            .timeout(Duration::from_secs(10));
        tokio::spawn(async move {
            let _ = rb.send().await;
        });
    }

    pub(crate) async fn notify(&self, method: &str, params: &Value, limit: Duration) {
        let body = rpc::notification(method, params);
        let rb = self
            .decorate(
                self.http
                    .post(&self.url)
                    .header(ACCEPT, "application/json, text/event-stream")
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.to_string()),
            )
            .timeout(limit.min(Duration::from_secs(10)));
        let _ = rb.send().await;
    }

    pub(crate) fn listen(self: &Arc<Self>) {
        let link = Arc::downgrade(self);
        let task = tokio::spawn(async move {
            let mut wait = RETRY_MIN;
            let mut again = false;
            loop {
                let rb = match link.upgrade() {
                    Some(l) if !l.dead.load(Ordering::Acquire) => {
                        l.decorate(l.http.get(&l.url).header(ACCEPT, "text/event-stream"))
                    }
                    _ => return,
                };
                let started = tokio::time::Instant::now();
                if let Ok(res) = rb.send().await {
                    let status = res.status();
                    if matches!(status.as_u16(), 401 | 404 | 405) {
                        return;
                    }
                    if status.is_success() {
                        if again && let Some(l) = link.upgrade() {
                            let _ = l.changed.send(());
                        }
                        read_stream(&link, res).await;
                    }
                }
                again = true;
                if started.elapsed() >= RETRY_STABLE {
                    wait = RETRY_MIN;
                }
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(RETRY_MAX);
            }
        });
        *self.reader.lock().unwrap_or_else(PoisonError::into_inner) = Some(task);
    }

    #[cfg(test)]
    pub(crate) fn watch_reader_body_pending(&self) -> tokio::sync::oneshot::Receiver<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        *self
            .reader_body_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(tx);
        rx
    }

    #[cfg(test)]
    pub(crate) fn reader_abort_handle(&self) -> Option<tokio::task::AbortHandle> {
        self.reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(JoinHandle::abort_handle)
    }

    pub(crate) async fn closed(&self) -> String {
        loop {
            let n = self.gone.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.dead.load(Ordering::Acquire) {
                return self.closed_reason();
            }
            n.await;
        }
    }

    pub(crate) fn stop_reader_sync(&self) {
        if let Some(task) = self
            .reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            task.abort();
        }
    }

    pub(crate) async fn stop_reader(&self) {
        let reader = self
            .reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(task) = reader {
            task.abort();
            let _ = task.await;
        }
    }

    pub(crate) async fn close(&self) {
        self.stop_reader().await;
        if self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
        {
            return;
        }
        let rb = self
            .decorate(self.http.delete(&self.url))
            .timeout(CLOSE_TIMEOUT);
        let _ = rb.send().await;
    }
}

const CLOSE_TIMEOUT: Duration = Duration::from_millis(250);
pub(crate) const RETRY_MIN: Duration = Duration::from_secs(1);
pub(crate) const RETRY_MAX: Duration = Duration::from_secs(60);
pub(crate) const RETRY_STABLE: Duration = Duration::from_secs(30);

async fn read_stream(link: &std::sync::Weak<Link>, res: Response) {
    let mut sse = Sse::default();
    let mut body = res.bytes_stream();
    loop {
        #[cfg(not(test))]
        let chunk = body.next().await;
        #[cfg(test)]
        let chunk = std::future::poll_fn(|cx| {
            let poll = body.poll_next_unpin(cx);
            if poll.is_pending()
                && let Some(link) = link.upgrade()
            {
                let signal = link
                    .reader_body_pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some(signal) = signal {
                    let _ = signal.send(());
                }
            }
            poll
        })
        .await;
        let Some(Ok(chunk)) = chunk else { break };
        let Ok(events) = sse.push(&chunk) else {
            return;
        };
        deliver(link, events);
    }
    if let Ok(events) = sse.finish() {
        deliver(link, events);
    }
}

fn deliver(link: &std::sync::Weak<Link>, events: Vec<String>) {
    for data in events {
        if let Ok(msg) = serde_json::from_str::<Value>(&data)
            && let Some(link) = link.upgrade()
        {
            link.incoming(&msg);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(task) = self
            .reader
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            task.abort();
        }
    }
}

pub(crate) fn header_value(v: &str) -> String {
    let plain = v
        .bytes()
        .all(|b| b == b' ' || b == b'\t' || (0x21..=0x7e).contains(&b))
        && v == v.trim_matches([' ', '\t'])
        && !(v.starts_with("=?base64?") && v.ends_with("?="));
    if plain {
        v.to_owned()
    } else {
        format!(
            "=?base64?{}?=",
            base64::engine::general_purpose::STANDARD.encode(v.as_bytes())
        )
    }
}

async fn read_capped_text(res: Response, max: usize) -> String {
    let mut body = res.bytes_stream();
    let mut buf = Vec::new();
    while let Some(Ok(chunk)) = body.next().await {
        let take = (max - buf.len()).min(chunk.len());
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= max {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

pub(crate) struct Sse {
    buf: Vec<u8>,
    data: Vec<String>,
    data_bytes: usize,
    max: usize,
    started: bool,
    saw_cr: bool,
    next_id: Option<HeaderValue>,
    id: Option<HeaderValue>,
    retry: Option<Duration>,
}

impl Default for Sse {
    fn default() -> Self {
        Self::with_max(BODY_MAX)
    }
}

impl Sse {
    pub(crate) fn with_max(max: usize) -> Self {
        Self {
            buf: Vec::new(),
            data: Vec::new(),
            data_bytes: 0,
            max,
            started: false,
            saw_cr: false,
            next_id: None,
            id: None,
            retry: None,
        }
    }

    fn resumed(self) -> Self {
        Self {
            next_id: self.id.clone(),
            id: self.id,
            retry: self.retry,
            ..Self::with_max(self.max)
        }
    }

    fn process_line(&mut self, line_bytes: &[u8], out: &mut Vec<String>) -> Result<(), Fail> {
        let line = String::from_utf8_lossy(line_bytes);
        let line = if !self.started {
            self.started = true;
            line.strip_prefix('\u{feff}').unwrap_or(&line)
        } else {
            &line
        };
        if line.is_empty() {
            self.id.clone_from(&self.next_id);
            if !self.data.is_empty() {
                out.push(self.data.join("\n"));
                self.data.clear();
                self.data_bytes = 0;
            }
        } else if let Some(rest) = line.strip_prefix("data:") {
            let payload = rest.strip_prefix(' ').unwrap_or(rest);
            let added = payload.len() + usize::from(!self.data.is_empty());
            if self.data_bytes.saturating_add(added) > self.max {
                return Err(Fail::Proto("the SSE event is too large".into()));
            }
            self.data_bytes += added;
            self.data.push(payload.to_owned());
        } else if let Some(rest) = line.strip_prefix("id:") {
            let id = rest.strip_prefix(' ').unwrap_or(rest);
            if let Ok(v) = HeaderValue::from_str(id) {
                self.next_id = (!id.is_empty()).then_some(v);
            }
        } else if let Some(rest) = line.strip_prefix("retry:") {
            let ms = rest.strip_prefix(' ').unwrap_or(rest);
            if ms.bytes().all(|b| b.is_ascii_digit())
                && let Ok(ms) = ms.parse()
            {
                self.retry = Some(Duration::from_millis(ms));
            }
        }
        Ok(())
    }

    pub(crate) fn push(&mut self, mut chunk: &[u8]) -> Result<Vec<String>, Fail> {
        let mut out = Vec::new();
        while !chunk.is_empty() {
            if self.saw_cr {
                self.saw_cr = false;
                if chunk[0] == b'\n' {
                    chunk = &chunk[1..];
                    continue;
                }
            }
            if let Some(i) = chunk.iter().position(|&b| b == b'\n' || b == b'\r') {
                let delim = chunk[i];
                let piece = &chunk[..i];
                chunk = &chunk[i + 1..];
                if delim == b'\r' {
                    if chunk.first() == Some(&b'\n') {
                        chunk = &chunk[1..];
                    } else if chunk.is_empty() {
                        self.saw_cr = true;
                    }
                }
                if self.buf.len().saturating_add(piece.len()).saturating_add(1) > self.max {
                    return Err(Fail::Proto("the SSE stream exceeded the size limit".into()));
                }
                if self.buf.is_empty() {
                    self.process_line(piece, &mut out)?;
                } else {
                    self.buf.extend_from_slice(piece);
                    let line_bytes = std::mem::take(&mut self.buf);
                    self.process_line(&line_bytes, &mut out)?;
                }
            } else {
                if self.buf.len().saturating_add(chunk.len()) > self.max {
                    return Err(Fail::Proto("the SSE stream exceeded the size limit".into()));
                }
                self.buf.extend_from_slice(chunk);
                break;
            }
        }
        Ok(out)
    }

    pub(crate) fn finish(&mut self) -> Result<Vec<String>, Fail> {
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let line_bytes = std::mem::take(&mut self.buf);
            self.process_line(&line_bytes, &mut out)?;
        }
        if !self.data.is_empty() {
            out.push(self.data.join("\n"));
            self.data.clear();
            self.data_bytes = 0;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_values_follow_the_spec_examples() {
        assert_eq!(header_value("us-west1"), "us-west1");
        assert_eq!(
            header_value("Hello, 世界"),
            "=?base64?SGVsbG8sIOS4lueVjA==?="
        );
        assert_eq!(header_value(" padded "), "=?base64?IHBhZGRlZCA=?=");
        assert_eq!(header_value("line1\nline2"), "=?base64?bGluZTEKbGluZTI=?=");
        assert_eq!(
            header_value("=?base64?literal?="),
            "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="
        );
    }

    #[test]
    fn sse_caps_line_buffer_and_accumulated_event_data() -> Result<(), Fail> {
        let mut sse = Sse::with_max(16);
        assert!(sse.push(b"0123456789").is_ok());
        assert!(matches!(sse.push(b"abcdefg"), Err(Fail::Proto(_))));

        let mut sse = Sse::with_max(16);
        assert!(matches!(
            sse.push(b"data: 0123456789abcdef\n"),
            Err(Fail::Proto(_))
        ));

        let mut sse = Sse::with_max(16);
        assert_eq!(sse.push(b"data: 12345678\n\n")?, vec!["12345678"]);
        assert_eq!(sse.push(b"data: 12345678\n\n")?, vec!["12345678"]);
        assert!(sse.push(b"data: 12345678\n")?.is_empty());
        assert!(matches!(sse.push(b"data: 12345678\n"), Err(Fail::Proto(_))));
        Ok(())
    }

    #[tokio::test]
    async fn non_2xx_error_body_read_is_capped()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let ln = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/mcp", ln.local_addr()?);
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = ln.accept().await {
                let mut req = [0u8; 4096];
                let _ = sock.read(&mut req).await;
                let head = format!(
                    "HTTP/1.1 500 Internal Server Error\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    ERROR_BODY_MAX * 8
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let chunk = vec![b'E'; 16 * 1024];
                let mut sent = 0usize;
                for _ in 0..32 {
                    if sock.write_all(&chunk).await.is_err() {
                        break;
                    }
                    sent += chunk.len();
                }
                sent
            } else {
                0
            }
        });

        let client = plasma_tools::build_http_client(|| Client::builder().no_proxy().http1_only())?;
        let (tx, _rx) = mpsc::unbounded_channel();
        let link = Link::open(client, &url, &[], None, tx);
        let err = link
            .call(
                "ping",
                json!({}),
                &[],
                false,
                &CancellationToken::new(),
                Duration::from_secs(5),
            )
            .await
            .err()
            .ok_or("expected HTTP 500 error")?;
        match err {
            Fail::Status { status, text, .. } => {
                assert_eq!(status, 500);
                assert_eq!(text.len(), 300);
                assert!(text.bytes().all(|b| b == b'E'));
            }
            other => return Err(format!("unexpected error: {other:?}").into()),
        }
        let _ = srv.await?;
        Ok(())
    }
}
