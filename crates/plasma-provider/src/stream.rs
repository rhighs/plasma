use std::collections::VecDeque;
use std::pin::Pin;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::json;

use crate::error::Error;
use crate::provider::{Auth, Key, Provider, Wire};
use crate::sse::Decoder;
use crate::types::{Delta, ModelRequest};
use crate::wire;

/// Which Anthropic API endpoint is being called, determining which beta
/// headers apply without ambiguous boolean flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnthropicEndpoint {
    /// `GET /v1/models`
    Models,
    /// `POST /v1/messages` without `context_management`.
    Messages,
    /// `POST /v1/messages` with `context_management`.
    MessagesManaged,
}

/// https://platform.claude.com/docs/en/api/versioning
/// Plasma sends no temperature, top_p or top_k, which 2026-10-21 rejects.
/// Other hosts and OAuth endpoints use 2023-06-01.
fn anthropic_version(host: &str, key: Option<&Key>) -> &'static str {
    if key.is_some_and(Key::is_anthropic_oauth) {
        return "2023-06-01";
    }
    let host = host.split(':').next().unwrap_or(host);
    if host == "anthropic.com" || host.ends_with(".anthropic.com") {
        "2026-10-21"
    } else {
        "2023-06-01"
    }
}

pub(crate) fn anthropic_headers(
    mut rb: reqwest::RequestBuilder,
    host: &str,
    key: Option<&Key>,
    endpoint: AnthropicEndpoint,
) -> reqwest::RequestBuilder {
    let oauth = key.is_some_and(Key::is_anthropic_oauth);
    rb = rb
        .header("anthropic-version", anthropic_version(host, key))
        .header("user-agent", concat!("plasma/", env!("CARGO_PKG_VERSION")));
    let mut betas: Vec<&'static str> = Vec::new();
    if oauth {
        betas.push("oauth-2025-04-20");
        if matches!(
            endpoint,
            AnthropicEndpoint::Messages | AnthropicEndpoint::MessagesManaged
        ) {
            betas.push("interleaved-thinking-2025-05-14");
            betas.push("fine-grained-tool-streaming-2025-05-14");
        }
    }
    if endpoint == AnthropicEndpoint::MessagesManaged {
        betas.push("context-management-2025-06-27");
    }
    if !betas.is_empty() {
        rb = rb.header("anthropic-beta", betas.join(","));
    }
    rb
}

/// Ends after `Finish` or the first error.
pub type DeltaStream = Pin<Box<dyn Stream<Item = Result<Delta, Error>> + Send>>;

type Body = Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>;

pub fn http_client() -> Result<reqwest::Client, Error> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .build()?)
}

/// `idle` bounds the wait for the response head and for every body chunk.
pub async fn stream(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    req: &ModelRequest,
    idle: Duration,
) -> Result<DeltaStream, Error> {
    let by_default = provider.defaults_to_responses(&req.model);
    let res = open(http, provider, key, req, idle, provider.wire_of(&req.model)).await;
    match res {
        Err(Error::Http { status, body, .. }) if by_default && lacks_responses(status, &body) => {
            let res = open(http, provider, key, req, idle, Wire::OpenaiChat).await;
            if res.is_ok() {
                provider.lacks_responses();
            }
            res
        }
        res => res,
    }
}

/// A 404 or 405, or a 400 that calls the endpoint itself unsupported.
fn lacks_responses(status: u16, body: &str) -> bool {
    let body = body.to_lowercase();
    let at = ["endpoint", "route", "url", "path"]
        .iter()
        .any(|w| body.contains(w));
    let no = [
        "not supported",
        "unsupported",
        "not found",
        "unknown",
        "no route",
        "not implemented",
        "does not exist",
    ]
    .iter()
    .any(|w| body.contains(w));
    matches!(status, 404 | 405) || (status == 400 && at && no)
}

