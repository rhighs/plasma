use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use futures_util::StreamExt;
use plasma_provider::{Delta, Finish, ModelRequest, Tool, Usage};
use plasma_store::NewEvent;
use plasma_tools::{Change, Chunk, Ctx, Output, Reply, Request, Stream};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::{Job, Kernel, Pending, Resolved, Result, ev, history, id, kind};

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
        let tools: Vec<Tool> = plasma_tools::all()
            .into_iter()
            .map(|t| Tool {
                name: t.name.to_owned(),
                description: t.description.to_owned(),
                schema: t.schema,
            })
            .collect();
        for step in 1..=self.inner.cfg.max_steps {
            let s = self.session(sid)?;
            let m = match self.model_for(&s).await {
                Ok(m) => m,
                Err(e) => {
                    self.fail(sid, turn_id, step, None, &e.to_string()).await?;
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
                End::Cancelled => {
                    self.aborted(sid, turn_id, step, &mid).await?;
                    return Ok("interrupted");
                }
                End::Failed(e) => {
                    self.fail(sid, turn_id, step, Some(&mid), &e.to_string())
                        .await?;
                    return Ok("failed");
                }
                End::Done(f) => f,
            };
            let root = PathBuf::from(&s.directory);
            for (c, input) in &calls {
                self.emit(
                    sid,
                    "tool.requested",
                    json!({ "call_id": c.id, "name": c.name }),
                );
                let res = if input.is_object() {
                    self.run_tool(sid, &mid, &root, c, input.clone(), cancel)
                        .await
                } else {
                    Err(plasma_tools::Error::Args(format!(
                        "expected a JSON object, got {input}"
                    )))
                };
                self.close_asks(sid, &c.id).await?;
                if cancel.is_cancelled() {
                    self.append(vec![tool_part(
                        sid,
                        &mid,
                        c,
                        input,
                        "error",
                        Some("interrupted"),
                    )])
                    .await?;
                    self.aborted(sid, turn_id, step, &mid).await?;
                    return Ok("interrupted");
                }
                let mut done = match &res {
                    Ok(o) => tool_part(sid, &mid, c, input, "completed", Some(&o.text)),
                    Err(e) => tool_part(sid, &mid, c, input, "error", Some(&e.to_string())),
                };
                if let Ok(o) = &res {
                    done.data["data"]["exit"] = json!(o.exit);
                    done.data["data"]["patch"] = json!(o.change.as_ref().map(Change::patch));
                }
                self.append(vec![done]).await?;
                self.emit(
                    sid,
                    "tool.finished",
                    json!({ "call_id": c.id, "is_error": res.is_err() }),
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

    /// Runs one call with the kernel as the tools' `ask`, streaming shell
    /// output as live deltas. Cancellation reaches the tool through `ctx`.
    async fn run_tool(
        &self,
        sid: &str,
        mid: &str,
        root: &Path,
        c: &Call,
        input: Value,
        cancel: &CancellationToken,
    ) -> std::result::Result<Output, plasma_tools::Error> {
        let (tx, mut rx) = mpsc::channel(64);
        let k = self.clone();
        let owner = (sid.to_owned(), c.id.clone());
        let ctx = Ctx {
            root: root.to_owned(),
            cwd: root.to_owned(),
            rules: self.inner.cfg.rules.clone(),
            cancel: cancel.clone(),
            ask: Arc::new(move |req| -> Pin<Box<dyn Future<Output = Reply> + Send>> {
                Box::pin(k.clone().ask(owner.0.clone(), owner.1.clone(), req))
            }),
            out: Some(tx),
        };
        let part_id = format!("tool:{}", c.id);
        let delta = |ch: Chunk| {
            let stream = if ch.stream == Stream::Stderr {
                "stderr"
            } else {
                "stdout"
            };
            self.live(
                sid,
                kind::PART_DELTA,
                json!({ "message_id": mid, "part_id": part_id, "stream": stream, "delta": ch.data }),
            );
        };
        let run = plasma_tools::run(&c.name, input, &ctx);
        tokio::pin!(run);
        let res = loop {
            tokio::select! {
                res = &mut run => break res,
                Some(ch) = rx.recv() => delta(ch),
            }
        };
        while let Ok(ch) = rx.try_recv() {
            delta(ch);
        }
        res
    }

    /// Each permission or question becomes a durable request that stays open
    /// until `reply` answers it or its call ends.
    async fn ask(self, sid: String, call_id: String, req: Request) -> Reply {
        let rid = id("req");
        let (tx, rx) = oneshot::channel();
        self.asks().insert(
            rid.clone(),
            Pending {
                sid: sid.clone(),
                call_id: call_id.clone(),
                tx,
            },
        );
        let (event, mut data) = match &req {
            Request::Permission {
                tool,
                subject,
                outside,
            } => (
                "permission",
                json!({ "type": "permission", "tool": tool, "subject": subject, "outside": outside }),
            ),
            Request::Question(q) => (
                "interaction",
                json!({ "type": "question", "questions": q.get("questions") }),
            ),
        };
        data["request_id"] = json!(rid);
        data["call_id"] = json!(call_id);
        if self
            .append(vec![ev(&sid, kind::REQUEST_OPENED, data)])
            .await
            .is_err()
        {
            self.asks().remove(&rid);
            return Reply::Cancel;
        }
        let requested = if event == "permission" {
            "permission.requested"
        } else {
            "interaction.requested"
        };
        self.emit(&sid, requested, json!({ "request_id": rid }));
        let reply = rx.await.unwrap_or(Reply::Cancel);
        let _ = self
            .append(vec![ev(
                &sid,
                kind::REQUEST_RESOLVED,
                json!({ "request_id": rid, "reply": reply_json(&reply) }),
            )])
            .await;
        let resolved = if event == "permission" {
            "permission.resolved"
        } else {
            "interaction.resolved"
        };
        self.emit(&sid, resolved, json!({ "request_id": rid }));
        reply
    }

    /// Requests a cancelled tool left open are resolved as cancelled.
    async fn close_asks(&self, sid: &str, call_id: &str) -> Result<()> {
        let ids: Vec<String> = {
            let mut asks = self.asks();
            let ids: Vec<String> = asks
                .iter()
                .filter(|(_, p)| p.sid == sid && p.call_id == call_id)
                .map(|(k, _)| k.clone())
                .collect();
            for i in &ids {
                asks.remove(i);
            }
            ids
        };
        if ids.is_empty() {
            return Ok(());
        }
        self.append(
            ids.iter()
                .map(|i| {
                    ev(
                        sid,
                        kind::REQUEST_RESOLVED,
                        json!({ "request_id": i, "reply": reply_json(&Reply::Cancel) }),
                    )
                })
                .collect(),
        )
        .await?;
        Ok(())
    }

    async fn fail(
        &self,
        sid: &str,
        turn_id: &str,
        step: u32,
        mid: Option<&str>,
        err: &str,
    ) -> Result<()> {
        self.append(vec![ev(
            sid,
            kind::STEP_FAILED,
            json!({ "turn_id": turn_id, "step": step, "message_id": mid, "error": err, "retryable": true }),
        )])
        .await?;
        self.emit(sid, "error.occurred", json!({ "error": err }));
        Ok(())
    }

    /// The step an interrupt cut short ends as failed, so it never stays open.
    async fn aborted(&self, sid: &str, turn_id: &str, step: u32, mid: &str) -> Result<()> {
        self.append(vec![ev(
            sid,
            kind::STEP_FAILED,
            json!({ "turn_id": turn_id, "step": step, "message_id": mid, "error": "Step interrupted", "aborted": true, "retryable": true }),
        )])
        .await?;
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

fn reply_json(r: &Reply) -> Value {
    match r {
        Reply::Allow => json!({ "type": "allow" }),
        Reply::Deny(m) => json!({ "type": "deny", "message": m }),
        Reply::Answer(v) => json!({ "type": "answer", "value": v }),
        Reply::Cancel => json!({ "type": "cancel" }),
    }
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
