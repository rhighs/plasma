//! The hook chain. Every kernel lifecycle boundary is an ACLP standard event
//! (`aclp::events`); native policies and ACLP endpoints attach to the same
//! `Hook` trait, keyed by the event's method.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use aclp::events::{
    ContentBlock, ErrorOccurredParams, InputSubmittedParams, InteractionRequestedParams,
    InteractionResolvedParams, ModelChangedParams, ModelFinishedParams, ModelRequestedParams,
    PermissionRequestedParams, PermissionResolvedParams, RunCancellationRequestedParams,
    RunFinishedParams, RunStartedParams, SessionEndedParams, SessionStartedParams,
    ToolFinishedParams, ToolRequestedParams, ToolStartedParams,
};
use aclp::{Client, ClientError, ClientOptions, ResultSchema};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};

macro_rules! lifecycle {
    ($($v:ident($p:ty)),* $(,)?) => {
        /// The ACLP events the kernel emits, carrying their standard params.
        #[derive(Debug, Clone)]
        pub enum Lifecycle {
            $($v($p)),*
        }

        /// Methods of every `Lifecycle` variant, the events a binding may name.
        pub const EMITTED: &[&str] = &[$(<$p as aclp::Event>::METHOD),*];

        impl Lifecycle {
            pub fn method(&self) -> &'static str {
                match self {
                    $(Self::$v(_) => <$p as aclp::Event>::METHOD),*
                }
            }

            pub fn params(&self) -> Value {
                match self {
                    $(Self::$v(p) => serde_json::to_value(p).unwrap_or(Value::Null)),*
                }
            }

            async fn request(&self, c: &Client, s: &ResultSchema<Value>) -> Result<Value, ClientError> {
                match self {
                    $(Self::$v(p) => c.request(p, s).await),*
                }
            }

            fn notify(&self, c: &Client) -> Result<(), ClientError> {
                match self {
                    $(Self::$v(p) => c.notify(p)),*
                }
            }
        }
    };
}

lifecycle! {
    SessionStarted(SessionStartedParams),
    SessionEnded(SessionEndedParams),
    InputSubmitted(InputSubmittedParams),
    RunStarted(RunStartedParams),
    RunFinished(RunFinishedParams),
    RunCancellationRequested(RunCancellationRequestedParams),
    ModelRequested(ModelRequestedParams),
    ModelFinished(ModelFinishedParams),
    ModelChanged(ModelChangedParams),
    ToolRequested(ToolRequestedParams),
    ToolStarted(ToolStartedParams),
    ToolFinished(ToolFinishedParams),
    PermissionRequested(PermissionRequestedParams),
    PermissionResolved(PermissionResolvedParams),
    InteractionRequested(InteractionRequestedParams),
    InteractionResolved(InteractionResolvedParams),
    ErrorOccurred(ErrorOccurredParams),
}

/// Boundaries where the kernel holds its continuation for request hooks.
/// Every other event is notification-only.
pub const GUARDED: &[&str] = &[
    "input.submitted",
    "model.requested",
    "tool.requested",
    "permission.requested",
];

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Noop,
    Allow,
    Deny(String),
    /// Replacement tool arguments.
    Rewrite(Value),
    /// Text appended to the model input.
    Context(Vec<String>),
    Title(String),
}

impl Outcome {
    /// What each guarded boundary lets a hook change; anything else is
    /// ignored.
    fn permitted(&self, method: &str) -> bool {
        match (self, method) {
            (Self::Noop, _) => true,
            (Self::Deny(_), m) => GUARDED.contains(&m),
            (Self::Allow, "permission.requested") => true,
            (Self::Rewrite(v), "tool.requested") => v.is_object(),
            (Self::Context(_), "input.submitted" | "model.requested") => true,
            (Self::Title(_), "input.submitted") => true,
            _ => false,
        }
    }

