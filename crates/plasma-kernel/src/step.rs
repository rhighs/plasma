//! Stream collection and retry backoff for one model step.

use std::time::{Duration, Instant};

use futures_util::{Stream, StreamExt};
use plasma_provider::{Delta, Error, Finish, Part, Usage};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

/// Retries of a step that failed with a retryable error.
pub(crate) const RETRIES: u32 = 8;

const FIRST_WAIT: Duration = Duration::from_secs(2);
const MAX_WAIT: Duration = Duration::from_secs(30);
/// A `Retry-After` longer than this is a quota window, not a blip.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);

/// One tool call the model asked for, with its raw argument JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub id: String,
    pub name: String,
    pub args: String,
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
pub(crate) struct Step {
    pub text: String,
    pub thoughts: Vec<Part>,
    pub calls: Vec<Call>,
    pub usage: Option<Usage>,
    pub first: Option<Instant>,
}

impl Step {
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
}

/// How a step's stream ended.
#[derive(Debug)]
pub(crate) enum End {
    Done(Finish),
    Failed(Error),
    Cancelled,
}

/// Drains a delta stream into a [`Step`], handing the step-so-far and each
/// delta to `on_delta` before folding it in.
pub(crate) async fn collect_with_step<S>(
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
pub(crate) fn retry_wait(error: &Error, tries: u32) -> Option<Duration> {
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
