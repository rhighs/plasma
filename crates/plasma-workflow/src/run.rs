use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use plasma_store::{Event, NewEvent};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::js::{self, Msg, Settle};
use crate::{
    AgentCall, AgentOut, Def, EnduranceCall, RESTARTED, Runner, Status, Usage, endurance_command,
    ev, fold, kind, schema,
};

const MAX_AGENTS: u32 = 1000;
/// The largest step value or run result, serialized: 1 MB.
const MAX_VALUE: usize = 1 << 20;
const MAX_LOGS: usize = 1000;
const MAX_LOG_BYTES: usize = 1 << 20;
const CORRECTIONS: u32 = 2;
const CACHE_KEYS: [&str; 7] = [
    "schema",
    "model",
    "effort",
    "isolation",
    "agentType",
    "subagent_type",
    "disallowedTools",
];

/// What a run starts from.
#[derive(Debug, Clone)]
pub struct Start {
    pub run_id: String,
    pub session_id: String,
    pub def: Def,
    pub args: Value,
    pub input: Option<String>,
    /// At most this many `agent()` calls run at once.
    pub parallel: usize,
}

/// Pause stops at the next `agent()` boundary; cancel stops in-flight calls too.
#[derive(Debug, Clone)]
pub struct Control {
    pub pause: CancellationToken,
    pub cancel: CancellationToken,
    steps: mpsc::UnboundedSender<StepCmd>,
    inbox: Arc<Mutex<Option<mpsc::UnboundedReceiver<StepCmd>>>>,
}

/// What `Control::step` does to one running `agent()` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepAction {
    /// Stop the call; `agent()` resolves to null.
    Skip,
    /// Stop the call and run it again as a new attempt.
    Restart,
}

type StepCmd = (String, StepAction, oneshot::Sender<Result<(), String>>);

impl Default for Control {
    fn default() -> Self {
        let (steps, inbox) = mpsc::unbounded_channel();
        Self {
            pause: CancellationToken::new(),
            cancel: CancellationToken::new(),
            steps,
            inbox: Arc::new(Mutex::new(Some(inbox))),
        }
    }
}

impl Control {
    /// Skips or restarts the running `agent()` call `key`, once its current attempt has stopped.
    pub async fn step(&self, key: &str, action: StepAction) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.steps
            .send((key.to_owned(), action, tx))
            .map_err(|_| "the workflow run is not running".to_owned())?;
        rx.await
            .map_err(|_| "the workflow run stopped".to_owned())?
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Completed(Value),
    Failed(String),
    Paused(String),
    Cancelled,
}

/// The `workflow.started` event for `start`; it carries the script so a later process can resume the run.
pub fn started(start: &Start) -> NewEvent {
    let m = &start.def.script.meta;
    ev(
        &start.run_id,
        kind::STARTED,
        json!({
            "session_id": start.session_id,
            "workflow": m.name,
            "source": start.def.source,
            "path": start.def.path.as_ref().map(|p| p.display().to_string()),
            "description": m.description,
            "input": start.input,
            "args": start.args,
            "phases": m.phases,
            "script": start.def.script.source,
        }),
    )
}

impl Start {
    /// Rebuilds a run's start from its `workflow.started` event, for resume and retry.
    pub fn from_history(history: &[Event], parallel: usize) -> Result<Self, String> {
        let e = history
            .iter()
            .find(|e| e.kind == kind::STARTED)
            .ok_or("the run has no start event")?;
        let s = |k: &str| e.data.get(k).and_then(Value::as_str).map(str::to_owned);
        Ok(Self {
            run_id: e.aggregate_id.clone(),
            session_id: s("session_id").unwrap_or_default(),
            def: Def {
                source: serde_json::from_value(e.data.get("source").cloned().unwrap_or_default())
                    .map_err(|err| err.to_string())?,
                path: s("path").map(Into::into),
                script: crate::parse(&s("script").ok_or("the run has no stored script")?)?,
            },
            args: e.data.get("args").cloned().unwrap_or_default(),
            input: s("input"),
            parallel,
        })
    }
}

/// The event that pauses a run a previous process left in flight; `None` when the run is not live.
pub fn recover(history: &[Event]) -> Option<NewEvent> {
    let d = fold(history)?;
    (d.run.status == Status::Running)
        .then(|| ev(&d.run.id, kind::PAUSED, json!({ "reason": RESTARTED })))
}

