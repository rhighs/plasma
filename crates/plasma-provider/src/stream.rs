use std::collections::VecDeque;
use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{Stream, StreamExt};

use crate::cell::{Auth, Cell, Key, Wire};
use crate::error::Error;
use crate::sse::Decoder;
use crate::types::{Delta, ModelRequest};
use crate::wire;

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
    cell: &Cell,
    key: Option<&Key>,
    req: &ModelRequest,
    idle: Duration,
) -> Result<DeltaStream, Error> {
    let (path, mut body) = wire::body(cell.wire, req);
    if cell.auth == Auth::ChatGpt
        && let Some(b) = body.as_object_mut()
    {
        b.remove("max_output_tokens");
    }
    let mut rb = http
        .post(format!("{}{path}", cell.base_url))
        .header("accept", "text/event-stream")
        .json(&body);
    if cell.wire == Wire::Anthropic {
        rb = rb.header("anthropic-version", "2023-06-01");
        if body.get("context_management").is_some() {
            rb = rb.header("anthropic-beta", "context-management-2025-06-27");
        }
    }
    rb = authorize(rb, cell, key);
    let res = tokio::time::timeout(idle, rb.send())
        .await
        .map_err(|_| Error::Timeout(idle))??;
    if !res.status().is_success() {
        let status = res.status().as_u16();
        let retry_after = res
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()?.trim().parse().ok())
            .map(Duration::from_secs);
        let body = res
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(2000)
            .collect();
        return Err(Error::Http {
            status,
            body,
            retry_after,
        });
    }
    let run = Run {
        body: Box::pin(res.bytes_stream()),
        sse: Decoder::default(),
        wire: wire::State::new(cell.wire),
        out: VecDeque::new(),
        idle,
        done: false,
    };
    Ok(Box::pin(futures_util::stream::unfold(run, next)))
}

fn authorize(
    mut rb: reqwest::RequestBuilder,
    cell: &Cell,
    key: Option<&Key>,
) -> reqwest::RequestBuilder {
    if let Some(k) = key {
        rb = match &cell.auth {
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
            Auth::Key {
                header: Some(h), ..
            } => rb.header(h.as_str(), k.secret.as_str()),
            _ if cell.wire == Wire::Anthropic => rb.header("x-api-key", k.secret.as_str()),
            _ => rb.bearer_auth(&k.secret),
        };
    }
    for (k, v) in &cell.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    rb
}

/// The model ids the provider lists at `GET {base_url}/models`.
pub async fn models(
    http: &reqwest::Client,
    cell: &Cell,
    key: Option<&Key>,
) -> Result<Vec<String>, Error> {
    let query = match (cell.wire, &cell.auth) {
        (Wire::Anthropic, _) => "?limit=1000",
        (_, Auth::ChatGpt) => "?client_version=1.0.0",
        _ => "",
    };
    let mut rb = http.get(format!("{}/models{query}", cell.base_url));
    if cell.wire == Wire::Anthropic {
        rb = rb.header("anthropic-version", "2023-06-01");
    }
    let res = authorize(rb, cell, key).send().await?;
    if !res.status().is_success() {
        return Err(Error::Http {
            status: res.status().as_u16(),
            body: res
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(500)
                .collect(),
            retry_after: None,
        });
    }
    let v: serde_json::Value = res.json().await?;
    let ids = |list: &str, field: &str| -> Vec<String> {
        v.get(list)
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| m.get(field)?.as_str().map(str::to_owned))
            .collect()
    };
    let mut out = ids("data", "id");
    out.extend(ids("models", "slug"));
    out.sort();
    out.dedup();
    Ok(out)
}

struct Run {
    body: Body,
    sse: Decoder,
    wire: wire::State,
    out: VecDeque<Delta>,
    idle: Duration,
    done: bool,
}

async fn next(mut run: Run) -> Option<(Result<Delta, Error>, Run)> {
    loop {
        if let Some(d) = run.out.pop_front() {
            return Some((Ok(d), run));
        }
        if run.done {
            return None;
        }
        if let Err(err) = run.pull().await {
            run.done = true;
            return Some((Err(err), run));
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
            if let Some(f) = self.sse.finish()
                && self.wire.frame(&f, &mut self.out)?
            {
                return Ok(());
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
