//! The hook chain. Every kernel lifecycle boundary is an ACLP standard event
//! (`aclp::events`); native policies and ACLP endpoints attach to the same
//! `Hook` trait, keyed by the event's method.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use aclp::events::{
    ClientInfo, ContentBlock, ErrorOccurredParams, InputSubmittedParams,
    InteractionRequestedParams, InteractionResolvedParams, ModelChangedParams, ModelFinishedParams,
    ModelRequestedParams, PermissionRequestedParams, PermissionResolvedParams,
    RunCancellationRequestedParams, RunFinishedParams, RunStartedParams, SessionEndedParams,
    SessionStartedParams, ToolFinishedParams, ToolRequestedParams, ToolStartedParams,
    WorkspaceChangedParams,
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
    WorkspaceChanged(WorkspaceChangedParams),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    Request,
    Notification,
}

/// What a failed or late ACLP request does to the event it guards: `deny`
/// stops it, `allow` lets it go on as if the server had said nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OnError {
    Allow,
    Deny,
}

impl OnError {
    /// Only a guard over an action fails closed, so a crashed server never
    /// blocks a prompt or a model call.
    pub fn default_for(method: &str) -> Self {
        match method {
            "tool.requested" | "permission.requested" => Self::Deny,
            _ => Self::Allow,
        }
    }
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
    /// A hook that fails closed on `method` denies when it errs or misses its
    /// deadline instead of being skipped.
    fn fail_closed(&self, _method: &str) -> bool {
        false
    }
    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>>;
    /// `aclp` for a configured endpoint, `native` for a policy built in.
    fn source(&self) -> &'static str {
        "native"
    }
    /// Called with every finished call so a hook can keep its own counters.
    fn observe(&self, _: Seen, _: Duration) {}
    fn stats(&self) -> Option<Stats> {
        None
    }
    /// Starts the counters from those of the hook of the same name that a
    /// reload replaced.
    fn restore(&self, _: Stats) {}
}

/// What one call to a hook came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Noop,
    Allow,
    Deny,
    Context,
    Rewrite,
    Title,
    Failed,
    Timeout,
    /// A notification the endpoint accepted.
    Delivered,
}

/// An ACLP binding's counters for this process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub allows: u64,
    pub denies: u64,
    pub contexts: u64,
    pub rewrites: u64,
    pub delivered: u64,
    pub failures: u64,
    pub timeouts: u64,
    pub last_ms: Option<u64>,
    pub last: Option<String>,
}

/// One ACLP endpoint bound to one or more events, all delivered the same way.
#[derive(Clone)]
pub struct Binding {
    pub name: String,
    pub events: Vec<String>,
    pub url: String,
    pub delivery: Delivery,
    pub deadline_ms: u64,
    /// `None` takes [`OnError::default_for`] each event.
    pub on_error: Option<OnError>,
    /// The endpoint's immutable contract version, recorded on decisions.
    pub version: String,
    /// Sent as `Authorization: Bearer`; never logged.
    pub token: Option<String>,
}

impl Binding {
    pub fn new(name: &str, events: &[&str], url: &str, delivery: Delivery) -> Self {
        Self {
            name: name.to_owned(),
            events: events.iter().map(|e| (*e).to_owned()).collect(),
            url: url.to_owned(),
            delivery,
            deadline_ms: 2_000,
            on_error: None,
            version: "1".into(),
            token: None,
        }
    }
}

impl fmt::Debug for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Binding")
            .field("name", &self.name)
            .field("events", &self.events)
            .field("url", &self.url)
            .field("delivery", &self.delivery)
            .field("deadline_ms", &self.deadline_ms)
            .field("on_error", &self.on_error)
            .field("version", &self.version)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// The ACLP client of one binding: its deadline, bearer token, identity and
/// the events it consents to send.
pub(crate) fn client_for(
    b: &Binding,
    on_error: impl Fn(&ClientError) + Send + Sync + 'static,
) -> Result<Client, String> {
    let mut opts = ClientOptions::new(&b.url)
        .timeout(Duration::from_millis(b.deadline_ms))
        .client(ClientInfo {
            name: "plasma".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            harness: None,
        })
        .events(b.events.clone())
        .on_error(on_error);
    if let Some(t) = &b.token {
        opts = opts.authorization(format!("Bearer {t}"));
    }
    Client::new(opts).map_err(|e| e.to_string())
}

/// Plasma's result contract for ACLP request callbacks; an empty object or an
/// empty `context` is a no-op. Precedence: `decision`, then `arguments`, then
/// `context`, whose items are text or `{ "content": text }` objects.
pub fn result_schema() -> Result<ResultSchema<Value>, aclp::SchemaError> {
    ResultSchema::new(json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": {
            "decision": { "enum": ["allow", "deny"] },
            "reason": { "type": "string" },
            "arguments": { "type": "object" },
            "context": {
                "type": "array",
                "items": {
                    "anyOf": [
                        { "type": "string" },
                        {
                            "type": "object",
                            "properties": { "content": { "type": "string" } },
                            "required": ["content"]
                        }
                    ]
                }
            }
        },
        "additionalProperties": false
    }))
}

