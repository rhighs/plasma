//! The agent loop and nothing else: stream one model step, collect it, retry
//! what is retryable, run the tools it asked for, repeat until the model
//! stops. No sessions, storage, permissions or prompts; callers bring those.
//! `plasma-kernel` builds its durable step loop on the same pieces.

use std::time::{Duration, Instant};

use futures_util::{Stream, StreamExt};
use plasma_provider::{
    Delta, Error, Finish, Key, Message, ModelRequest, Part, Provider, Role, Usage, http_client,
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

/// Retries of a step that failed with a retryable error.
pub const RETRIES: u32 = 8;

const FIRST_WAIT: Duration = Duration::from_secs(2);

const MAX_WAIT: Duration = Duration::from_secs(30);

/// A `Retry-After` longer than this is a quota window, not a blip.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);

/// One tool call the model asked for, with its raw argument JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: String,
    /// What the provider attached to the call; see [`Part::ToolCall`].
    pub extra: Option<Value>,
}

impl Call {
    /// The arguments as JSON; text that is not JSON stays a string so the
    /// tool can report it.
    pub fn input(&self) -> Value {
        if self.args.trim().is_empty() {
            return json!({});
        }
        serde_json::from_str(&self.args).unwrap_or_else(|_| Value::String(self.args.clone()))
    }
}

/// What one model step produced.
#[derive(Debug, Clone, Default)]
pub struct Step {
    pub text: String,
    /// Reasoning and redacted blocks, in the order they arrived.
    pub thoughts: Vec<Part>,
    pub calls: Vec<Call>,
    pub usage: Option<Usage>,
    /// When the first text, reasoning or tool call arrived.
    pub first: Option<Instant>,
}

impl Step {
    /// Folds one delta in.
    pub fn push(&mut self, delta: Delta) -> Option<Finish> {
        if self.first.is_none()
            && matches!(
                delta,
                Delta::Text(_) | Delta::Reasoning(_) | Delta::ToolStart { .. }
            )
        {
            self.first = Some(Instant::now());
        }
        match delta {
            Delta::Text(t) => self.text.push_str(&t),
            Delta::Reasoning(t) => match self.thoughts.last_mut() {
                Some(Part::Reasoning {
                    text,
                    signature: None,
                }) => text.push_str(&t),
                _ => self.thoughts.push(Part::Reasoning {
                    text: t,
                    signature: None,
                }),
            },
            Delta::Signature(s) => match self.thoughts.last_mut() {
                Some(Part::Reasoning { signature, .. }) if signature.is_none() => {
                    *signature = Some(s);
                }
                _ => self.thoughts.push(Part::Reasoning {
                    text: String::new(),
                    signature: Some(s),
                }),
            },
            Delta::Redacted(d) => self.thoughts.push(Part::Redacted(d)),
            Delta::ToolStart { id, name, .. } => self.calls.push(Call {
                id,
                name,
                args: String::new(),
                extra: None,
            }),
            Delta::ToolExtra { idx, extra } => {
                if let Some(c) = usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.calls.get_mut(i))
                {
                    c.extra = Some(extra);
                }
            }
            Delta::ToolArgs { idx, fragment } => {
                if let Some(c) = usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.calls.get_mut(i))
                {
                    c.args.push_str(&fragment);
                }
            }
            Delta::ToolEnd { .. } => {}
            Delta::Usage(u) => self.usage = Some(u),
            Delta::Finish(f) => return Some(f),
        }
        None
    }

    /// The assistant message this step adds to the history.
    pub fn message(&self) -> Message {
        let mut parts = self.thoughts.clone();
        if !self.text.is_empty() {
            parts.push(Part::Text(self.text.clone()));
        }
        parts.extend(self.calls.iter().map(|c| Part::ToolCall {
            id: c.id.clone(),
            name: c.name.clone(),
            input: c.input(),
            extra: c.extra.clone(),
        }));
        Message {
            role: Role::Assistant,
            parts,
        }
    }
}

/// How a step's stream ended.
#[derive(Debug)]
pub enum End {
    Done(Finish),
    Failed(Error),
    Cancelled,
}

/// Drains a delta stream into a [`Step`], handing each delta to `on_delta`
/// first. Usage may follow the finish reason, so it reads to the end; a
/// stream that closes without a finish reason was cut off.
pub async fn collect<S>(
    stream: S,
    cancel: &CancellationToken,
    mut on_delta: impl FnMut(&Delta),
) -> (Step, End)
where
    S: Stream<Item = Result<Delta, Error>> + Unpin,
{
    collect_with_step(stream, cancel, |_, delta| on_delta(delta)).await
}

