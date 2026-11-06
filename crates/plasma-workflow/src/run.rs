use std::collections::{HashMap, VecDeque};

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use plasma_store::{Event, NewEvent};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::js::{self, Msg, Settle};
use crate::{AgentCall, AgentOut, Def, RESTARTED, Runner, Status, ev, fold, kind, schema};

const MAX_AGENTS: u32 = 1000;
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
#[derive(Debug, Clone, Default)]
pub struct Control {
    pub pause: CancellationToken,
    pub cancel: CancellationToken,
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

type Flight<'a> = BoxFuture<'a, (u32, AgentCall, u32, Result<AgentOut, String>)>;

/// Runs (or resumes, or retries) a workflow. `history` is the run's events so far: finished `agent()` calls replay
/// from it, failed and interrupted ones run again. Every state change is written through `runner.record`.
pub async fn run(runner: &dyn Runner, start: Start, history: &[Event], ctl: Control) -> End {
    let mut d = Driver {
        runner,
        id: start.run_id.clone(),
        journal: HashMap::new(),
        attempts: HashMap::new(),
    };
    let mut spent = 0.0;
    for e in history
        .iter()
        .filter(|e| e.kind == kind::STEP_STARTED || e.kind == kind::STEP_FINISHED)
    {
        let key = e
            .data
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if e.kind == kind::STEP_STARTED {
            *d.attempts.entry(key).or_insert(0) += 1;
            continue;
        }
        let out = |k: &str| {
            e.data
                .pointer(&format!("/usage/{k}"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        };
        spent += out("output");
        d.journal
            .insert(key, e.data.get("value").cloned().unwrap_or(Value::Null));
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
        spent,
        tx,
        srx,
    ) {
        return d.fail(format!("cannot start the script thread: {e}")).await;
    }
    let mut flight: FuturesUnordered<Flight<'_>> = FuturesUnordered::new();
    let mut tokens: HashMap<u32, (CancellationToken, String)> = HashMap::new();
    let mut queue: VecDeque<(u32, AgentCall)> = VecDeque::new();
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut index = 0u32;
    let mut paused = false;
    let settle = |id: u32, res: Result<String, String>| {
        let _ = stx.send(Settle { id, res });
    };
    loop {
        let step: Result<Option<End>, String> = tokio::select! {
            biased;
            () = ctl.cancel.cancelled() => {
                d.stop(&mut tokens).await;
                d.record(vec![ev(&d.id, kind::CANCELLED, json!({}))]).await.map(|()| Some(End::Cancelled))
            }
            () = ctl.pause.cancelled(), if !paused => {
                paused = true;
                Ok(None)
            }
            Some((id, call, n, res)) = flight.next(), if !flight.is_empty() => {
                tokens.remove(&id);
                match res {
                    Ok(out) => match answer(&call, &out) {
                        Ok(v) => d.finished(&call, &out, &v).await.map(|()| {
                            settle(id, Ok(v.to_string()));
                            None
                        }),
                        Err(e) if n < CORRECTIONS => {
                            let mut again = call.clone();
                            again.prompt = correction(&call, &e);
                            let t = CancellationToken::new();
                            tokens.insert(id, (t.clone(), call.key.clone()));
                            flight.push(dispatch(runner, id, call, n + 1, again, t));
                            Ok(None)
                        }
                        Err(e) => {
                            let e = format!("the reply does not match the schema: {e}");
                            d.failed(&call.key, &e).await.map(|()| {
                                settle(id, Err(e));
                                None
                            })
                        }
                    },
                    Err(e) => d.failed(&call.key, &e).await.map(|()| {
                        settle(id, Err(e));
                        None
                    }),
                }
            }
            m = rx.recv() => match m {
                None => Err("the workflow script stopped unexpectedly".into()),
                Some(Msg::Phase(title)) => d.record(vec![ev(&d.id, kind::PHASE, json!({ "title": title }))]).await.map(|()| None),
                Some(Msg::Log(text)) => d.record(vec![ev(&d.id, kind::LOG, json!({ "text": text }))]).await.map(|()| None),
                Some(Msg::Done(Ok(v))) => {
                    d.stop(&mut tokens).await;
                    let v: Value = serde_json::from_str(&v).unwrap_or(Value::Null);
                    d.record(vec![ev(&d.id, kind::COMPLETED, json!({ "result": v }))]).await.map(|()| Some(End::Completed(v)))
                }
                Some(Msg::Done(Err(e))) => {
                    d.stop(&mut tokens).await;
                    d.record(vec![ev(&d.id, kind::FAILED, json!({ "error": e }))]).await.map(|()| Some(End::Failed(e)))
                }
                Some(Msg::Call { id, prompt, opts }) => {
                    index += 1;
                    match call(&d.id, index, prompt, &opts, &mut seen) {
                        Err(e) => settle(id, Err(e)),
                        Ok(_) if index > MAX_AGENTS => settle(id, Err(format!("Workflow agent() call cap reached ({MAX_AGENTS})."))),
                        Ok(c) => match d.journal.get(&c.key) {
                            Some(v) => settle(id, Ok(v.to_string())),
                            None => queue.push_back((id, c)),
                        },
                    }
                    Ok(None)
                }
            },
        };
        match step {
            Ok(Some(end)) => return end,
            Err(e) => {
                d.stop(&mut tokens).await;
                return d.fail(e).await;
            }
            Ok(None) => {}
        }
        while !paused && flight.len() < start.parallel.max(1) {
            let Some((id, c)) = queue.pop_front() else {
                break;
            };
            let attempt = d.attempts.entry(c.key.clone()).or_insert(0);
            *attempt += 1;
            let started = ev(
                &d.id,
                kind::STEP_STARTED,
                json!({
                    "key": c.key, "index": c.index, "label": c.label, "phase": c.phase,
                    "prompt": c.prompt, "agent": c.subagent_type, "model": c.model,
                    "isolation": c.isolation, "attempt": *attempt,
                }),
            );
            if let Err(e) = d.record(vec![started]).await {
                d.stop(&mut tokens).await;
                return d.fail(e).await;
            }
            let t = CancellationToken::new();
            tokens.insert(id, (t.clone(), c.key.clone()));
            flight.push(dispatch(runner, id, c.clone(), 0, c, t));
        }
        if paused && flight.is_empty() {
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
}

impl Driver<'_> {
    async fn record(&self, evs: Vec<NewEvent>) -> Result<(), String> {
        self.runner.record(evs).await
    }

    async fn finished(&mut self, c: &AgentCall, out: &AgentOut, v: &Value) -> Result<(), String> {
        self.record(vec![ev(
            &self.id,
            kind::STEP_FINISHED,
            json!({
                "key": c.key, "value": v, "text": out.text, "task_id": out.task_id,
                "session_id": out.session_id, "usage": out.usage,
            }),
        )])
        .await?;
        self.journal.insert(c.key.clone(), v.clone());
        Ok(())
    }

    async fn failed(&self, key: &str, err: &str) -> Result<(), String> {
        self.record(vec![ev(
            &self.id,
            kind::STEP_FAILED,
            json!({ "key": key, "error": err }),
        )])
        .await
    }

    async fn stop(&self, tokens: &mut HashMap<u32, (CancellationToken, String)>) {
        let evs = tokens
            .drain()
            .map(|(_, (t, key))| {
                t.cancel();
                ev(&self.id, kind::STEP_CANCELLED, json!({ "key": key }))
            })
            .collect::<Vec<_>>();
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

fn dispatch<'a>(
    runner: &'a dyn Runner,
    id: u32,
    call: AgentCall,
    n: u32,
    send: AgentCall,
    t: CancellationToken,
) -> Flight<'a> {
    let fut = runner.agent(send, t);
    async move { (id, call, n, fut.await) }.boxed()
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
        return Ok(Value::String(out.text.clone()));
    };
    let v = schema::reply(out.json.as_ref(), &out.text)?;
    schema::validate(s, &v)?;
    Ok(v)
}

fn correction(c: &AgentCall, err: &str) -> String {
    let schema = c.schema.as_ref().map(Value::to_string).unwrap_or_default();
    format!(
        "{}\n\nYour previous reply did not match the required JSON schema ({err}). Reply with only a JSON object matching this schema:\n{schema}",
        c.prompt
    )
}