#[derive(Debug)]
pub(crate) struct Aclp {
    b: Binding,
    client: Client,
    schema: ResultSchema<Value>,
    stats: Mutex<Stats>,
}

impl Aclp {
    pub(crate) fn new(b: Binding) -> Result<Self, String> {
        let name = b.name.clone();
        let err = |m: String| format!("ACLP binding `{name}`: {m}");
        if b.events.is_empty() {
            return Err(err("no events".into()));
        }
        for e in &b.events {
            if !EMITTED.contains(&e.as_str()) {
                return Err(err(format!("plasma does not emit `{e}`")));
            }
            if b.delivery == Delivery::Request && !GUARDED.contains(&e.as_str()) {
                return Err(err(format!(
                    "request delivery needs a blocking boundary ({}), not `{e}`",
                    GUARDED.join(", ")
                )));
            }
        }
        let client = client_for(&b, |_| {}).map_err(err)?;
        Ok(Self {
            client,
            schema: result_schema().map_err(|e| e.to_string())?,
            stats: Mutex::new(Stats::default()),
            b,
        })
    }
}

impl Hook for Aclp {
    fn actor(&self) -> &str {
        &self.b.name
    }

    fn revision(&self) -> &str {
        &self.b.version
    }

    fn source(&self) -> &'static str {
        "aclp"
    }

    fn delivery(&self, method: &str) -> Option<Delivery> {
        self.b
            .events
            .iter()
            .any(|e| e == method)
            .then_some(self.b.delivery)
    }

    fn deadline(&self) -> Option<Duration> {
        Some(Duration::from_millis(self.b.deadline_ms + 250))
    }

    fn fail_closed(&self, method: &str) -> bool {
        self.b
            .on_error
            .unwrap_or_else(|| OnError::default_for(method))
            == OnError::Deny
    }

    fn call<'a>(&'a self, ev: &'a Lifecycle) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            if self.b.delivery == Delivery::Notification {
                // Only this hook's notifier task uses this client, one event at
                // a time, so `flush` reports exactly this event's admission:
                // an HTTP 202 from the endpoint, not that its callback ran.
                ev.notify(&self.client).map_err(|e| causes(&e))?;
                return match self.client.flush().await {
                    Ok(()) => Ok(Outcome::Noop),
                    Err(f) => Err(f
                        .failures()
                        .iter()
                        .map(|e| causes(e))
                        .collect::<Vec<_>>()
                        .join("; ")),
                };
            }
            ev.request(&self.client, &self.schema)
                .await
                .map(|v| reply(&v, &self.b.name))
                .map_err(|e| format!("ACLP endpoint {} failed: {}", self.b.name, causes(&e)))
        })
    }

    fn observe(&self, seen: Seen, took: Duration) {
        let mut s = self.stats.lock().unwrap_or_else(PoisonError::into_inner);
        match seen {
            Seen::Allow => s.allows += 1,
            Seen::Deny => s.denies += 1,
            Seen::Context => s.contexts += 1,
            Seen::Rewrite => s.rewrites += 1,
            Seen::Delivered => s.delivered += 1,
            Seen::Failed => s.failures += 1,
            Seen::Timeout => s.timeouts += 1,
            Seen::Noop | Seen::Title => {}
        }
        s.last_ms = Some(u64::try_from(took.as_millis()).unwrap_or(u64::MAX));
        s.last = Some(format!("{seen:?}").to_lowercase());
    }

    fn stats(&self) -> Option<Stats> {
        Some(
            self.stats
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        )
    }

    fn restore(&self, s: Stats) {
        *self.stats.lock().unwrap_or_else(PoisonError::into_inner) = s;
    }
}

/// An error and its sources: aclp's transport error hides a timeout or a
/// refused connection in its source.
fn causes(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let c_msg = c.to_string();
        if !out.contains(&c_msg) {
            out.push_str(": ");
            out.push_str(&c_msg);
        }
        cur = c.source();
    }
    out
}

fn reply(v: &Value, name: &str) -> Outcome {
    let reason = v["reason"].as_str();
    match v["decision"].as_str() {
        Some("deny") => {
            return Outcome::Deny(
                reason.map_or_else(|| format!("denied by {name}"), str::to_owned),
            );
        }
        Some("allow") => return Outcome::Allow,
        _ => {}
    }
    if let Some(a) = v.get("arguments") {
        return Outcome::Rewrite(a.clone());
    }
    let context: Vec<String> = v
        .get("context")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().or_else(|| c["content"].as_str()))
        .filter(|c| !c.trim().is_empty())
        .map(str::to_owned)
        .collect();
    if context.is_empty() {
        return Outcome::Noop;
    }
    Outcome::Context(context)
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
    pub source: &'static str,
    pub revision: String,
    pub outcome: Outcome,
    /// The tool call or permission request the decision is about.
    pub subject: Option<Value>,
    /// A rewrite's arguments before the hook changed them.
    pub before: Option<Value>,
    /// A context reply's bytes and items as offered, before the shared bound.
    pub offered: Option<(usize, usize)>,
}

