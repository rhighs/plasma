use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderName, HeaderValue};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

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
    session: Mutex<Option<String>>,
    version: Mutex<Option<String>>,
    next: AtomicU64,
    changed: mpsc::UnboundedSender<()>,
    dead: Arc<AtomicBool>,
    gone: Arc<Notify>,
}

impl Link {
    pub(crate) fn open(
        http: Client,
        url: &str,
        headers: &[(String, String)],
        changed: mpsc::UnboundedSender<()>,
    ) -> Self {
        Self {
            http,
            url: url.to_owned(),
            headers: headers.to_vec(),
            session: Mutex::new(None),
            version: Mutex::new(None),
            next: AtomicU64::new(1),
            changed,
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

    async fn post(&self, body: &Value) -> Result<Response, Fail> {
        let rb = self
            .http
            .post(&self.url)
            .header(ACCEPT, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string());
        let res = self
            .decorate(rb)
            .send()
            .await
            .map_err(|e| Fail::Closed(e.to_string()))?;
        if let Some(s) = res.headers().get(SESSION).and_then(|v| v.to_str().ok()) {
            *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(s.to_owned());
        }
        let status = res.status();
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
            let text: String = text.chars().take(300).collect();
            return Err(Fail::Proto(format!("HTTP {status}: {text}")));
        }
        Ok(res)
    }

    pub(crate) async fn call(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
        limit: Duration,
    ) -> Result<Value, Fail> {
        if self.dead.load(Ordering::Acquire) {
            return Err(Fail::Closed("the session expired".into()));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let body = rpc::request(id, method, &params);
        let run = async {
            let res = self.post(&body).await?;
            self.response(res, id).await
        };
        let stop = |why: &str, fail: Fail| {
            let note = rpc::notification(
                "notifications/cancelled",
                &json!({ "requestId": id, "reason": why }),
            );
            self.notify_value(note);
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
        let link = Arc::clone(self);
        tokio::spawn(async move {
            let rb = link.decorate(link.http.get(&link.url).header(ACCEPT, "text/event-stream"));
            let Ok(res) = rb.send().await else { return };
            if !res.status().is_success() {
                return;
            }
            let mut sse = Sse::default();
            let mut body = res.bytes_stream();
            while let Some(Ok(chunk)) = body.next().await {
                for data in sse.push(&chunk) {
                    if let Ok(msg) = serde_json::from_str::<Value>(&data) {
                        link.incoming(&msg);
                    }
                }
            }
        });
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