    fn json(&self) -> Value {
        match self {
            Self::Noop => json!({ "type": "noop" }),
            Self::Allow => json!({ "type": "allow" }),
            Self::Deny(r) => json!({ "type": "deny", "reason": r }),
            Self::Rewrite(v) => json!({ "type": "rewrite", "arguments": v }),
            Self::Context(c) => json!({ "type": "context", "context": c }),
            Self::Title(t) => json!({ "type": "title", "title": t }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    Request,
    Notification,
}

pub trait Hook: Send + Sync + fmt::Debug {
    /// Recorded as the decision's actor: a policy name or an endpoint URL.
    fn actor(&self) -> &str;
    fn revision(&self) -> &str;
    fn delivery(&self, method: &str) -> Option<Delivery>;
    /// `None` uses the kernel's `hook_deadline`.
    fn deadline(&self) -> Option<Duration> {
        None
    }
    /// A fail-closed hook that misses its deadline denies instead of being
    /// skipped; ACLP requests are fail-closed by protocol.
    fn fail_closed(&self) -> bool {
        false
    }
    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>>;
}

/// One ACLP endpoint bound to one event.
#[derive(Debug, Clone, Deserialize)]
pub struct Binding {
    pub event: String,
    pub url: String,
    pub delivery: Delivery,
    #[serde(default = "default_deadline")]
    pub deadline_ms: u64,
    /// The endpoint's immutable contract version, recorded on decisions.
    #[serde(default = "default_version")]
    pub version: String,
}

fn default_deadline() -> u64 {
    2_000
}

fn default_version() -> String {
    "1".into()
}

/// Plasma's result contract for ACLP request callbacks; an empty object is a
/// no-op. Precedence: `decision`, then `arguments`, then `context`.
pub fn result_schema() -> Result<ResultSchema<Value>, aclp::SchemaError> {
    ResultSchema::new(json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": {
            "decision": { "enum": ["allow", "deny"] },
            "reason": { "type": "string" },
            "arguments": { "type": "object" },
            "context": { "type": "array", "items": { "type": "string" } }
        },
        "additionalProperties": false
    }))
}

#[derive(Debug)]
pub(crate) struct Aclp {
    b: Binding,
    client: Client,
    schema: ResultSchema<Value>,
}

impl Aclp {
    pub(crate) fn new(b: Binding, drops: Arc<AtomicU64>) -> Result<Self, String> {
        if !EMITTED.contains(&b.event.as_str()) {
            return Err(format!(
                "ACLP binding for `{}`: plasma does not emit this event",
                b.event
            ));
        }
        if b.delivery == Delivery::Request && !GUARDED.contains(&b.event.as_str()) {
            return Err(format!(
                "ACLP binding for `{}`: request delivery needs a blocking boundary ({})",
                b.event,
                GUARDED.join(", ")
            ));
        }
        let client = Client::new(
            ClientOptions::new(&b.url)
                .timeout(Duration::from_millis(b.deadline_ms))
                .on_error(move |_| {
                    drops.fetch_add(1, Ordering::Relaxed);
                }),
        )
        .map_err(|e| format!("ACLP binding for `{}`: {e}", b.event))?;
        Ok(Self {
            client,
            schema: result_schema().map_err(|e| e.to_string())?,
            b,
        })
    }
}

impl Hook for Aclp {
    fn actor(&self) -> &str {
        &self.b.url
    }

    fn revision(&self) -> &str {
        &self.b.version
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == self.b.event).then_some(self.b.delivery)
    }

    fn deadline(&self) -> Option<Duration> {
        Some(Duration::from_millis(self.b.deadline_ms + 250))
    }

    fn fail_closed(&self) -> bool {
        true
    }

    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            if self.b.delivery == Delivery::Notification {
                return ev
                    .notify(&self.client)
                    .map(|()| Outcome::Noop)
                    .map_err(|e| e.to_string());
            }
            Ok(match ev.request(&self.client, &self.schema).await {
                Ok(v) => reply(&v, &self.b.url),
                Err(e) => Outcome::Deny(format!("ACLP endpoint {} failed: {e}", self.b.url)),
            })
        })
    }
}

