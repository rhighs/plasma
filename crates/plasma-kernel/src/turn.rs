use futures_util::StreamExt;
use plasma_provider::{Delta, Finish, ModelRequest, Usage};
use plasma_store::NewEvent;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{Job, Kernel, Resolved, Result, ToolCall, ToolOutput, ev, history, id, kind};

/// One task per busy session: runs queued jobs in order and exits when the
/// queue is empty or the session is deleted.
pub(crate) async fn drive(k: Kernel, sid: String) {
    loop {
        let (job, cancel) = {
            let mut runs = k.runs();
            let Some(run) = runs.get_mut(&sid) else {
                return;
            };
            let Some(job) = run.queue.pop_front() else {
                run.task = None;
                return;
            };
            let cancel = CancellationToken::new();
            run.cancel = Some(cancel.clone());
            (job, cancel)
        };
        if let Err(e) = k.turn(&sid, job, &cancel).await {
            k.emit(&sid, "error.occurred", json!({ "error": e.to_string() }));
        }
    }
}

#[derive(Default)]
struct Acc {
    text: String,
    reasoning: String,
    signature: String,
    calls: Vec<Call>,
    usage: Usage,
}

struct Call {
    id: String,
    name: String,
    args: String,
}

enum End {
    Done(Finish),
    Failed(plasma_provider::Error),
    Cancelled,
}

