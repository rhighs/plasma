use std::collections::VecDeque;
use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::{Value, json};

use crate::cell::{Auth, Cell, Key, Subscription, Wire};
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
    if let Auth::Subscription(s) = cell.auth {
        subscription_body(s, &mut body);
    }
    let mut rb = http
        .post(format!("{}{path}", cell.base_url))
        .header("accept", "text/event-stream")
        .json(&body);
    if cell.wire == Wire::Anthropic {
        rb = rb.header("anthropic-version", "2023-06-01");
    }
    if let Some(k) = key {
        rb = match &cell.auth {
            Auth::Subscription(Subscription::Claude) => rb
                .bearer_auth(&k.secret)
                .header("anthropic-beta", CLAUDE_BETA),
            Auth::Subscription(Subscription::ChatGpt) => {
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
    let res = tokio::time::timeout(idle, rb.send())
        .await
        .map_err(|_| Error::Timeout(idle))??;
    if !res.status().is_success() {
        let status = res.status().as_u16();
        let body = res
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(2000)
            .collect();
        return Err(Error::Http { status, body });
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

const CLAUDE_BETA: &str = "oauth-2025-04-20,claude-code-20250219,interleaved-thinking-2025-05-14,fine-grained-tool-streaming-2025-05-14";
const CLAUDE_SYSTEM: &str = "You are Claude Code, Anthropic's official CLI for Claude.";

/// Claude subscription tokens are accepted only behind the Claude Code system
/// block; the ChatGPT backend rejects a requested output limit.
fn subscription_body(s: Subscription, body: &mut Value) {
    let Some(b) = body.as_object_mut() else {
        return;
    };
    match s {
        Subscription::Claude => {
            let mut blocks = vec![json!({ "type": "text", "text": CLAUDE_SYSTEM })];
            if let Some(Value::String(sys)) = b.remove("system") {
                blocks.push(json!({ "type": "text", "text": sys }));
            }
            b.insert("system".into(), Value::Array(blocks));
        }
        Subscription::ChatGpt => {
            b.remove("max_output_tokens");
        }
    }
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