type Flight<'a> = BoxFuture<'a, (u32, AgentCall, u32, Usage, Result<AgentOut, String>)>;

/// Runs (or resumes, or retries) a workflow. `history` is the run's events so far: finished `agent()` calls replay
/// from it, failed and interrupted ones run again. Every state change is written through `runner.record`.
pub async fn run(runner: &dyn Runner, start: Start, history: &[Event], ctl: Control) -> End {
    let mut d = Driver {
        runner,
        id: start.run_id.clone(),
        journal: HashMap::new(),
        attempts: HashMap::new(),
        spent: 0.0,
        logs: 0,
        log_bytes: 0,
    };
    let completed = history.iter().any(|event| event.kind == kind::COMPLETED);
    let mut failed = HashMap::new();
    for e in history {
        let key = e
            .data
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let n = |k: &str| {
            e.data
                .pointer(&format!("/usage/{k}"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        };
        match e.kind.as_str() {
            kind::STEP_STARTED => *d.attempts.entry(key).or_insert(0) += 1,
            kind::STEP_FINISHED => {
                d.spent += n("input") + n("output");
                d.journal
                    .insert(key, e.data.get("value").cloned().unwrap_or(Value::Null));
            }
            kind::EFFECT_FINISHED => {
                d.journal
                    .insert(key, e.data.get("value").cloned().unwrap_or(Value::Null));
            }
            kind::STEP_CANCELLED => d.spent += n("input") + n("output"),
            kind::STEP_FAILED => {
                d.spent += n("input") + n("output");
                if completed && let Some(error) = e.data.get("error").and_then(Value::as_str) {
                    failed.insert(key, error.to_owned());
                }
            }
            kind::LOG if e.data.get("truncated").is_some() => d.logs = MAX_LOGS + 1,
            kind::LOG => {
                d.logs += 1;
                d.log_bytes += e
                    .data
                    .get("text")
                    .and_then(Value::as_str)
                    .map_or(0, str::len);
            }
            _ => {}
        }
    }
    let first = match fold(history) {
        None => Some(started(&start)),
        Some(r) if r.run.status != Status::Running => Some(ev(&d.id, kind::RESUMED, json!({}))),
        Some(_) => None,
    };
    if let Some(first) = first
        && let Err(e) = d.record(vec![first]).await
    {
        return End::Failed(e);
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (stx, srx) = std::sync::mpsc::channel::<Settle>();
    if let Err(e) = js::spawn(
        start.def.script.body.clone(),
        start.args.to_string(),
        d.spent,
        js::SLICE,
        tx,
        srx,
    ) {
        return d.fail(format!("cannot start the script thread: {e}")).await;
    }
    let mut effects = Effects::default();
    let mut effect_seen = HashMap::new();
    let mut effect_index = 0u32;
    let mut flight: FuturesUnordered<Flight<'_>> = FuturesUnordered::new();
    let mut tokens: HashMap<u32, (CancellationToken, String)> = HashMap::new();
    let mut queue: VecDeque<(u32, AgentCall)> = VecDeque::new();
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut index = 0u32;
    let mut paused = false;
    let mut steps = ctl
        .inbox
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_else(|| mpsc::unbounded_channel().1);
    let mut acting: HashMap<u32, (StepAction, oneshot::Sender<Result<(), String>>)> =
        HashMap::new();
    // Replaying recorded calls repeats the logs written around them; up to the recorded count, they are skipped
    // until the first call that runs anew.
    let mut replay = !d.journal.is_empty();
    let mut skip = d.logs;
    let settle = |id: u32, res: Result<String, String>, spent: f64| {
        let _ = stx.send(Settle { id, res, spent });
    };
    loop {
        let step: Result<Option<End>, String> = tokio::select! {
            biased;
            () = ctl.cancel.cancelled() => {
                d.stop(&mut tokens, &mut flight, &mut effects).await;
                d.record(vec![ev(&d.id, kind::CANCELLED, json!({}))]).await.map(|()| Some(End::Cancelled))
            }
            () = ctl.pause.cancelled(), if !paused => {
                paused = true;
                Ok(None)
            }
            Some((key, action, reply)) = steps.recv() => {
                let running = tokens
                    .iter()
                    .find(|(id, (_, k))| *k == key && !acting.contains_key(*id))
                    .map(|(id, (t, _))| (*id, t.clone()));
                match running {
                    Some(_) if paused && action == StepAction::Restart => {
                        let _ = reply.send(Err("the workflow run is pausing".into()));
                    }
                    Some((id, t)) => {
                        t.cancel();
                        acting.insert(id, (action, reply));
                    }
                    None => {
                        let _ = reply.send(Err(format!("agent {key} is not running")));
                    }
                }
                Ok(None)
            }
            Some((id, call, n, used, res)) = flight.next(), if !flight.is_empty() => {
                tokens.remove(&id);
                if let Some((action, reply)) = acting.remove(&id) {
                    // The stopped attempt's output, if it finished anyway, is dropped.
                    let used = res.as_ref().map_or(used, |out| add(used, out.usage));
                    let done = match action {
                        StepAction::Skip => d.skipped(&call, used).await.map(|()| {
                            settle(id, Ok(Value::Null.to_string()), d.spent);
                        }),
                        StepAction::Restart => match d.cancelled(&call.key, used).await {
                            Ok(()) => d.begin(&call).await.map(|()| {
                                let t = CancellationToken::new();
                                tokens.insert(id, (t.clone(), call.key.clone()));
                                flight.push(dispatch(runner, id, call.clone(), 0, Usage::default(), call, t));
                            }),
                            Err(e) => Err(e),
                        },
                    };
                    let _ = reply.send(done.clone());
                    done.map(|()| None)
                } else {
                match res {
                    Ok(out) => {
                        let used = add(used, out.usage);
                        match answer(&call, &out) {
                            Ok(v) => {
                                let s = v.to_string();
                                let size = if call.schema.is_some() { s.len().max(out.text.len()) } else { s.len() };
                                if size > MAX_VALUE {
                                    let e = format!("the agent reply is {size} bytes, over the 1 MB limit for a step value");
                                    d.failed(&call.key, &e, used).await.map(|()| {
                                        settle(id, Err(e), d.spent);
                                        None
                                    })
                                } else {
                                    d.finished(&call, &out, used, &v).await.map(|()| {
                                        settle(id, Ok(s), d.spent);
                                        None
                                    })
                                }
                            }
                            Err(e) if n < CORRECTIONS => {
                                let mut again = call.clone();
                                again.prompt = correction(&call, &e);
                                let t = CancellationToken::new();
                                tokens.insert(id, (t.clone(), call.key.clone()));
                                flight.push(dispatch(runner, id, call, n + 1, used, again, t));
                                Ok(None)
                            }
                            Err(e) => {
                                let e = format!("the reply does not match the schema: {e}");
                                d.failed(&call.key, &e, used).await.map(|()| {
                                    settle(id, Err(e), d.spent);
                                    None
                                })
                            }
                        }
                    }
                    Err(e) => d.failed(&call.key, &e, used).await.map(|()| {
                        settle(id, Err(e), d.spent);
                        None
                    }),
                }
                }
            }
            Some((id, call, res)) = effects.flight.next(), if !effects.flight.is_empty() => {
                effects.tokens.remove(&id);
                let res = res.and_then(|v| {
                    if v.to_string().len() > MAX_VALUE { Err("Endurance output exceeds 1 MiB".into()) } else { Ok(v) }
                });
                let (kind, data) = match &res {
                    Ok(v) => (kind::EFFECT_FINISHED, json!({ "key": call.key, "value": v })),
                    Err(e) => (kind::EFFECT_FAILED, json!({ "key": call.key, "error": e })),
                };
                match d.record(vec![ev(&d.id, kind, data)]).await {
                    Ok(()) => {
                        if let Ok(v) = &res { d.journal.insert(call.key, v.clone()); }
                        settle(id, res.map(|v| v.to_string()), d.spent);
                        Ok(None)
                    }
                    Err(e) => Err(e),
                }
            }
            m = rx.recv() => match m {
                None => Err("the workflow script stopped unexpectedly".into()),
                Some(Msg::Phase(title)) => d.record(vec![ev(&d.id, kind::PHASE, json!({ "title": title }))]).await.map(|()| None),
                Some(Msg::Log(_)) if replay && skip > 0 => {
                    skip -= 1;
                    Ok(None)
                }
                Some(Msg::Log(text)) => match d.log(text) {
                    Some(e) => d.record(vec![e]).await.map(|()| None),
                    None => Ok(None),
                },
                Some(Msg::Done(Ok(v))) => {
                    d.stop(&mut tokens, &mut flight, &mut effects).await;
                    if v.len() > MAX_VALUE {
                        Err(format!("the workflow result is {} bytes, over the 1 MB limit", v.len()))
                    } else {
                        match serde_json::from_str::<Value>(&v) {
                            Ok(v) => d.record(vec![ev(&d.id, kind::COMPLETED, json!({ "result": v }))]).await.map(|()| Some(End::Completed(v))),
                            Err(e) => Err(format!("the workflow result is not JSON: {e}")),
                        }
                    }
                }
                Some(Msg::Done(Err(e))) => {
                    d.stop(&mut tokens, &mut flight, &mut effects).await;
                    d.record(vec![ev(&d.id, kind::FAILED, json!({ "error": e }))]).await.map(|()| Some(End::Failed(e)))
                }
                Some(Msg::Endurance { id, operation, args }) => {
                    effect_index += 1;
                    let c = effect_call(&d.id, operation, &args, &mut effect_seen);
                    match c {
                        Err(e) => { settle(id, Err(e), d.spent); Ok(None) }
                        Ok(_) if effect_index > 1000 => {
                            settle(id, Err("Workflow Endurance call cap reached (1000)".into()), d.spent);
                            Ok(None)
                        }
                        Ok(c) => {
                            if let Some(v) = d.journal.get(&c.key) {
                                settle(id, Ok(v.to_string()), d.spent);
                                Ok(None)
                            } else if paused {
                                Ok(None)
                            } else {
                                replay = false;
                                match d.record(vec![ev(&d.id, kind::EFFECT_STARTED, json!({
                                    "key": c.key, "operation": c.operation, "args": c.args,
                                }))]).await {
                                    Err(e) => Err(e),
                                    Ok(()) => {
                                        let t = CancellationToken::new();
                                        effects.tokens.insert(id, (t.clone(), c.key.clone()));
                                        let fut = runner.endurance(c.clone(), t);
                                        effects.flight.push(async move { (id, c, fut.await) }.boxed());
                                        Ok(None)
                                    }
                                }
                            }
                        }
                    }
                }
                Some(Msg::Call { id, prompt, opts }) => {
                    index += 1;
                    match call(&d.id, index, prompt, &opts, &mut seen) {
                        Err(e) => settle(id, Err(e), d.spent),
                        Ok(_) if index > MAX_AGENTS => settle(id, Err(format!("Workflow agent() call cap reached ({MAX_AGENTS}).")), d.spent),
                        Ok(c) => match d.journal.get(&c.key) {
                            Some(v) => settle(id, Ok(v.to_string()), d.spent),
                            None => {
                                if let Some(error) = failed.get(&c.key) {
                                    settle(id, Err(error.clone()), d.spent);
                                } else {
                                    replay = false;
                                    queue.push_back((id, c));
                                }
                            }
                        },
                    }
                    Ok(None)
                }
            },
        };
        match step {
            Ok(Some(end)) => return end,
            Err(e) => {
                d.stop(&mut tokens, &mut flight, &mut effects).await;
                return d.fail(e).await;
            }
            Ok(None) => {}
        }
        while !paused && flight.len() < start.parallel.max(1) {
            let Some((id, c)) = queue.pop_front() else {
                break;
            };
            if let Err(e) = d.begin(&c).await {
                d.stop(&mut tokens, &mut flight, &mut effects).await;
                return d.fail(e).await;
            }
            let t = CancellationToken::new();
            tokens.insert(id, (t.clone(), c.key.clone()));
            flight.push(dispatch(runner, id, c.clone(), 0, Usage::default(), c, t));
        }
        if paused && flight.is_empty() && effects.flight.is_empty() {
            let reason = "Paused".to_owned();
            return match d
                .record(vec![ev(&d.id, kind::PAUSED, json!({ "reason": reason }))])
                .await
            {
                Ok(()) => End::Paused(reason),
                Err(e) => End::Failed(e),
            };
        }
    }
}

struct Driver<'a> {
    runner: &'a dyn Runner,
    id: String,
    journal: HashMap<String, Value>,
    attempts: HashMap<String, u32>,
    /// Input plus output tokens of every finished or failed call.
    spent: f64,
    logs: usize,
    log_bytes: usize,
}

impl Driver<'_> {
    async fn record(&self, evs: Vec<NewEvent>) -> Result<(), String> {
        self.runner.record(evs).await
    }

    async fn finished(
        &mut self,
        c: &AgentCall,
        out: &AgentOut,
        used: Usage,
        v: &Value,
    ) -> Result<(), String> {
        let mut data = json!({
            "key": c.key, "value": v, "task_id": out.task_id,
            "session_id": out.session_id, "usage": used,
        });
        if c.schema.is_some() {
            data["text"] = Value::String(out.text.clone());
        }
        self.record(vec![ev(&self.id, kind::STEP_FINISHED, data)])
            .await?;
        self.spent += tokens(used);
        self.journal.insert(c.key.clone(), v.clone());
        Ok(())
    }

    /// Records the next attempt of `c` as started.
    async fn begin(&mut self, c: &AgentCall) -> Result<(), String> {
        let attempt = self.attempts.entry(c.key.clone()).or_insert(0);
        *attempt += 1;
        let started = ev(
            &self.id,
            kind::STEP_STARTED,
            json!({
                "key": c.key, "index": c.index, "label": c.label, "phase": c.phase,
                "prompt": c.prompt, "agent": c.subagent_type, "model": c.model,
                "isolation": c.isolation, "attempt": *attempt,
            }),
        );
        self.record(vec![started]).await
    }

    async fn skipped(&mut self, c: &AgentCall, used: Usage) -> Result<(), String> {
        self.record(vec![ev(
            &self.id,
            kind::STEP_FINISHED,
            json!({ "key": c.key, "value": Value::Null, "skipped": true, "usage": used }),
        )])
        .await?;
        self.spent += tokens(used);
        self.journal.insert(c.key.clone(), Value::Null);
        Ok(())
    }

    async fn cancelled(&mut self, key: &str, used: Usage) -> Result<(), String> {
        self.record(vec![ev(
            &self.id,
            kind::STEP_CANCELLED,
            json!({ "key": key, "usage": used }),
        )])
        .await?;
        self.spent += tokens(used);
        Ok(())
    }

    async fn failed(&mut self, key: &str, err: &str, used: Usage) -> Result<(), String> {
        self.record(vec![ev(
            &self.id,
            kind::STEP_FAILED,
            json!({ "key": key, "error": err, "usage": used }),
        )])
        .await?;
        self.spent += tokens(used);
        Ok(())
    }

    /// The event for one `log()`, until the run holds `MAX_LOGS` entries or `MAX_LOG_BYTES`; then one last entry
    /// says the rest were dropped.
    fn log(&mut self, text: String) -> Option<NewEvent> {
        if self.logs > MAX_LOGS {
            return None;
        }
        if self.logs == MAX_LOGS || self.log_bytes + text.len() > MAX_LOG_BYTES {
            self.logs = MAX_LOGS + 1;
            return Some(ev(
                &self.id,
                kind::LOG,
                json!({ "text": format!("logs truncated: a run keeps at most {MAX_LOGS} entries and 1 MB of log text"), "truncated": true }),
            ));
        }
        self.logs += 1;
        self.log_bytes += text.len();
        Some(ev(&self.id, kind::LOG, json!({ "text": text })))
    }

    /// Cancels every in-flight call and waits for each to wind down, so its subagent stops before the run ends.
    async fn stop(
        &self,
        tokens: &mut HashMap<u32, (CancellationToken, String)>,
        flight: &mut FuturesUnordered<Flight<'_>>,
        effects: &mut Effects<'_>,
    ) {
        let cancelled = effects
            .tokens
            .drain()
            .map(|(_, (t, key))| {
                t.cancel();
                ev(&self.id, kind::EFFECT_CANCELLED, json!({ "key": key }))
            })
            .collect::<Vec<_>>();
        let evs = tokens
            .drain()
            .map(|(_, (t, key))| {
                t.cancel();
                ev(&self.id, kind::STEP_CANCELLED, json!({ "key": key }))
            })
            .collect::<Vec<_>>();
        while effects.flight.next().await.is_some() {}
        if !cancelled.is_empty() {
            let _ = self.record(cancelled).await;
        }
        while flight.next().await.is_some() {}
        if !evs.is_empty() {
            let _ = self.record(evs).await;
        }
    }

    async fn fail(&self, e: String) -> End {
        let _ = self
            .record(vec![ev(&self.id, kind::FAILED, json!({ "error": e }))])
            .await;
        End::Failed(e)
    }
}

fn add(a: Usage, b: Usage) -> Usage {
    Usage {
        input: a.input + b.input,
        output: a.output + b.output,
        cost: a.cost + b.cost,
    }
}

#[expect(clippy::cast_precision_loss, reason = "token counts fit in f64")]
fn tokens(u: Usage) -> f64 {
    (u.input + u.output) as f64
}

fn dispatch<'a>(
    runner: &'a dyn Runner,
    id: u32,
    call: AgentCall,
    n: u32,
    used: Usage,
    send: AgentCall,
    t: CancellationToken,
) -> Flight<'a> {
    let fut = runner.agent(send, t);
    async move { (id, call, n, used, fut.await) }.boxed()
}