/// Like [`collect`], but also gives the callback the step before the delta is folded in.
pub async fn collect_with_step<S>(
    mut stream: S,
    cancel: &CancellationToken,
    mut on_delta: impl FnMut(&Step, &Delta),
) -> (Step, End)
where
    S: Stream<Item = Result<Delta, Error>> + Unpin,
{
    let mut step = Step::default();
    let mut finish = None;
    loop {
        let next = tokio::select! {
            biased;
            () = cancel.cancelled() => return (step, End::Cancelled),
            d = stream.next() => d,
        };
        match next {
            None => {
                return (
                    step,
                    finish.map_or(End::Failed(Error::Truncated), End::Done),
                );
            }
            Some(Err(e)) => return (step, End::Failed(e)),
            Some(Ok(d)) => {
                on_delta(&step, &d);
                if let Some(f) = step.push(d) {
                    finish = Some(f);
                }
            }
        }
    }
}

/// How long to wait before retry number `tries + 1`, or `None` when the
/// failure should end the step.
pub fn retry_wait(error: &Error, tries: u32) -> Option<Duration> {
    if tries >= RETRIES || !error.retryable() {
        return None;
    }
    let wait = match error {
        Error::Http {
            retry_after: Some(d),
            ..
        } => *d,
        _ => FIRST_WAIT
            .saturating_mul(2u32.saturating_pow(tries))
            .min(MAX_WAIT),
    };
    (wait <= MAX_RETRY_AFTER).then_some(wait)
}

/// The model endpoint a loop talks to.
pub struct Model {
    pub http: reqwest::Client,
    pub provider: Provider,
    pub key: Option<Key>,
    /// Bounds the wait for the response head and for every body chunk.
    pub idle: Duration,
}

impl Model {
    pub fn new(provider: Provider, key: Option<Key>) -> Result<Self, Error> {
        Ok(Self {
            http: http_client()?,
            provider,
            key,
            idle: Duration::from_secs(300),
        })
    }

    /// Streams and collects one step, without retrying.
    pub async fn step(
        &self,
        req: &ModelRequest,
        cancel: &CancellationToken,
        on_delta: impl FnMut(&Delta),
    ) -> (Step, End) {
        let open = plasma_provider::stream(
            &self.http,
            &self.provider,
            self.key.as_ref(),
            req,
            self.idle,
        );
        let opened = tokio::select! {
            biased;
            () = cancel.cancelled() => return (Step::default(), End::Cancelled),
            r = open => r,
        };
        match opened {
            Ok(s) => collect(s, cancel, on_delta).await,
            Err(e) => (Step::default(), End::Failed(e)),
        }
    }
}

/// What a tool call returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub output: String,
    pub is_error: bool,
}

/// Runs the tools a model asks for.
pub trait Tools {
    fn call(&mut self, call: &Call) -> impl Future<Output = ToolOutput>;
}

/// Something the loop reports while it runs.
#[derive(Debug)]
pub enum Event<'a> {
    Delta(&'a Delta),
    Retrying {
        attempt: u32,
        wait: Duration,
        error: &'a Error,
    },
    Step(&'a Step),
    ToolDone {
        call: &'a Call,
        output: &'a ToolOutput,
    },
}

/// Why a run stopped.
#[derive(Debug)]
pub enum Stop {
    /// The model finished without asking for tools.
    Done(Finish),
    Failed(Error),
    Cancelled,
    /// `max_steps` ran out with tools still pending.
    StepLimit,
}

/// Runs steps until the model stops asking for tools, appending each
/// assistant message and its tool results to `req.messages`.
pub async fn run(
    model: &Model,
    req: &mut ModelRequest,
    tools: &mut impl Tools,
    max_steps: usize,
    cancel: &CancellationToken,
    mut on_event: impl FnMut(Event<'_>),
) -> Stop {
    for _ in 0..max_steps {
        let mut tries = 0;
        let (step, end) = loop {
            let (step, end) = model.step(req, cancel, |d| on_event(Event::Delta(d))).await;
            let End::Failed(e) = &end else {
                break (step, end);
            };
            let Some(wait) = retry_wait(e, tries) else {
                break (step, end);
            };
            tries += 1;
            on_event(Event::Retrying {
                attempt: tries,
                wait,
                error: e,
            });
            tokio::select! {
                () = cancel.cancelled() => return Stop::Cancelled,
                () = tokio::time::sleep(wait) => {}
            }
        };
        let finish = match end {
            End::Done(f) => f,
            End::Failed(e) => return Stop::Failed(e),
            End::Cancelled => return Stop::Cancelled,
        };
        on_event(Event::Step(&step));
        req.messages.push(step.message());
        if step.calls.is_empty() {
            return Stop::Done(finish);
        }
        let mut results = Vec::with_capacity(step.calls.len());
        for call in &step.calls {
            if cancel.is_cancelled() {
                return Stop::Cancelled;
            }
            let out = tools.call(call).await;
            on_event(Event::ToolDone { call, output: &out });
            results.push(Part::ToolResult {
                id: call.id.clone(),
                output: out.output,
                is_error: out.is_error,
            });
        }
        req.messages.push(Message {
            role: Role::User,
            parts: results,
        });
    }
    Stop::StepLimit
}