fn reply(v: &Value, url: &str) -> Outcome {
    let reason = v["reason"].as_str();
    match v["decision"].as_str() {
        Some("deny") => {
            return Outcome::Deny(reason.map_or_else(|| format!("denied by {url}"), str::to_owned));
        }
        Some("allow") => return Outcome::Allow,
        _ => {}
    }
    if let Some(a) = v.get("arguments") {
        return Outcome::Rewrite(a.clone());
    }
    match v.get("context").and_then(Value::as_array) {
        Some(c) => Outcome::Context(
            c.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        ),
        None => Outcome::Noop,
    }
}

/// Titles an untitled session from its first prompt, with no model call.
#[derive(Debug)]
pub struct Title;

impl Hook for Title {
    fn actor(&self) -> &str {
        "title"
    }

    fn revision(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        (method == "input.submitted").then_some(Delivery::Request)
    }

    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            let Lifecycle::InputSubmitted(p) = ev else {
                return Ok(Outcome::Noop);
            };
            let line = p
                .content
                .iter()
                .find_map(|b| match b {
                    ContentBlock::Text { text } => text.lines().find(|l| !l.trim().is_empty()),
                    _ => None,
                })
                .unwrap_or_default()
                .trim();
            let title: String = line.chars().take(60).collect();
            Ok(if title.is_empty() {
                Outcome::Noop
            } else {
                Outcome::Title(title)
            })
        })
    }
}

/// What the request hooks decided at one guarded boundary.
#[derive(Debug, Default)]
pub(crate) struct Decision {
    pub deny: Option<String>,
    pub allow: bool,
    pub args: Option<Value>,
    pub context: Vec<String>,
    pub title: Option<String>,
}

pub(crate) struct Ruled {
    pub actor: String,
    pub revision: String,
    pub outcome: Outcome,
}

impl Ruled {
    pub fn json(&self, method: &str, run_id: Option<&str>) -> Value {
        json!({
            "method": method,
            "run_id": run_id,
            "actor": self.actor,
            "revision": self.revision,
            "outcome": self.outcome.json(),
        })
    }
}

/// Runs the request hooks for `ev` in order. A deny stops the chain and
/// beats any earlier allow; a rewrite feeds the next hook. A hook that errs or misses its deadline is
/// skipped, unless it is fail-closed, in which case it denies.
pub(crate) async fn decide(
    hooks: &[Arc<dyn Hook>],
    ev: &mut Lifecycle,
    deadline: Duration,
    skipped: impl Fn(&str, String),
) -> (Decision, Vec<Ruled>) {
    let method = ev.method();
    let mut d = Decision::default();
    let mut ruled = Vec::new();
    for h in hooks
        .iter()
        .filter(|h| h.delivery(method) == Some(Delivery::Request))
    {
        let wait = h.deadline().unwrap_or(deadline);
        let outcome = match tokio::time::timeout(wait, h.call(ev)).await {
            Ok(Ok(o)) => o,
            Ok(Err(e)) if h.fail_closed() => Outcome::Deny(format!("{} failed: {e}", h.actor())),
            Err(_) if h.fail_closed() => Outcome::Deny(format!(
                "{} missed its {}ms deadline",
                h.actor(),
                wait.as_millis()
            )),
            Ok(Err(e)) => {
                skipped(h.actor(), e);
                continue;
            }
            Err(_) => {
                skipped(
                    h.actor(),
                    format!("missed its {}ms deadline", wait.as_millis()),
                );
                continue;
            }
        };
        if outcome == Outcome::Noop || !outcome.permitted(method) {
            continue;
        }
        match &outcome {
            Outcome::Deny(r) => d.deny = Some(r.clone()),
            Outcome::Allow => d.allow = true,
            Outcome::Rewrite(v) => {
                if let Lifecycle::ToolRequested(p) = ev {
                    p.call.arguments = v.clone();
                }
                d.args = Some(v.clone());
            }
            Outcome::Context(c) => d.context.extend(c.iter().cloned()),
            Outcome::Title(t) => d.title = Some(t.clone()),
            Outcome::Noop => {}
        }
        let stop = matches!(outcome, Outcome::Deny(_));
        ruled.push(Ruled {
            actor: h.actor().to_owned(),
            revision: h.revision().to_owned(),
            outcome,
        });
        if stop {
            break;
        }
    }
    (d, ruled)
}