fn call(
    run: &str,
    index: u32,
    prompt: String,
    opts: &str,
    seen: &mut HashMap<String, u32>,
) -> Result<AgentCall, String> {
    let o: Map<String, Value> =
        serde_json::from_str(opts).map_err(|e| format!("agent() options are not JSON: {e}"))?;
    for k in ["model", "effort"] {
        if o.get(k).is_some_and(|v| !v.is_string() && !v.is_null()) {
            return Err(format!("agent() option `{k}` must be a string"));
        }
    }
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
    let cache: Map<String, Value> = CACHE_KEYS
        .iter()
        .filter_map(|&k| o.get(k).map(|v| (k.to_owned(), v.clone())))
        .collect();
    let mut h = Sha256::new();
    h.update(prompt.as_bytes());
    h.update([0]);
    h.update(canonical(&Value::Object(cache)).to_string().as_bytes());
    let base: String = h
        .finalize()
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect();
    let n = seen.entry(base.clone()).or_insert(0);
    let key = format!("{base}:{n}");
    *n += 1;
    Ok(AgentCall {
        run_id: run.to_owned(),
        key,
        index,
        label: s("label").unwrap_or_default(),
        phase: s("phase"),
        subagent_type: s("subagent_type").or_else(|| s("agentType")),
        model: s("model"),
        effort: s("effort"),
        isolation: s("isolation"),
        schema: o.get("schema").cloned(),
        prompt,
    })
}

