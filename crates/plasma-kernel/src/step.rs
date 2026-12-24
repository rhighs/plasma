use std::time::{Duration, Instant};

use futures_util::{Stream, StreamExt};
use plasma_provider::{Delta, Error, Finish, Part, Usage};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

pub(crate) const RETRIES: u32 = 8;

pub(crate) fn retry_limit(_error: &Error) -> u32 {
    RETRIES
}

const FIRST_WAIT: Duration = Duration::from_secs(2);
const MAX_WAIT: Duration = Duration::from_secs(30);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub id: String,
    pub name: String,
    pub args: String,
    pub extra: Option<Value>,
}

impl Call {
    pub fn input(&self) -> Value {
        if self.args.trim().is_empty() {
            return json!({});
        }
        serde_json::from_str(&self.args).unwrap_or_else(|_| Value::String(self.args.clone()))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Step {
    pub text: String,
    pub phase: Option<String>,
    pub thoughts: Vec<Part>,
    pub calls: Vec<Call>,
    pub usage: Option<Usage>,
    pub first: Option<Instant>,
    reasoning_open: bool,
}

impl Step {
    pub fn is_reasoning_open(&self) -> bool {
        self.reasoning_open
    }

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
            Delta::Text(t) => {
                self.reasoning_open = false;
                self.text.push_str(&t);
            }
            Delta::Reasoning(t) => {
                if self.reasoning_open
                    && let Some(Part::Reasoning {
                        text,
                        signature: None,
                    }) = self.thoughts.last_mut()
                {
                    text.push_str(&t);
                } else {
                    self.thoughts.push(Part::Reasoning {
                        text: t,
                        signature: None,
                    });
                }
                self.reasoning_open = true;
            }
            Delta::Signature(s) => {
                if self.reasoning_open
                    && let Some(Part::Reasoning { signature, .. }) = self.thoughts.last_mut()
                    && signature.is_none()
                {
                    *signature = Some(s);
                } else {
                    self.thoughts.push(Part::Reasoning {
                        text: String::new(),
                        signature: Some(s),
                    });
                }
                self.reasoning_open = false;
            }
            Delta::Redacted(d) => {
                self.reasoning_open = false;
                self.thoughts.push(Part::Redacted(d));
            }
            Delta::ReasoningDetails(d) => {
                self.reasoning_open = false;
                self.thoughts.push(Part::ReasoningDetails(d));
            }
            Delta::Phase(p) => self.phase = Some(p),
            Delta::ToolStart { id, name, .. } => {
                self.reasoning_open = false;
                self.calls.push(Call {
                    id,
                    name,
                    args: String::new(),
                    extra: None,
                });
            }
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

#[derive(Debug)]
pub(crate) enum End {
    Done(Finish),
    Failed(Error),
    Cancelled,
}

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

pub(crate) fn retry_wait(error: &Error, tries: u32) -> Option<Duration> {
    if tries >= retry_limit(error) || !error.retryable() {
        return None;
    }
    let wait = match error {
        Error::Http {
            retry_after: Some(d),
            ..
        } => *d,
        _ => jitter(
            FIRST_WAIT
                .saturating_mul(2u32.saturating_pow(tries))
                .min(MAX_WAIT),
        ),
    };
    (wait <= MAX_RETRY_AFTER).then_some(wait)
}

fn jitter(wait: Duration) -> Duration {
    let half = wait / 2;
    let roll = f64::from(getrandom::u32().unwrap_or(u32::MAX)) / f64::from(u32::MAX);
    half + half.mul_f64(roll)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use plasma_provider::{Delta, Error, Part};

    use super::{RETRIES, Step, retry_limit, retry_wait};

    #[test]
    fn signature_after_text_does_not_attach_to_prior_unsigned_reasoning() {
        let mut step = Step::default();
        step.push(Delta::Reasoning("thinking ".into()));
        step.push(Delta::Reasoning("more".into()));
        step.push(Delta::Text("answer".into()));
        step.push(Delta::Signature("text-sig".into()));
        assert_eq!(step.text, "answer");
        assert_eq!(
            step.thoughts,
            vec![
                Part::Reasoning {
                    text: "thinking more".into(),
                    signature: None,
                },
                Part::Reasoning {
                    text: String::new(),
                    signature: Some("text-sig".into()),
                },
            ]
        );
    }

    #[test]
    fn signature_immediately_after_reasoning_attaches_and_closes_block() {
        let mut step = Step::default();
        step.push(Delta::Reasoning("thinking".into()));
        step.push(Delta::Signature("thought-sig".into()));
        step.push(Delta::Signature("extra-sig".into()));
        assert_eq!(
            step.thoughts,
            vec![
                Part::Reasoning {
                    text: "thinking".into(),
                    signature: Some("thought-sig".into()),
                },
                Part::Reasoning {
                    text: String::new(),
                    signature: Some("extra-sig".into()),
                },
            ]
        );
    }

    #[test]
    fn retry_wait_does_not_retry_idle_timeouts() {
        let timeout = Error::Timeout(Duration::from_secs(120));
        assert!(!timeout.retryable());
        assert_eq!(retry_wait(&timeout, 0), None);
    }

    #[test]
    fn retry_wait_keeps_eight_retries_for_rate_limits_and_overloads() {
        for status in [429, 503, 529] {
            let err = Error::Http {
                status,
                body: String::new(),
                retry_after: None,
            };
            assert_eq!(retry_limit(&err), RETRIES);
            for tries in 0..RETRIES {
                assert!(
                    retry_wait(&err, tries).is_some(),
                    "HTTP {status} should retry on attempt {tries}"
                );
            }
            assert_eq!(retry_wait(&err, RETRIES), None);
        }
        let permanent = Error::Http {
            status: 400,
            body: String::new(),
            retry_after: None,
        };
        assert_eq!(retry_wait(&permanent, 0), None);
    }

    #[test]
    fn retry_wait_jitters_backoff_but_honors_retry_after() {
        let overloaded = Error::Http {
            status: 529,
            body: String::new(),
            retry_after: None,
        };
        for _ in 0..50 {
            let wait = retry_wait(&overloaded, 3).unwrap();
            assert!(wait >= Duration::from_secs(8) && wait <= Duration::from_secs(16));
        }
        let limited = Error::Http {
            status: 429,
            body: String::new(),
            retry_after: Some(Duration::from_secs(7)),
        };
        assert_eq!(retry_wait(&limited, 3), Some(Duration::from_secs(7)));
    }
}