impl Kernel {
    async fn turn(&self, sid: &str, job: Job, cancel: &CancellationToken) -> Result<()> {
        let turn_id = id("turn");
        let mut evs = Vec::new();
        if let Some(text) = &job.text {
            let mid = id("msg");
            evs.push(ev(
                sid,
                kind::MESSAGE_CREATED,
                json!({ "id": mid, "role": "user", "request_id": job.request_id }),
            ));
            evs.push(part(sid, &mid, "text", "text", json!({ "text": text })));
        }
        evs.push(ev(
            sid,
            kind::TURN_STARTED,
            json!({ "turn_id": turn_id, "request_id": job.request_id }),
        ));
        evs.push(ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "status": "running", "claim": { "epoch": self.inner.epoch, "turn_id": turn_id } }),
        ));
        self.append(evs).await?;
        self.emit(sid, "run.started", json!({ "turn_id": turn_id }));
        let reason = self.steps(sid, &turn_id, cancel).await?;
        if let Some(run) = self.runs().get_mut(sid) {
            run.cancel = None;
        }
        let mut done = json!({ "turn_id": turn_id, "reason": reason });
        if reason == "interrupted" {
            done["by"] = json!("user");
            done["retryable"] = json!(true);
        }
        self.append(vec![
            ev(sid, kind::TURN_FINISHED, done),
            ev(sid, kind::SESSION_UPDATED, json!({ "status": "idle" })),
        ])
        .await?;
        self.emit(
            sid,
            "run.finished",
            json!({ "turn_id": turn_id, "reason": reason }),
        );
        Ok(())
    }

    async fn steps(
        &self,
        sid: &str,
        turn_id: &str,
        cancel: &CancellationToken,
    ) -> Result<&'static str> {
        let tools = self.inner.tools.list();
        for step in 1..=self.inner.cfg.max_steps {
            let s = self.session(sid)?;
            let m = match self.model_for(&s) {
                Ok(m) => m,
                Err(e) => {
                    self.fail(sid, turn_id, step, &e.to_string()).await?;
                    return Ok("failed");
                }
            };
            let req = ModelRequest {
                model: m.id.clone(),
                system: self.inner.cfg.system.clone(),
                messages: history::request(&self.read().messages(sid)?.val),
                tools: tools.clone(),
                max_tokens: None,
                effort: None,
            };
            let mid = id("msg");
            self.append(vec![
                ev(
                    sid,
                    kind::STEP_STARTED,
                    json!({ "turn_id": turn_id, "step": step, "message_id": mid, "model": m.full }),
                ),
                ev(
                    sid,
                    kind::MESSAGE_CREATED,
                    json!({ "id": mid, "role": "assistant", "turn_id": turn_id, "step": step, "model": m.full }),
                ),
            ])
            .await?;
            self.emit(
                sid,
                "model.requested",
                json!({ "turn_id": turn_id, "step": step, "model": m.full }),
            );
            let (acc, end) = self.call(sid, &mid, &m, &req, cancel).await;
            let calls: Vec<(&Call, Value)> =
                acc.calls.iter().map(|c| (c, input(&c.args))).collect();
            let mut parts = Vec::new();
            if !acc.reasoning.is_empty() {
                parts.push(part(
                    sid,
                    &mid,
                    "reasoning",
                    "reasoning",
                    json!({ "text": acc.reasoning, "signature": acc.signature }),
                ));
            }
            if !acc.text.is_empty() {
                parts.push(part(sid, &mid, "text", "text", json!({ "text": acc.text })));
            }
            parts.extend(
                calls
                    .iter()
                    .map(|(c, input)| tool_part(sid, &mid, c, input, "pending", None)),
            );
            if !parts.is_empty() {
                self.append(parts).await?;
            }
            let finish = match end {
                End::Cancelled => return Ok("interrupted"),
                End::Failed(e) => {
                    self.fail(sid, turn_id, step, &e.to_string()).await?;
                    return Ok("failed");
                }
                End::Done(f) => f,
            };
            let dir = s.directory;
            for (c, input) in &calls {
                self.emit(
                    sid,
                    "tool.requested",
                    json!({ "call_id": c.id, "name": c.name }),
                );
                let out = match input {
                    input if !input.is_object() => ToolOutput {
                        output: format!("invalid tool arguments: {input}"),
                        is_error: true,
                    },
                    input => {
                        let call = self.inner.tools.call(ToolCall {
                            session_id: sid.to_owned(),
                            directory: dir.clone(),
                            call_id: c.id.clone(),
                            name: c.name.clone(),
                            input: input.clone(),
                        });
                        let out = tokio::select! {
                            biased;
                            () = cancel.cancelled() => None,
                            out = call => Some(out),
                        };
                        let Some(out) = out else {
                            self.append(vec![tool_part(
                                sid,
                                &mid,
                                c,
                                input,
                                "error",
                                Some("interrupted"),
                            )])
                            .await?;
                            return Ok("interrupted");
                        };
                        out
                    }
                };
                let status = if out.is_error { "error" } else { "completed" };
                self.append(vec![tool_part(
                    sid,
                    &mid,
                    c,
                    input,
                    status,
                    Some(&out.output),
                )])
                .await?;
                self.emit(
                    sid,
                    "tool.finished",
                    json!({ "call_id": c.id, "is_error": out.is_error }),
                );
            }
            let u = acc.usage;
            self.append(vec![ev(
                sid,
                kind::STEP_FINISHED,
                json!({
                    "turn_id": turn_id,
                    "step": step,
                    "message_id": mid,
                    "model": m.full,
                    "usage": {
                        "input": u.input,
                        "output": u.output,
                        "cache_read": u.cache_read,
                        "cache_write": u.cache_write,
                        "reasoning": u.reasoning,
                    },
                    "cost": m.cell.price(&m.id).map(|p| u.cost(&p)),
                    "finish": finish_str(&finish),
                }),
            )])
            .await?;
            self.emit(
                sid,
                "model.finished",
                json!({ "turn_id": turn_id, "step": step }),
            );
            if calls.is_empty() {
                return Ok(if finish == Finish::Length {
                    "length"
                } else {
                    "stop"
                });
            }
        }
        Ok("max_steps")
    }

    async fn fail(&self, sid: &str, turn_id: &str, step: u32, err: &str) -> Result<()> {
        self.append(vec![ev(
            sid,
            kind::STEP_FAILED,
            json!({ "turn_id": turn_id, "step": step, "error": err, "retryable": true }),
        )])
        .await?;
        self.emit(sid, "error.occurred", json!({ "error": err }));
        Ok(())
    }

    async fn call(
        &self,
        sid: &str,
        mid: &str,
        m: &Resolved,
        req: &ModelRequest,
        cancel: &CancellationToken,
    ) -> (Acc, End) {
        let mut acc = Acc::default();
        let open = plasma_provider::stream(
            &self.inner.http,
            &m.cell,
            m.key.as_ref(),
            req,
            self.inner.cfg.idle,
        );
        let opened = tokio::select! {
            biased;
            () = cancel.cancelled() => return (acc, End::Cancelled),
            r = open => r,
        };
        let mut s = match opened {
            Ok(s) => s,
            Err(e) => return (acc, End::Failed(e)),
        };
        let mut finish = None;
        loop {
            let d = tokio::select! {
                biased;
                () = cancel.cancelled() => return (acc, End::Cancelled),
                d = s.next() => d,
            };
            let d = match d {
                None => {
                    let end =
                        finish.map_or(End::Failed(plasma_provider::Error::Truncated), End::Done);
                    return (acc, end);
                }
                Some(Err(e)) => return (acc, End::Failed(e)),
                Some(Ok(d)) => d,
            };
            match d {
                Delta::Text(t) => {
                    self.live(
                        sid,
                        kind::PART_DELTA,
                        json!({ "message_id": mid, "part_id": "text", "delta": t }),
                    );
                    acc.text.push_str(&t);
                }
                Delta::Reasoning(t) => {
                    self.live(
                        sid,
                        kind::PART_DELTA,
                        json!({ "message_id": mid, "part_id": "reasoning", "delta": t }),
                    );
                    acc.reasoning.push_str(&t);
                }
                Delta::Signature(t) => acc.signature.push_str(&t),
                Delta::ToolStart { id, name, .. } => acc.calls.push(Call {
                    id,
                    name,
                    args: String::new(),
                }),
                Delta::ToolArgs { idx, fragment } => {
                    if let Some(c) = usize::try_from(idx).ok().and_then(|i| acc.calls.get_mut(i)) {
                        c.args.push_str(&fragment);
                    }
                }
                Delta::ToolEnd { .. } => {}
                Delta::Usage(u) => acc.usage = u,
                Delta::Finish(f) => finish = Some(f),
            }
        }
    }
}

/// Arguments that are not a JSON object fail the call instead of running it.
fn input(args: &str) -> Value {
    if args.trim().is_empty() {
        return json!({});
    }
    serde_json::from_str(args).unwrap_or_else(|_| Value::String(args.to_owned()))
}

fn finish_str(f: &Finish) -> &str {
    match f {
        Finish::Stop => "stop",
        Finish::Length => "length",
        Finish::ToolUse => "tool_use",
        Finish::Other(s) => s,
    }
}

fn part(sid: &str, mid: &str, pid: &str, k: &str, data: Value) -> NewEvent {
    ev(
        sid,
        kind::MESSAGE_PART_UPDATED,
        json!({ "message_id": mid, "id": pid, "kind": k, "data": data }),
    )
}

fn tool_part(
    sid: &str,
    mid: &str,
    c: &Call,
    input: &Value,
    status: &str,
    output: Option<&str>,
) -> NewEvent {
    part(
        sid,
        mid,
        &format!("tool:{}", c.id),
        "tool",
        json!({ "call_id": c.id, "name": c.name, "input": input, "status": status, "output": output }),
    )
}