/// Object keys sorted at every level, so equal options hash equally whatever their insertion order.
fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .filter_map(|k| m.get(k).map(|x| (k.clone(), canonical(x))))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        x => x.clone(),
    }
}

fn answer(c: &AgentCall, out: &AgentOut) -> Result<Value, String> {
    let Some(s) = &c.schema else {
        return Ok(Value::String(match &out.worktree {
            Some(w) => format!("{}\n\n{}", out.text, w.note()),
            None => out.text.clone(),
        }));
    };
    let mut v = schema::reply(out.json.as_ref(), &out.text)?;
    schema::validate(s, &v)?;
    if let (Some(w), Value::Object(m)) = (&out.worktree, &mut v) {
        m.insert("worktree".into(), w.json());
    }
    Ok(v)
}

/// The runner shows the schema itself, so the retry only says what went wrong.
fn correction(c: &AgentCall, err: &str) -> String {
    format!(
        "{}\n\nYour previous reply did not match the required JSON schema ({err}).",
        c.prompt
    )
}

type EffectFlight<'a> = BoxFuture<'a, (u32, EnduranceCall, Result<Value, String>)>;

#[derive(Default)]
struct Effects<'a> {
    flight: FuturesUnordered<EffectFlight<'a>>,
    tokens: HashMap<u32, (CancellationToken, String)>,
}

fn effect_call(
    run: &str,
    operation: String,
    args: &str,
    seen: &mut HashMap<String, u32>,
) -> Result<EnduranceCall, String> {
    if args.len() > 262_144 {
        return Err("Endurance input exceeds 256 KiB".into());
    }
    let args: Value =
        serde_json::from_str(args).map_err(|e| format!("Endurance args are not JSON: {e}"))?;
    endurance_command(&operation, &args)?;
    let base = crate::digest(&format!("{operation}\0{}", canonical(&args)));
    let n = seen.entry(base.clone()).or_insert(0);
    let key = format!("endurance:{base}:{n}");
    *n += 1;
    Ok(EnduranceCall {
        run_id: run.to_owned(),
        key,
        operation,
        args,
    })
}