/// Most context bytes and items all hooks at one boundary may inject.
const CONTEXT_CAP: usize = 16 * 1024;
const CONTEXT_ITEMS: usize = 64;

/// Takes what fits of `c` from the boundary's remaining budget, cutting the
/// last item at a char boundary.
fn bounded(c: &[String], left: &mut usize, items: &mut usize) -> Vec<String> {
    let mut out = Vec::new();
    for t in c {
        if *items == 0 || *left == 0 {
            break;
        }
        let mut cut = t.len().min(*left);
        while !t.is_char_boundary(cut) {
            cut -= 1;
        }
        if cut == 0 {
            break;
        }
        *left -= cut;
        *items -= 1;
        out.push(t[..cut].to_owned());
        if cut < t.len() {
            break;
        }
    }
    out
}

impl Ruled {
    pub fn json(&self, method: &str, run_id: Option<&str>) -> Value {
        let mut outcome = self.outcome.json();
        if let (Outcome::Context(c), Some((bytes, items))) = (&self.outcome, self.offered) {
            let kept = c.iter().map(String::len).sum::<usize>();
            outcome["bytes"] = json!(kept);
            if kept < bytes || c.len() < items {
                outcome["truncated"] = json!(true);
                outcome["offered_bytes"] = json!(bytes);
                outcome["omitted_items"] = json!(items - c.len());
            }
        }
        if let Some(b) = &self.before {
            outcome["before"] = b.clone();
        }
        json!({
            "method": method,
            "run_id": run_id,
            "actor": self.actor,
            "source": self.source,
            "revision": self.revision,
            "subject": self.subject,
            "outcome": outcome,
        })
    }
}

fn seen(o: &Outcome) -> Seen {
    match o {
        Outcome::Noop => Seen::Noop,
        Outcome::Allow => Seen::Allow,
        Outcome::Deny(_) => Seen::Deny,
        Outcome::Rewrite(_) => Seen::Rewrite,
        Outcome::Context(_) => Seen::Context,
        Outcome::Title(_) => Seen::Title,
    }
}

fn subject(ev: &Lifecycle) -> Option<Value> {
    match ev {
        Lifecycle::ToolRequested(p) => Some(json!({ "tool": p.call.name, "call_id": p.call.id })),
        Lifecycle::PermissionRequested(p) => Some(json!({ "request_id": p.request_id })),
        _ => None,
    }
}

/// Runs the request hooks for `ev` in order. A deny stops the chain and
/// beats any earlier allow; a rewrite feeds the next hook. A hook that errs or misses its deadline is
/// skipped, unless it fails closed on the event, in which case it denies.
pub(crate) async fn decide(
    hooks: &[Arc<dyn Hook>],
    ev: &mut Lifecycle,
    deadline: Duration,
    skipped: impl Fn(&str, String),
) -> (Decision, Vec<Ruled>) {
    let method = ev.method();
    let mut d = Decision::default();
    let mut ruled = Vec::new();
    let (mut left, mut items) = (CONTEXT_CAP, CONTEXT_ITEMS);
    for h in hooks
        .iter()
        .filter(|h| h.delivery(method) == Some(Delivery::Request))
    {
        let wait = h.deadline().unwrap_or(deadline);
        let t0 = Instant::now();
        let outcome = match tokio::time::timeout(wait, h.call(ev)).await {
            Ok(Ok(o)) => {
                h.observe(seen(&o), t0.elapsed());
                o
            }
            Ok(Err(e)) if h.fail_closed(method) => {
                h.observe(Seen::Failed, t0.elapsed());
                Outcome::Deny(format!("{} failed: {e}", h.actor()))
            }
            Err(_) if h.fail_closed(method) => {
                h.observe(Seen::Timeout, t0.elapsed());
                Outcome::Deny(format!(
                    "{} missed its {}ms deadline",
                    h.actor(),
                    wait.as_millis()
                ))
            }
            Ok(Err(e)) => {
                h.observe(Seen::Failed, t0.elapsed());
                skipped(h.actor(), e);
                continue;
            }
            Err(_) => {
                h.observe(Seen::Timeout, t0.elapsed());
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
        let mut before = None;
        let mut offered = None;
        let outcome = match outcome {
            Outcome::Context(c) => {
                offered = Some((c.iter().map(String::len).sum(), c.len()));
                Outcome::Context(bounded(&c, &mut left, &mut items))
            }
            o => o,
        };
        match &outcome {
            Outcome::Deny(r) => d.deny = Some(r.clone()),
            Outcome::Allow => d.allow = true,
            Outcome::Rewrite(v) => {
                if let Lifecycle::ToolRequested(p) = ev {
                    before = Some(std::mem::replace(&mut p.call.arguments, v.clone()));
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
            source: h.source(),
            revision: h.revision().to_owned(),
            outcome,
            subject: subject(ev),
            before,
            offered,
        });
        if stop {
            break;
        }
    }
    (d, ruled)
}