async fn open(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    req: &ModelRequest,
    idle: Duration,
    kind: Wire,
) -> Result<DeltaStream, Error> {
    let started = Instant::now();
    log::debug!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.request", "wire": format!("{kind:?}"), "idle_ms": idle.as_millis()}));
    let (path, mut body) = wire::body(kind, provider.reasoning.style, req);
    if kind == Wire::OpenaiResponses
        && (provider.auth == Auth::ChatGpt || !provider.levels(&req.model).efforts.is_empty())
        && let Some(b) = body.as_object_mut()
    {
        b.entry("reasoning")
            .or_insert_with(|| json!({"summary": "auto"}));
    }
    if provider.auth == Auth::ChatGpt
        && let Some(b) = body.as_object_mut()
    {
        b.remove("max_output_tokens");
    }
    let mut rb = http
        .post(format!("{}{path}", provider.base_url))
        .header("accept", "text/event-stream")
        .json(&body);
    if kind == Wire::Anthropic {
        let host = url::Url::parse(&provider.base_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        let endpoint = if body.get("context_management").is_some() {
            AnthropicEndpoint::MessagesManaged
        } else {
            AnthropicEndpoint::Messages
        };
        rb = anthropic_headers(rb, &host, key, endpoint);
    }
    rb = authorize(rb, provider, key);
    let res = match tokio::time::timeout(idle, rb.send()).await {
        Ok(Ok(res)) => res,
        Ok(Err(e)) => {
            log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.open_failed", "kind": "transport", "elapsed_ms": started.elapsed().as_millis()}));
            return Err(e.into());
        }
        Err(_) => {
            log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.open_failed", "kind": "timeout", "elapsed_ms": started.elapsed().as_millis()}));
            return Err(Error::Timeout(idle));
        }
    };
    log::debug!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.response", "status": res.status().as_u16(), "elapsed_ms": started.elapsed().as_millis()}));
    if !res.status().is_success() {
        let status = res.status().as_u16();
        log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.http_error", "status": status}));
        let retry_after = res
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()?.trim().parse().ok())
            .map(Duration::from_secs);
        let mut chunks = res.bytes_stream();
        let mut bytes = Vec::new();
        const LIMIT: usize = 8000;
        while bytes.len() < LIMIT {
            let Ok(Some(Ok(chunk))) = tokio::time::timeout(idle, chunks.next()).await else {
                break;
            };
            let len = chunk.len().min(LIMIT - bytes.len());
            bytes.extend_from_slice(&chunk[..len]);
        }
        let body = String::from_utf8_lossy(&bytes).chars().take(2000).collect();
        return Err(Error::Http {
            status,
            body,
            retry_after,
        });
    }
    let run = Run {
        body: Box::pin(res.bytes_stream()),
        sse: Decoder::default(),
        wire: wire::State::new(kind),
        out: VecDeque::new(),
        err: None,
        idle,
        done: false,
        started,
    };
    Ok(Box::pin(futures_util::stream::unfold(run, next)))
}

pub(crate) fn authorize(
    mut rb: reqwest::RequestBuilder,
    provider: &Provider,
    key: Option<&Key>,
) -> reqwest::RequestBuilder {
    if let Some(k) = key {
        rb = match &provider.auth {
            Auth::ChatGpt => {
                let rb = rb
                    .bearer_auth(&k.secret)
                    .header("originator", "opencode")
                    .header("x-codex-beta-features", "remote_compaction_v2");
                match &k.account {
                    Some(a) => rb.header("chatgpt-account-id", a.as_str()),
                    None => rb,
                }
            }
            Auth::Anthropic => {
                if k.is_anthropic_oauth() {
                    rb.bearer_auth(&k.secret)
                } else {
                    rb.header("x-api-key", k.secret.as_str())
                }
            }
            Auth::Key {
                header: Some(h), ..
            } => rb.header(h.as_str(), k.secret.as_str()),
            Auth::Key { header: None, .. } if provider.wire == Wire::Anthropic => {
                if k.is_anthropic_oauth() {
                    rb.bearer_auth(&k.secret)
                } else {
                    rb.header("x-api-key", k.secret.as_str())
                }
            }
            _ => rb.bearer_auth(&k.secret),
        };
    }
    for (k, v) in &provider.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    rb
}

struct Run {
    body: Body,
    sse: Decoder,
    wire: wire::State,
    out: VecDeque<Delta>,
    err: Option<Error>,
    idle: Duration,
    done: bool,
    started: Instant,
}

async fn next(mut run: Run) -> Option<(Result<Delta, Error>, Run)> {
    loop {
        if let Some(d) = run.out.pop_front() {
            return Some((Ok(d), run));
        }
        if let Some(err) = run.err.take() {
            return Some((Err(err), run));
        }
        if run.done {
            log::debug!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.stream_finished", "elapsed_ms": run.started.elapsed().as_millis()}));
            return None;
        }
        if let Err(err) = run.pull().await {
            let kind = match &err {
                Error::Timeout(_) => "timeout",
                Error::Transport(_) => "transport",
                Error::Request(_) => "request",
                Error::Decode(_) => "decode",
                Error::Provider(_) => "provider",
                Error::Overloaded(_) => "overloaded",
                Error::Truncated => "truncated",
                _ => "other",
            };
            log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.stream_failed", "kind": kind, "elapsed_ms": run.started.elapsed().as_millis()}));
            run.done = true;
            run.err = Some(err);
        }
    }
}

impl Run {
    async fn pull(&mut self) -> Result<(), Error> {
        let chunk = tokio::time::timeout(self.idle, self.body.next())
            .await
            .map_err(|_| Error::Timeout(self.idle))?;
        let Some(chunk) = chunk else {
            self.done = true;
            if let Some(f) = self.sse.finish() {
                match self.wire.frame(&f, &mut self.out) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    // A response cut inside its last frame reaches this point
                    // as bad JSON. Report the cut, which is retryable.
                    Err(Error::Decode(_)) => return Err(Error::Truncated),
                    Err(e) => return Err(e),
                }
            }
            return self.wire.eof(&mut self.out);
        };
        for f in self.sse.push(&chunk?)? {
            if self.wire.frame(&f, &mut self.out)? {
                self.done = true;
                break;
            }
        }
        Ok(())
    }
}
