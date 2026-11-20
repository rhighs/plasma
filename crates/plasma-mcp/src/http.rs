use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderName, HeaderValue, WWW_AUTHENTICATE,
};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::oauth::{Auth, Refresh};
use crate::rpc::{self, Fail, Kind};

const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";
const BODY_MAX: usize = 32 * 1024 * 1024;

/// Streamable HTTP: every message is a POST; the response is one JSON body or
/// an SSE stream that ends with the response to the request.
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
        }
    }

    pub(crate) fn set_version(&self, v: &str) {
        *self.version.lock().unwrap_or_else(PoisonError::into_inner) = Some(v.to_owned());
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

    fn die(&self) {
        self.dead.store(true, Ordering::Release);
        self.gone.notify_waiters();
    }

    async fn post(&self, body: &Value, extra: &[(String, String)]) -> Result<Response, Fail> {
        let mut refreshed = false;
        loop {
            if let Some(a) = &self.auth
                && a.expiring()
                && let Some(t) = a.token()
            {
                let _ = a.refresh(&t).await;
            }
            let sent = self.auth.as_ref().and_then(|a| a.token());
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
            let res = self
                .decorate(rb)
                .send()
                .await
                .map_err(|e| Fail::Closed(e.to_string()))?;
            if let Some(s) = res.headers().get(SESSION).and_then(|v| v.to_str().ok()) {
                *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(s.to_owned());
            }
            let status = res.status();
            if status == StatusCode::UNAUTHORIZED
                && let Some(a) = &self.auth
            {
                let challenge = res
                    .headers()
                    .get(WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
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
            if status == StatusCode::NOT_FOUND
                && self
                    .session
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some()
            {
                self.die();
                return Err(Fail::Closed("the session expired".into()));
            }
            if !status.is_success() {
                let text = res.text().await.unwrap_or_default();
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
            return Ok(res);
        }
    }

    /// `modern` is the 2026-07-28 revision, where closing the response stream
    /// is itself the cancellation and no `notifications/cancelled` is sent.
    pub(crate) async fn call(
        &self,
        method: &str,
        params: Value,
        extra: &[(String, String)],
        modern: bool,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        if self.dead.load(Ordering::Acquire) {
            return Err(Fail::Closed("the session expired".into()));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let body = rpc::request(id, method, &params);
        let run = async {
            let res = self.post(&body, extra).await?;
            self.response(res, id).await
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

    async fn response(&self, res: Response, id: u64) -> Result<Value, Fail> {
        let ctype = res
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ctype.starts_with("text/event-stream") {
            let mut sse = Sse::default();
            let mut body = res.bytes_stream();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.map_err(|e| Fail::Closed(e.to_string()))?;
                for data in sse.push(&chunk) {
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
            }
            return Err(Fail::Closed("the stream ended before the response".into()));
        }
        let mut body = res.bytes_stream();
        let mut buf = Vec::new();
        while let Some(chunk) = body.next().await {
            buf.extend_from_slice(&chunk.map_err(|e| Fail::Closed(e.to_string()))?);
            if buf.len() > BODY_MAX {
                return Err(Fail::Proto("the response body is too large".into()));
            }
        }
        let msg: Value = serde_json::from_slice(&buf)
            .map_err(|e| Fail::Proto(format!("the response is not JSON: {e}")))?;
        rpc::outcome(&msg)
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

    pub(crate) async fn notify(&self, method: &str, params: &Value) {
        let body = rpc::notification(method, params);
        let rb = self
            .decorate(
                self.http
                    .post(&self.url)
                    .header(ACCEPT, "application/json, text/event-stream")
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.to_string()),
            )
            .timeout(Duration::from_secs(10));
        let _ = rb.send().await;
    }

    /// The optional server-to-client stream, which carries `list_changed`.
    /// A server that has none answers 405.
    pub(crate) fn listen(self: &Arc<Self>) {
        let link = Arc::downgrade(self);
        let rb = self.decorate(self.http.get(&self.url).header(ACCEPT, "text/event-stream"));
        let task = tokio::spawn(async move {
            let Ok(res) = rb.send().await else { return };
            if !res.status().is_success() {
                return;
            }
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
                for data in sse.push(&chunk) {
                    if let Ok(msg) = serde_json::from_str::<Value>(&data)
                        && let Some(link) = link.upgrade()
                    {
                        link.incoming(&msg);
                    }
                }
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
                return "the session expired".to_owned();
            }
            n.await;
        }
    }

    pub(crate) async fn close(&self) {
        let reader = self
            .reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(task) = reader {
            task.abort();
            let _ = task.await;
        }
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
            .timeout(Duration::from_secs(3));
        let _ = rb.send().await;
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

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A value as an `Mcp-Name` or `Mcp-Param-*` header: plain when it is visible
/// ASCII with no edge whitespace and is not itself shaped like the sentinel,
/// else `=?base64?<UTF-8 in base64>?=`.
pub(crate) fn header_value(v: &str) -> String {
    let plain = v
        .bytes()
        .all(|b| b == b' ' || b == b'\t' || (0x21..=0x7e).contains(&b))
        && v == v.trim_matches([' ', '\t'])
        && !(v.starts_with("=?base64?") && v.ends_with("?="));
    if plain {
        v.to_owned()
    } else {
        format!("=?base64?{}?=", base64(v.as_bytes()))
    }
}

/// Server-sent events: yields each event's `data` once its blank line arrives.
#[derive(Default)]
pub(crate) struct Sse {
    buf: Vec<u8>,
    data: Vec<String>,
}

impl Sse {
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let raw: Vec<u8> = self.buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if !self.data.is_empty() {
                    out.push(self.data.join("\n"));
                    self.data.clear();
                }
            } else if let Some(rest) = line.strip_prefix("data:") {
                self.data
                    .push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
            }
        }
        out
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
}
