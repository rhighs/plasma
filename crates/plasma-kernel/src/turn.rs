use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aclp::events::{
    ContentBlock, Failure, InputPayload, InputSubmittedParams, Interaction,
    InteractionRequestedParams, InteractionResolvedParams, ModelCompletion, ModelFinishedParams,
    ModelOutput, ModelRequestedParams, ObservedToolCall, Operation, PermissionOption,
    PermissionOptionDecision, PermissionOptionScope, PermissionRequestedParams,
    PermissionResolvedDecision, PermissionResolvedParams, ProposedToolCall, RunCompletion,
    RunFinishedParams, RunStartedParams, ToolCompletion, ToolFinishedParams, ToolRequestedParams,
    ToolStartedParams,
};
use futures_util::{StreamExt, stream};
use plasma_provider::{Delta, Error as ProviderError, Finish, ModelRequest, Part, Tool, Usage};
use plasma_store::{NewEvent, Session};
use plasma_tools::{Action, Change, Chunk, Ctx, Output, Reply, Request, Rule, Rules, Stream};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::{
    AgentSpec, Error, Invocation, Job, Kernel, Lifecycle, Pending, Resolved, Result, Signal, agent,
    compact, ev, id, kind, model_ref, prompt, session_errors, session_inspect, session_resume,
    skill, skills,
};

/// Retries come from [`plasma_agent::retry_wait`]. Nothing of a failed
/// attempt is stored or run: its parts are written and its tools called only
/// after the retry loop, so a stream cut off midway is requested again whole.
use plasma_agent::RETRIES;

/// Read-only calls and foreground agents running at once within one step.
const PARALLEL: usize = 10;

/// How long a turn waits for MCP servers still connecting before its first
/// request; a server that is slower joins a later request.
const MCP_WAIT: Duration = Duration::from_secs(2);

/// Model calls that may continue a response cut off by the output limit.
const CONTINUATIONS: u32 = 3;

const CONTINUE: &str =
    "Output limit reached. Continue exactly where you stopped; do not repeat or recap.";

/// One task per busy session: runs queued jobs in order and exits when the
/// queue is empty or the session is deleted.
pub(crate) async fn drive(k: Kernel, sid: String) {
    loop {
        let (mut job, cancel) = {
            let mut runs = k.runs();
            let Some(run) = runs.get_mut(&sid) else {
                return;
            };
            let Some(job) = run.queue.pop_front() else {
                run.task = None;
                drop(runs);
                k.release(&sid);
                return;
            };
            let cancel = CancellationToken::new();
            run.cancel = Some(cancel.clone());
            run.grants.clear();
            run.model = None;
            (job, cancel)
        };
        let turn_id = if job.shell.is_none() && job.compact.is_none() {
            id("turn")
        } else {
            String::new()
        };
        let started = Instant::now();
        log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "turn.start", "turn_id": turn_id}));
        let done = job.done.take();
        let background = job
            .shell
            .as_ref()
            .is_some_and(|(_, background)| *background);
        let mut ack = Ok(());
        let cont = job
            .synthetic
            .as_ref()
            .and_then(|s| s.metadata.as_ref()?.get("goal")?.as_str())
            == Some("continue");
        let rid = job.request_id.clone();
        let mut recorded = Recorded::default();
        let mut out = match k.turn(&sid, &turn_id, job, &cancel, &mut recorded).await {
            Ok(o) => o,
            Err(e) if background => {
                ack = Err(e);
                Outcome::default()
            }
            Err(e) => {
                k.error(&sid, &FailureCause::from(&e).message);
                if !turn_id.is_empty() {
                    k.end_failed(&sid, &turn_id, rid.as_deref(), &e, &recorded)
                        .await;
                }
                Outcome {
                    reason: "failed",
                    ..Outcome::default()
                }
            }
        };
        log::info!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "turn.finish", "turn_id": turn_id, "reason": out.reason, "elapsed_ms": started.elapsed().as_millis()}));
        if let Some(run) = k.runs().get_mut(&sid) {
            run.grants.clear();
            run.model = None;
        }
        out.cont = cont;
        if !out.reason.is_empty()
            && let Err(e) = k.goal_step(&sid, &out).await
        {
            k.error(&sid, &e.to_string());
        }
        if let Some(turn_id) = out.suggest {
            k.start_suggestion(&sid, turn_id);
        }
        if let Some(d) = done {
            let _ = d.send(ack);
        }
    }
}

/// What a turn has made durable, so a failure ends only what is still open.
#[derive(Default)]
pub(crate) struct Recorded {
    started: bool,
    finished: bool,
}

/// Live signal: the end of a turn could not be written, so a waiter stops
/// waiting for a `turn.finished` that will not come.
pub(crate) const UNRECORDED: &str = "turn.unrecorded";

/// The failure an [`UNRECORDED`] signal reports to a waiter on `child`. The
/// signal belongs to the waiter's turn when it names that turn, else when it
/// names the request that started it, so a turn queued ahead of the waiter's
/// cannot end the wait.
pub(crate) fn unrecorded(
    sig: &Signal,
    child: &str,
    turn: Option<&str>,
    rid: Option<&str>,
) -> Option<String> {
    let Signal::Live {
        session_id,
        kind: UNRECORDED,
        data,
        ..
    } = sig
    else {
        return None;
    };
    let ours = match turn {
        Some(turn) => data["turn_id"] == turn,
        None => data["request_id"].as_str() == rid,
    };
    (session_id == child && ours).then(|| {
        format!(
            "the agent's turn could not be recorded: {}",
            data["error"].as_str().unwrap_or("unknown error")
        )
    })
}

/// Tries, with doubled waits from [`END_WAIT`], to write the end of a turn
/// before giving up.
const END_TRIES: u32 = 6;
const END_WAIT: Duration = Duration::from_millis(50);

/// How a model turn ended, for the goal loop. `reason` is empty for turns
/// that ran no model, such as a shell command.
#[derive(Default)]
pub(crate) struct Outcome {
    pub reason: &'static str,
    pub text: String,
    pub calls: usize,
    pub cont: bool,
    suggest: Option<String>,
    pub warm: Option<crate::warm::Warm>,
}

#[derive(serde::Serialize)]
struct FailureCause {
    r#type: &'static str,
    message: String,
    retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
}

impl From<&Error> for FailureCause {
    fn from(error: &Error) -> Self {
        let Error::Provider(error) = error else {
            return Self {
                r#type: "execution",
                message: error.to_string(),
                retryable: matches!(error, Error::Unavailable(_)),
                status: None,
            };
        };
        Self::from(error)
    }
}

impl From<&ProviderError> for FailureCause {
    fn from(error: &ProviderError) -> Self {
        let (message, status) = match error {
            ProviderError::Http { status, .. } => {
                (format!("provider returned HTTP {status}"), Some(*status))
            }
            ProviderError::Transport(_) => ("provider transport failed".into(), None),
            ProviderError::Request(_) => ("provider request is invalid".into(), None),
            ProviderError::Auth(_) => ("provider login failed".into(), None),
            ProviderError::Cell { .. } => ("invalid provider configuration".into(), None),
            ProviderError::Decode(_) => ("malformed provider stream".into(), None),
            ProviderError::Provider(_) => ("provider rejected the request".into(), None),
            ProviderError::Overloaded(_) => ("provider is overloaded".into(), None),
            ProviderError::MissingKey { .. }
            | ProviderError::Timeout(_)
            | ProviderError::Truncated => (error.to_string(), None),
        };
        Self {
            r#type: "provider",
            message,
            retryable: error.retryable(),
            status,
        }
    }
}

use plasma_agent::{Call, End, Step as Acc};

type ToolRes = std::result::Result<Output, plasma_tools::Error>;

/// The tool call a permission or question request belongs to.
struct Owner {
    sid: String,
    turn_id: String,
    call: ProposedToolCall,
    extra: Option<Value>,
}

impl Kernel {
    async fn turn(
        &self,
        sid: &str,
        turn_id: &str,
        job: Job,
        cancel: &CancellationToken,
        recorded: &mut Recorded,
    ) -> Result<Outcome> {
        self.stop_warm(sid);
        let read_only = self.cascade_child(sid)?;
        if let Some((cmd, background)) = &job.shell {
            if read_only {
                return Err(Error::Invalid(
                    "Cascade agents cannot run shell commands".into(),
                ));
            }
            return self
                .run_shell(sid, cmd, *background, cancel)
                .await
                .map(|()| Outcome::default());
        }
        if let Some(cid) = &job.compact {
            return self
                .compact_turn(sid, cid, cancel)
                .await
                .map(|()| Outcome::default());
        }
        let (mut evs, denied) = self.user_message(sid, turn_id, &job, "nextTurn").await?;
        evs.push(ev(
            sid,
            kind::TURN_STARTED,
            json!({ "turn_id": turn_id, "request_id": job.request_id }),
        ));
        if let Some(r) = denied {
            evs.push(ev(
                sid,
                kind::TURN_FINISHED,
                json!({ "turn_id": turn_id, "reason": "denied", "message": r }),
            ));
            self.append(evs).await?;
            recorded.started = true;
            recorded.finished = true;
            return Ok(Outcome {
                reason: "denied",
                ..Outcome::default()
            });
        }
        evs.push(ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "status": "running", "claim": { "epoch": self.inner.epoch, "turn_id": turn_id } }),
        ));
        self.append(evs).await?;
        recorded.started = true;
        self.emit(
            sid,
            Lifecycle::RunStarted(RunStartedParams {
                session_id: sid.to_owned(),
                run_id: Some(turn_id.to_owned()),
                agent_id: None,
                input: job.text.clone().map(|t| InputPayload {
                    content: vec![ContentBlock::Text { text: t }],
                    structured_content: None,
                }),
                resumes_run_id: None,
            }),
        );
        let mut out = Outcome::default();
        let cascade =
            job.command.is_none() && job.agent.is_none() && job.synthetic.is_none() && !read_only;
        let cascade = cascade
            .then(|| job.text.as_deref().and_then(crate::cascade::request))
            .flatten();
        let res = if let Some(input) = cascade {
            if job.files.is_empty() {
                self.cascade_turn(sid, turn_id, input, cancel).await
            } else {
                Err(Error::Invalid("Cascade accepts text requests only".into()))
            }
        } else {
            match (&job.command, &job.agent, &job.text) {
                (Some(_), _, _) | (_, Some(_), _) if read_only => Err(Error::Invalid(
                    "Cascade agents cannot invoke commands or delegate".into(),
                )),
                (Some(c), _, _) => self.invoke(sid, turn_id, c, cancel, &mut out).await,
                (None, Some(a), Some(t)) => self.mentioned_agent(sid, turn_id, a, t, cancel).await,
                _ => self.steps(sid, turn_id, cancel, &mut out).await,
            }
        };
        let (reason, err) = match res {
            Ok(r) => (r, None),
            Err(e) => ("failed", Some(e)),
        };
        if let Some(run) = self.runs().get_mut(sid) {
            run.cancel = None;
        }
        let mut done = json!({ "turn_id": turn_id, "reason": reason });
        if reason == "interrupted" {
            done["by"] = json!("user");
            done["retryable"] = json!(true);
        }
        let cause = err.as_ref().map(FailureCause::from);
        if let Some(cause) = &cause {
            done["error"] = json!(cause.message);
            done["retryable"] = json!(cause.retryable);
            done["cause"] = json!(cause);
        }
        if reason == "length" {
            done["message"] = json!(format!(
                "Stopped at the output limit after {CONTINUATIONS} continuations."
            ));
        }
        // The end is recorded even if inputs cannot settle, or the session
        // and any task waiting on it stay running.
        if let Err(e) = self.finish_inputs(sid, turn_id).await {
            self.error(sid, &e.to_string());
        }
        self.append_ending(vec![
            ev(sid, kind::TURN_FINISHED, done),
            ev(sid, kind::SESSION_UPDATED, json!({ "status": "idle" })),
        ])
        .await?;
        recorded.finished = true;
        let outcome = match reason {
            "interrupted" => RunCompletion::Interrupted {
                reason: "user".into(),
                output: None,
            },
            "failed" => RunCompletion::Failed {
                error: cause.as_ref().map(|cause| Failure {
                    message: cause.message.clone(),
                    code: cause.status.map(|status| status.to_string()),
                }),
                output: None,
            },
            _ => RunCompletion::Succeeded { output: None },
        };
        self.emit(
            sid,
            Lifecycle::RunFinished(RunFinishedParams {
                session_id: sid.to_owned(),
                run_id: Some(turn_id.to_owned()),
                agent_id: None,
                outcome,
            }),
        );
        if let Some(e) = err {
            return Err(e);
        }
        if cascade.is_none() {
            out.reason = reason;
            if reason == "stop" && !out.text.trim().is_empty() && job.synthetic.is_none() {
                out.suggest = Some(turn_id.to_owned());
            }
        }
        if let ("stop", Some(w)) = (reason, out.warm.take()) {
            self.start_warm(sid, w);
        }
        Ok(out)
    }

    /// Ends a turn that `turn` could not, so no waiter, task or session stays
    /// open on it. One that never started is recorded as started and failed,
    /// with the receipt of the prompt that never got a message. One that
    /// started already had its end retried by `turn`, and is never rewritten
    /// here as a failure. An end the store will not take is reported live, so
    /// waiters give up; a restart recovers from what the log holds.
    async fn end_failed(
        &self,
        sid: &str,
        turn_id: &str,
        rid: Option<&str>,
        e: &Error,
        recorded: &Recorded,
    ) {
        if recorded.finished {
            return;
        }
        if let Some(run) = self.runs().get_mut(sid) {
            run.cancel = None;
        }
        let cause = FailureCause::from(e);
        if recorded.started {
            log::error!("could not record the end of turn {turn_id} of session {sid}: {e}");
        } else {
            let mut evs = vec![ev(
                sid,
                kind::TURN_STARTED,
                json!({ "turn_id": turn_id, "request_id": rid }),
            )];
            evs.extend(rid.map(|rid| crate::input::failed(sid, rid, turn_id, &cause.message)));
            evs.push(ev(
                sid,
                kind::TURN_FINISHED,
                json!({ "turn_id": turn_id, "reason": "failed", "error": cause.message, "retryable": cause.retryable, "cause": cause }),
            ));
            match self.append_ending(evs).await {
                Ok(()) => return,
                Err(err) => {
                    log::error!(
                        "could not record the end of turn {turn_id} of session {sid}: {err}"
                    );
                }
            }
        }
        self.live(
            sid,
            UNRECORDED,
            json!({ "turn_id": turn_id, "request_id": rid, "error": cause.message }),
        );
    }

    /// Appends the end of a turn, retrying a store that refuses it.
    async fn append_ending(&self, evs: Vec<NewEvent>) -> Result<()> {
        let mut wait = END_WAIT;
        let mut tries = 1;
        loop {
            match self.append(evs.clone()).await {
                Ok(_) => return Ok(()),
                Err(Error::Stopped) => return Err(Error::Stopped),
                Err(e) if tries >= END_TRIES => return Err(e),
                Err(e) => log::warn!("retrying the end of a turn: {e}"),
            }
            tokio::time::sleep(wait).await;
            wait *= 2;
            tries += 1;
        }
    }

    /// The events of the user message a prompt becomes, and the reason a
    /// hook denied it.
    async fn user_message(
        &self,
        sid: &str,
        turn_id: &str,
        job: &Job,
        delivery: &str,
    ) -> Result<(Vec<NewEvent>, Option<String>)> {
        let mut evs = Vec::new();
        let Some(text) = &job.text else {
            return Ok((evs, None));
        };
        let mut place = crate::prompt::place(Path::new(&self.session(sid)?.directory));
        if let Some(s) = &job.synthetic {
            place["origin"] = json!({
                "synthetic": true,
                "source": s.metadata.as_ref().and_then(|m| m.get("source")),
                "description": s.description,
            });
        }
        let d = self
            .guard(
                sid,
                Some(turn_id),
                Lifecycle::InputSubmitted(InputSubmittedParams {
                    session_id: sid.to_owned(),
                    run_id: Some(turn_id.to_owned()),
                    agent_id: None,
                    content: vec![ContentBlock::Text { text: text.clone() }],
                    structured_content: Some(place),
                }),
            )
            .await?;
        let mid = id("msg");
        let mut created = json!({ "id": mid, "role": "user", "request_id": job.request_id });
        if d.deny.is_some() {
            created["denied"] = json!(true);
        }
        let mut body = json!({ "text": text });
        if let Some(s) = &job.synthetic {
            created["synthetic"] = json!(true);
            created["description"] = json!(s.description);
            created["metadata"] = json!(s.metadata);
            body["synthetic"] = json!(true);
        }
        evs.push(ev(sid, kind::MESSAGE_CREATED, created));
        if let Some(rid) = &job.request_id {
            let mut receipt = json!({
                "request_id": rid, "messageID": mid, "turnID": turn_id,
                "state": if d.deny.is_some() { "rejected" } else { "delivered" }
            });
            if d.deny.is_some() {
                receipt["reason"] = json!({
                    "type": "policy", "message": "Input was rejected by policy."
                });
            } else {
                receipt["actualDelivery"] = json!(delivery);
            }
            evs.push(ev(sid, plasma_store::input::UPDATED, receipt));
        }
        evs.push(part(sid, &mid, "text", "text", body));
        evs.extend(job.files.iter().enumerate().map(|(i, f)| {
            part(
                sid,
                &mid,
                &format!("file:{i}"),
                "file",
                json!({ "path": f.path, "text": f.text }),
            )
        }));
        evs.extend(d.context.iter().enumerate().map(|(i, c)| {
            part(
                sid,
                &mid,
                &format!("context:{i}"),
                "text",
                json!({ "text": c, "synthetic": true }),
            )
        }));
        if let Some(t) = d.title {
            evs.push(ev(sid, kind::SESSION_UPDATED, json!({ "title": t })));
        }
        Ok((evs, d.deny))
    }

    /// `/name args`: the skill's expansion follows the typed text as a
    /// message of its own, then the model runs.
    async fn invoke(
        &self,
        sid: &str,
        turn_id: &str,
        c: &Invocation,
        cancel: &CancellationToken,
        out: &mut Outcome,
    ) -> Result<&'static str> {
        let s = self.session(sid)?;
        let status = |kind| ev(sid, kind, json!({"name": c.name, "turn_id": turn_id}));
        self.append(vec![status("skill.loading")]).await?;
        self.warm_index(Path::new(&s.directory)).await;
        let idx = self.skills(Path::new(&s.directory));
        let run = async {
            idx.find(&c.name)
                .filter(|k| k.user)
                .ok_or_else(|| format!("no skill named {}", c.name))?;
            self.apply_for_turn(sid, &skill::with_uses(&idx.skills, &c.name));
            let rules = self.rules(sid, &s.directory).map_err(|e| e.to_string())?;
            let vars = skill::Vars {
                session: sid,
                project: &s.directory,
            };
            let mut outs = Vec::new();
            for cmd in skills::commands(&c.name, &c.args, &idx.skills, &vars)? {
                let ctx = self.quiet(Path::new(&s.directory), rules.clone(), cancel);
                outs.push(self.skill_shell(sid, turn_id, &ctx, &cmd).await?);
            }
            skills::fill(&c.name, &c.args, &idx.skills, &vars, outs)
        };
        let result = run.await;
        if cancel.is_cancelled() {
            self.append(vec![status("skill.canceled")]).await?;
            return Ok("interrupted");
        }
        let text = match result {
            Ok(t) => t,
            Err(e) => {
                self.append(vec![status("skill.failed")]).await?;
                return Err(Error::Invalid(format!("/{}: {e}", c.name)));
            }
        };
        let text = if self.skill_in_history(sid, &c.name, &text)? {
            format!(
                "{text}\n\n(Skill {} was already loaded earlier in this conversation with identical content.)",
                c.name
            )
        } else {
            text
        };
        let mid = id("msg");
        self.append(vec![
            status("skill.loaded"),
            ev(
                sid,
                kind::MESSAGE_CREATED,
                json!({
                    "id": mid, "role": "user", "turn_id": turn_id, "synthetic": true,
                    "description": format!("skill {}", c.name),
                    "metadata": { "source": "skill", "name": c.name },
                }),
            ),
            part(
                sid,
                &mid,
                "text",
                "text",
                json!({ "text": text, "synthetic": true }),
            ),
        ])
        .await?;
        self.steps(sid, turn_id, cancel, out).await
    }

    /// Whether the session already holds this skill's expansion.
    fn skill_in_history(&self, sid: &str, name: &str, text: &str) -> Result<bool> {
        let msgs = self.read(|r| Ok(r.messages(sid)?.val))?;
        Ok(msgs.iter().any(|m| {
            m.data["metadata"]["source"] == "skill"
                && m.data["metadata"]["name"] == name
                && m.parts
                    .iter()
                    .any(|p| p.kind == "text" && p.data["text"] == text)
        }))
    }

    /// A tool context that never prompts: a call that would ask is refused.
    /// Inline commands of a skill run in it.
    fn quiet(&self, root: &Path, rules: Rules, cancel: &CancellationToken) -> Ctx {
        Ctx {
            root: root.to_owned(),
            cwd: root.to_owned(),
            rules,
            cancel: cancel.clone(),
            ask: Arc::new(|_| -> Pin<Box<dyn Future<Output = Reply> + Send>> {
                Box::pin(async { Reply::Deny(Some(NOT_ALLOWED.to_owned())) })
            }),
            out: None,
            read: None,
            web: Arc::clone(&self.inner.cfg.web),
        }
    }

    /// The `skill` tool: the named skill expanded; its inline commands run as
    /// shell calls under this call's permissions and never prompt.
    async fn skill_tool(&self, sid: &str, turn_id: &str, input: &Value, ctx: &Ctx) -> ToolRes {
        let name = input.get("name").and_then(Value::as_str).unwrap_or("");
        let args = input.get("arguments").and_then(Value::as_str).unwrap_or("");
        let fail = |e: String| plasma_tools::Error::Failed(e);
        let s = self.session(sid).map_err(|e| fail(e.to_string()))?;
        self.warm_index(Path::new(&s.directory)).await;
        let idx = self.skills(Path::new(&s.directory));
        idx.find(name)
            .filter(|k| k.model && self.skill_settings().model)
            .ok_or_else(|| fail(format!("no skill named {name} for the model")))?;
        self.apply_for_turn(sid, &skill::with_uses(&idx.skills, name));
        let rules = self
            .rules(sid, &s.directory)
            .map_err(|e| fail(e.to_string()))?;
        let vars = skill::Vars {
            session: sid,
            project: &s.directory,
        };
        let mut outs = Vec::new();
        for cmd in skills::commands(name, args, &idx.skills, &vars).map_err(fail)? {
            let quiet = self.quiet(&ctx.root, rules.clone(), &ctx.cancel);
            outs.push(
                self.skill_shell(sid, turn_id, &quiet, &cmd)
                    .await
                    .map_err(fail)?,
            );
        }
        let text = skills::fill(name, args, &idx.skills, &vars, outs).map_err(fail)?;
        Ok(Output {
            text,
            ..Output::default()
        })
    }

    /// Steering prompts queued while the turn ran join it as user messages.
    /// Returns whether any did and whether a hook denied one.
    async fn steer(&self, sid: &str, turn_id: &str) -> Result<(bool, bool)> {
        let jobs: VecDeque<Job> = {
            let mut runs = self.runs();
            let Some(run) = runs.get_mut(sid) else {
                return Ok((false, false));
            };
            let (steer, keep) = std::mem::take(&mut run.queue)
                .into_iter()
                .partition(|j| j.steer);
            run.queue = keep;
            steer
        };
        let mut denied = false;
        for (i, j) in jobs.iter().enumerate() {
            let wrote = async {
                let (evs, deny) = self.user_message(sid, turn_id, j, "steer").await?;
                self.append(evs).await?;
                Ok::<_, Error>(deny)
            }
            .await;
            match wrote {
                Ok(deny) => denied |= deny.is_some(),
                Err(e) => {
                    if let Some(run) = self.runs().get_mut(sid) {
                        for j in jobs.into_iter().skip(i).rev() {
                            run.queue.push_front(j);
                        }
                    }
                    return Err(e);
                }
            }
        }
        Ok((!jobs.is_empty(), denied))
    }

    async fn stamps(&self, sid: &str) -> Result<BTreeMap<PathBuf, u64>> {
        let sid = sid.to_owned();
        self.query(move |r| Ok(r.stamps(&sid)?)).await
    }

    /// A file this session read or wrote that has changed on disk since gets
    /// one reminder before the next model call. The reminder records the
    /// `mtime` it reports, so it fires once per change.
    async fn remind(&self, sid: &str, turn_id: &str, root: &Path) -> Result<()> {
        let changed: Vec<(PathBuf, u64)> = self
            .stamps(sid)
            .await?
            .into_iter()
            .filter_map(|(p, t)| {
                let now = plasma_tools::mtime(&p).filter(|&n| n != t)?;
                Some((p, now))
            })
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        let mid = id("msg");
        let mut evs = vec![ev(
            sid,
            kind::MESSAGE_CREATED,
            json!({ "id": mid, "role": "user", "turn_id": turn_id }),
        )];
        let paths = changed
            .iter()
            .map(|(p, _)| format!("\n- {}", p.strip_prefix(root).unwrap_or(p).display()))
            .collect::<String>();
        let notice = format!("Files changed on disk. Re-read before editing:{paths}");
        evs.extend(changed.iter().enumerate().map(|(i, (p, t))| {
            let text = if i == 0 { notice.as_str() } else { "" };
            part(
                sid,
                &mid,
                &format!("reminder:{i}"),
                "text",
                json!({ "text": text, "synthetic": true, "file": { "path": p.to_string_lossy(), "mtime": t } }),
            )
        }));
        self.append(evs).await?;
        Ok(())
    }

    /// Tells the model which MCP tools appeared or left since this session
    /// last looked, as a synthetic message ahead of the new request; the
    /// first look in a process only records the baseline.
    async fn mcp_note(&self, sid: &str, turn_id: &str) -> Result<()> {
        let now = self.inner.mcp.catalog();
        let prev = self
            .inner
            .mcp_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(sid.to_owned(), now.clone());
        let Some(text) = prev.and_then(|p| plasma_mcp::changes(&p, &now)) else {
            return Ok(());
        };
        let mid = id("msg");
        self.append(vec![
            ev(
                sid,
                kind::MESSAGE_CREATED,
                json!({ "id": mid, "role": "user", "turn_id": turn_id }),
            ),
            part(
                sid,
                &mid,
                "mcp:0",
                "text",
                json!({ "text": text, "synthetic": true }),
            ),
        ])
        .await?;
        Ok(())
    }

    /// Warns the model that disk or memory is low, once per episode, as a
    /// synthetic message ahead of the next request.
    async fn resource_note(&self, sid: &str, turn_id: &str, dir: &str) -> Result<()> {
        if !self.resources_alert() {
            return Ok(());
        }
        self.resources_restore(sid).await;
        let Some((text, notes)) = self.resource_note_for(sid, dir) else {
            return Ok(());
        };
        let mid = id("msg");
        let facts: Vec<Value> = notes
            .iter()
            .map(|(key, free)| json!({ "key": key, "free": free }))
            .collect();
        self.append(vec![
            ev(
                sid,
                kind::MESSAGE_CREATED,
                json!({ "id": mid, "role": "user", "turn_id": turn_id }),
            ),
            part(
                sid,
                &mid,
                "resources:0",
                "text",
                json!({ "text": text, "synthetic": true }),
            ),
            ev(sid, kind::RESOURCES_NOTED, json!({ "notes": facts })),
        ])
        .await?;
        Ok(())
    }

    /// Characters the skill listing may take: 1% of the model's context
    /// window in tokens, four characters each.
    fn skill_budget(&self, s: &Session) -> usize {
        let window = s
            .model
            .as_deref()
            .and_then(|m| self.describe_model(m).ok())
            .and_then(|m| m.cell.spec(&m.id).context)
            .map_or(200_000, u64::from);
        usize::try_from(window / 25).unwrap_or(usize::MAX)
    }

    /// The system prompt and tools of a session's requests, which every
    /// step and its compaction share as the cached prefix.
    pub(crate) fn prefix(&self, s0: &Session) -> Result<(String, Vec<Tool>)> {
        let defs = self.agent_defs(Path::new(&s0.directory));
        let def = self.session_agent(&defs, s0)?;
        let allows = |n: &str| def.is_none_or(|d| d.allows(n));
        let unattended = self.in_stem_run(s0);
        let mut tools: Vec<Tool> = plasma_tools::all_with(&self.inner.cfg.web)
            .into_iter()
            .filter(|t| allows(t.name))
            .filter(|t| !(unattended && t.name == "question"))
            .map(|t| Tool {
                name: t.name.to_owned(),
                description: t.description.to_owned(),
                schema: t.schema,
            })
            .collect();
        if allows(session_errors::NAME) {
            tools.push(session_errors::spec());
        }
        tools.extend(
            self.inner
                .mcp
                .tools()
                .into_iter()
                .filter(|t| allows(&t.name))
                .map(|t| Tool {
                    name: t.name,
                    description: t.description,
                    schema: t.schema,
                }),
        );
        if s0.parent_id.is_none() {
            let (description, schema) = agent::spec();
            tools.push(Tool {
                name: agent::NAME.to_owned(),
                description,
                schema,
            });
        }
        if s0.parent_id.is_none() && allows(session_resume::NAME) {
            tools.push(session_resume::spec());
        }
        if allows(session_inspect::NAME) {
            tools.push(session_inspect::spec());
        }
        tools.extend(self.stem_tools(s0));
        if self.skill_settings().model && allows(skills::TOOL) {
            let idx = self.skills(Path::new(&s0.directory));
            let mut listed = idx.for_model().peekable();
            if listed.peek().is_some() {
                let (description, schema) = skills::spec(listed, self.skill_budget(s0));
                tools.push(Tool {
                    name: skills::TOOL.to_owned(),
                    description,
                    schema,
                });
            }
        }
        let mut system = match &self.inner.cfg.system {
            Some(s) => s.clone(),
            None => {
                let env = prompt::Env::detect(Path::new(&s0.directory)).map_err(Error::Config)?;
                let mut p = prompt::build(&env);
                if let Some(d) = def.filter(|d| !d.prompt.is_empty()) {
                    p.push_str("\n\n");
                    p.push_str(&d.prompt);
                }
                p
            }
        };
        if let Some(extra) = self.stem_system(s0) {
            system.push_str("\n\n");
            system.push_str(&extra);
        }
        if let Some(d) = def {
            tools.retain(|t| !d.denies(&t.name));
        }
        if self.cascade_child(&s0.id)? {
            tools.retain(|t| crate::cascade::allowed(&t.name));
        }
        Ok((system, tools))
    }

    async fn steps(
        &self,
        sid: &str,
        turn_id: &str,
        cancel: &CancellationToken,
        out: &mut Outcome,
    ) -> Result<&'static str> {
        let s0 = self.session(sid)?;
        self.inner.mcp.settled(MCP_WAIT).await;
        self.mcp_note(sid, turn_id).await?;
        for (server, error) in self.inner.mcp.take_failures() {
            self.live(
                sid,
                kind::MCP_FAILED,
                json!({ "server": server, "error": error }),
            );
        }
        self.warm_index(Path::new(&s0.directory)).await;
        self.resources_sight(&s0.directory).await;
        let (system, tools) = self.prefix(&s0)?;
        let shown =
            std::fs::canonicalize(&s0.directory).unwrap_or_else(|_| PathBuf::from(&s0.directory));
        let mut continued = 0;
        let mut step: u32 = 0;
        loop {
            step += 1;
            self.remind(sid, turn_id, &shown).await?;
            let s = self.session(sid)?;
            self.resource_note(sid, turn_id, &s.directory).await?;
            let m = match self.model_for(&s).await {
                Ok(m) => m,
                Err(e) => {
                    self.fail(sid, turn_id, step, None, None, &e).await?;
                    return Err(e);
                }
            };
            let (messages, at) = self.history(sid, &m).await?;
            let mut req = ModelRequest {
                fast: self.fast(&s) && m.cell.takes_fast(&m.id),
                model: m.id.clone(),
                system: Some(system.clone()),
                messages,
                tools: tools.clone(),
                max_tokens: None,
                effort: None,
                budget: None,
                clear: compact::clear(&m),
            };
            m.cell.tune(&mut req, &m.effort);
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
            let started = Instant::now();
            log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.start", "turn_id": turn_id, "step": step}));
            let d = self
                .guard(
                    sid,
                    Some(turn_id),
                    Lifecycle::ModelRequested(ModelRequestedParams {
                        session_id: sid.to_owned(),
                        run_id: Some(turn_id.to_owned()),
                        agent_id: None,
                        model: Some(model_ref(&m.full)),
                        input: None,
                        tools: None,
                        model_call_id: Some(mid.clone()),
                    }),
                )
                .await?;
            if let Some(r) = d.deny {
                let error = Error::Config(format!("model request denied: {r}"));
                self.fail(sid, turn_id, step, None, None, &error).await?;
                return Err(error);
            }
            if !d.context.is_empty() {
                req.system = Some(
                    req.system
                        .iter()
                        .chain(&d.context)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                );
            }
            if cancel.is_cancelled() {
                return Ok("interrupted");
            }
            self.consume_inputs(sid, turn_id, &mid).await?;
            let mut tries = 0;
            let mut spent: Option<Usage> = None;
            let (mut acc, end) = loop {
                self.append(vec![ev(
                    sid,
                    "step.provider.started",
                    json!({"message_id": mid}),
                )])
                .await?;
                let attempt_started = Instant::now();
                let (acc, end) = self.call(sid, &mid, &m, &req, cancel).await;
                let elapsed_ms = attempt_started.elapsed().as_millis();
                self.append(vec![ev(
                    sid,
                    "step.provider.finished",
                    json!({"message_id": mid}),
                )])
                .await?;
                let outcome = match &end {
                    End::Done(_) => "completed",
                    End::Failed(_) => "failed",
                    End::Cancelled => "cancelled",
                };
                log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "provider.attempt.finish", "turn_id": turn_id, "step": step, "outcome": outcome, "elapsed_ms": elapsed_ms}));
                let End::Failed(e) = &end else {
                    break (acc, end);
                };
                let Some(wait) = plasma_agent::retry_wait(e, tries) else {
                    break (acc, end);
                };
                tries += 1;
                spent = acc.usage.map(|u| add_usage(spent, u));
                log::info!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.retry", "turn_id": turn_id, "step": step, "attempt": tries, "wait_ms": wait.as_millis()}));
                let wait_ms = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
                self.append(vec![ev(
                    sid,
                    kind::STEP_RETRYING,
                    json!({
                        "model_call_id": mid,
                        "attempt": tries,
                        "of": RETRIES,
                        "wait_ms": wait_ms,
                        "next_at": crate::now().saturating_add(wait_ms),
                        "error": FailureCause::from(e).message,
                    }),
                )])
                .await?;
                let wake = Arc::new(tokio::sync::Notify::new());
                if let Some(r) = self.runs().get_mut(sid) {
                    r.wake = Some(Arc::clone(&wake));
                }
                let cancelled = tokio::select! {
                    () = cancel.cancelled() => true,
                    () = tokio::time::sleep(wait) => false,
                    () = wake.notified() => false,
                };
                if let Some(r) = self.runs().get_mut(sid) {
                    r.wake = None;
                }
                if cancelled {
                    break (acc, End::Cancelled);
                }
            };
            if let Some(p) = spent {
                acc.usage = Some(add_usage(Some(p), acc.usage.unwrap_or_default()));
            }
            let outcome = match &end {
                End::Done(_) => "completed",
                End::Failed(_) => "failed",
                End::Cancelled => "cancelled",
            };
            log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.finish", "turn_id": turn_id, "step": step, "outcome": outcome, "elapsed_ms": started.elapsed().as_millis(), "tool_calls": acc.calls.len(), "input_tokens": acc.usage.map(|u| u.input), "output_tokens": acc.usage.map(|u| u.output)}));
            self.emit(sid, model_finished(sid, turn_id, &mid, &m.full, &acc, &end));
            let calls: Vec<(&Call, Value)> = acc.calls.iter().map(|c| (c, c.input())).collect();
            out.text.clone_from(&acc.text);
            out.calls += calls.len();
            let mut ordinal = 0u64;
            let mut parts: Vec<NewEvent> = acc
                .thoughts
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let data = match t {
                        Part::Reasoning { text, signature } => {
                            let mut data = json!({
                                "text": text,
                                "signature": signature.as_deref().unwrap_or_default(),
                            });
                            if !text.is_empty() {
                                data["ordinal"] = json!(ordinal);
                                ordinal += 1;
                            }
                            data
                        }
                        Part::Redacted(d) => json!({ "text": "", "redacted": d }),
                        _ => return None,
                    };
                    let id = if i == 0 {
                        "reasoning".to_owned()
                    } else {
                        format!("reasoning-{i}")
                    };
                    Some(part(sid, &mid, &id, "reasoning", data))
                })
                .collect();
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
                    self.aborted(sid, turn_id, step, &mid, acc.usage.as_ref())
                        .await?;
                    return Ok("interrupted");
                }
                End::Failed(e) => {
                    let error = Error::Provider(e);
                    self.fail(sid, turn_id, step, Some(&mid), acc.usage.as_ref(), &error)
                        .await?;
                    return Err(error);
                }
                End::Done(f) => f,
            };
            let root = PathBuf::from(&s.directory);
            let read_only = self.cascade_child(sid)?;
            let exec = async |c: &Call, input: &Value| -> Result<(Value, ToolRes)> {
                let mut input = input.clone();
                let res = if cancel.is_cancelled() {
                    Err(plasma_tools::Error::Cancelled)
                } else if read_only && !crate::cascade::allowed(&c.name) {
                    Err(plasma_tools::Error::Denied(
                        "Cascade agents are read-only".into(),
                    ))
                } else if !tools.iter().any(|t| t.name == c.name) {
                    Err(plasma_tools::Error::Unknown(c.name.clone()))
                } else if input.is_object() {
                    let d = self
                        .guard(
                            sid,
                            Some(turn_id),
                            Lifecycle::ToolRequested(ToolRequestedParams {
                                session_id: sid.to_owned(),
                                run_id: Some(turn_id.to_owned()),
                                agent_id: None,
                                call: ProposedToolCall {
                                    id: Some(c.id.clone()),
                                    name: c.name.clone(),
                                    arguments: input.clone(),
                                },
                            }),
                        )
                        .await?;
                    if let Some(a) = d.args {
                        input = a;
                    }
                    match d.deny {
                        Some(r) => Err(plasma_tools::Error::Denied(r)),
                        None => {
                            self.append(vec![tool_part(sid, &mid, c, &input, "running", None)])
                                .await?;
                            self.emit(
                                sid,
                                Lifecycle::ToolStarted(ToolStartedParams {
                                    session_id: sid.to_owned(),
                                    run_id: Some(turn_id.to_owned()),
                                    agent_id: None,
                                    call: observed(c, &input),
                                }),
                            );
                            let owner = Owner {
                                sid: sid.to_owned(),
                                turn_id: turn_id.to_owned(),
                                call: ProposedToolCall {
                                    id: Some(c.id.clone()),
                                    name: c.name.clone(),
                                    arguments: input.clone(),
                                },
                                extra: c.extra.clone(),
                            };
                            if c.name == agent::NAME {
                                self.agent_tool(sid, &c.id, &input, cancel).await
                            } else {
                                let rules = self.rules(sid, &s.directory)?;
                                self.run_tool(&mid, &root, owner, rules, cancel, false)
                                    .await
                            }
                        }
                    }
                } else if finish == Finish::Length {
                    Err(plasma_tools::Error::Failed(
                        "not run: the output limit cut off its arguments".into(),
                    ))
                } else {
                    Err(plasma_tools::Error::Args(format!(
                        "expected a JSON object, got {input}"
                    )))
                };
                Ok((input, res))
            };
            // Publish each parallel result as it arrives. The pending parts
            // above already set the order used for provider history. Shell
            // commands and edits still run alone, in order.
            let together = |n: &str| {
                matches!(n, "read" | "glob" | "grep" | "web_fetch" | "web_search")
                    || n == agent::NAME
                    || n.starts_with(plasma_mcp::PREFIX)
            };
            for batch in calls.chunk_by(|a, b| together(&a.0.name) && together(&b.0.name)) {
                let futs: Vec<_> = batch
                    .iter()
                    .map(|(c, input)| {
                        let c = *c;
                        let out = exec(c, input);
                        async move {
                            let t = Instant::now();
                            let out = out.await;
                            (c, out, t.elapsed())
                        }
                    })
                    .collect();
                let mut outs = stream::iter(futs).buffer_unordered(PARALLEL);
                while let Some((c, out, took)) = outs.next().await {
                    let (input, res) = out?;
                    self.close_asks(sid, &c.id).await?;
                    if cancel.is_cancelled() {
                        self.append(vec![tool_error_part(
                            sid,
                            &mid,
                            c,
                            &input,
                            "interrupted",
                            &plasma_tools::Error::Cancelled,
                        )])
                        .await?;
                        self.emit(
                            sid,
                            tool_finished(
                                sid,
                                turn_id,
                                c,
                                &input,
                                &Err(plasma_tools::Error::Cancelled),
                            ),
                        );
                        continue;
                    }
                    let mut done = match &res {
                        Ok(o) => tool_output_part(sid, &mid, c, &input, o),
                        Err(e) => tool_error_part(sid, &mid, c, &input, &e.to_string(), e),
                    };
                    done.data["data"]["elapsed_ms"] = json!(took.as_millis());
                    self.append(vec![done]).await?;
                    self.emit(sid, tool_finished(sid, turn_id, c, &input, &res));
                }
                if cancel.is_cancelled() {
                    self.aborted(sid, turn_id, step, &mid, acc.usage.as_ref())
                        .await?;
                    return Ok("interrupted");
                }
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
                    "usage": u.as_ref().map(usage_json),
                    "cost": u.and_then(|u| m.cell.price(&m.id).map(|p| u.cost(&p))),
                    "finish": finish_str(&finish),
                    "first_token_ms": acc.first.and_then(|t| u64::try_from(t.duration_since(started).as_millis()).ok()),
                }),
            )])
            .await?;
            if self.inner.cfg.cache.warm {
                out.warm = u
                    .as_ref()
                    .and_then(|u| crate::warm::Warm::of(&req, &m, turn_id, u));
            }
            if let Some(u) = u {
                self.compact_after(sid, turn_id, step, &m, &req, at, &u, cancel)
                    .await?;
            }
            if cancel.is_cancelled() {
                return Ok("interrupted");
            }
            let (steered, denied) = self.steer(sid, turn_id).await?;
            if denied {
                return Ok("denied");
            }
            if !calls.is_empty() || steered {
                continue;
            }
            if finish != Finish::Length {
                return Ok("stop");
            }
            if continued == CONTINUATIONS {
                return Ok("length");
            }
            continued += 1;
            let cid = id("msg");
            self.append(vec![
                ev(
                    sid,
                    kind::MESSAGE_CREATED,
                    json!({ "id": cid, "role": "user", "turn_id": turn_id }),
                ),
                part(
                    sid,
                    &cid,
                    "text",
                    "text",
                    json!({ "text": CONTINUE, "synthetic": true }),
                ),
            ])
            .await?;
        }
    }

    /// Runs one call with the kernel as the tools' `ask`, streaming shell
    /// output as live deltas. Cancellation reaches the tool through `ctx`.
    async fn run_tool(
        &self,
        mid: &str,
        root: &Path,
        owner: Owner,
        rules: Rules,
        cancel: &CancellationToken,
        operator_background: bool,
    ) -> ToolRes {
        let started = Instant::now();
        log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "tool.start", "turn_id": owner.turn_id}));
        let (tx, mut rx) = mpsc::channel(64);
        let k = self.clone();
        let sid = owner.sid.clone();
        let part_id = format!("tool:{}", owner.call.id.as_deref().unwrap_or_default());
        let name = owner.call.name.clone();
        let input = owner.call.arguments.clone();
        let read = match name.as_str() {
            "edit" | "write" => match self.stamps(&sid).await {
                Ok(s) => Some(s.into_keys().collect()),
                Err(e) => return Err(plasma_tools::Error::Failed(e.to_string())),
            },
            _ => None,
        };
        let owner = Arc::new(owner);
        let ask_owner = Arc::clone(&owner);
        let ask_mid = mid.to_owned();
        let ctx = Ctx {
            root: root.to_owned(),
            cwd: root.to_owned(),
            rules,
            cancel: cancel.clone(),
            ask: Arc::new(move |req| -> Pin<Box<dyn Future<Output = Reply> + Send>> {
                let (k, owner, mid) = (k.clone(), Arc::clone(&ask_owner), ask_mid.clone());
                Box::pin(async move { k.asked(&mid, owner, req).await })
            }),
            out: Some(tx),
            read,
            web: Arc::clone(&self.inner.cfg.web),
        };
        let delta = |ch: Chunk| {
            let stream = if ch.stream == Stream::Stderr {
                "stderr"
            } else {
                "stdout"
            };
            self.live(
                &sid,
                kind::PART_DELTA,
                json!({ "message_id": mid, "part_id": part_id, "stream": stream, "delta": ch.data }),
            );
        };
        let run = self.dispatch(&owner, &ctx, operator_background);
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
        let res = self.unchanged(&sid, &name, &input, res).await;
        log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "tool.finish", "turn_id": owner.turn_id, "ok": res.as_ref().is_ok_and(|o| shell_failure(&name, o).is_none()), "elapsed_ms": started.elapsed().as_millis()}));
        res
    }

    /// MCP tools ask under the tool name `mcp` with the full tool name as the
    /// subject, so `pattern = "mcp__github__*"` covers one server.
    async fn dispatch(&self, owner: &Owner, ctx: &Ctx, operator_background: bool) -> ToolRes {
        let (sid, turn_id) = (owner.sid.as_str(), owner.turn_id.as_str());
        let name = owner.call.name.as_str();
        let part_id = format!("tool:{}", owner.call.id.as_deref().unwrap_or_default());
        let part_id = part_id.as_str();
        let input = owner.call.arguments.clone();
        if !crate::cascade::allowed(name)
            && self
                .cascade_child(sid)
                .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?
        {
            return Err(plasma_tools::Error::Denied(
                "Cascade agents are read-only".into(),
            ));
        }
        if name == session_resume::NAME {
            return self
                .session_resume_tool(sid, part_id.trim_start_matches("tool:"), &input, ctx)
                .await;
        }
        if matches!(name, "shell" | "bash") {
            if operator_background {
                return self.operator_shell_bg(sid, input, ctx).await;
            }
            if plasma_tools::shell_is_background(&input) {
                return self.shell_bg(sid, input, ctx).await;
            }
            if let Some(e) = self.shell_guard(sid, &input) {
                return Err(e);
            }
            if self.can_detach(sid) {
                return self.shell_interactive(sid, input, ctx).await;
            }
        }
        if name.starts_with("stem_") {
            return self.stem_tool(sid, name, &input).await;
        }
        if name == skills::TOOL {
            return self.skill_tool(sid, turn_id, &input, ctx).await;
        }
        if name == session_errors::NAME {
            let session = self
                .session(sid)
                .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
            let defs = self.agent_defs(Path::new(&session.directory));
            let def = self
                .session_agent(&defs, &session)
                .map_err(|e| plasma_tools::Error::Denied(e.to_string()))?;
            if def.is_some_and(|d| !d.allows(session_errors::NAME)) {
                return Err(plasma_tools::Error::Denied(
                    "tool not available to this agent".into(),
                ));
            }
            if !input.as_object().is_some_and(|o| o.is_empty()) {
                return Err(plasma_tools::Error::Args("expected an empty object".into()));
            }
            plasma_tools::permit(ctx, session_errors::NAME, "*").await?;
            let reader = self
                .reader()
                .await
                .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
            let events = reader
                .aggregate(sid)
                .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
            return Ok(Output {
                text: session_errors::collect(events).to_string(),
                ..Output::default()
            });
        }
        if name == session_inspect::NAME {
            if !input.as_object().is_some_and(|o| o.is_empty()) {
                return Err(plasma_tools::Error::Args("expected an empty object".into()));
            }
            plasma_tools::permit(ctx, session_inspect::NAME, "*").await?;
            let snapshot = self
                .inspect_snapshot(sid)
                .await
                .map_err(|e| plasma_tools::Error::Failed(e.to_string()))?;
            return Ok(Output {
                text: snapshot.to_string(),
                ..Output::default()
            });
        }
        if !name.starts_with(plasma_mcp::PREFIX) {
            return plasma_tools::run(name, input, ctx).await;
        }
        plasma_tools::permit(ctx, "mcp", name).await?;
        match self
            .inner
            .mcp
            .call_with_metadata(name, input, &ctx.cancel)
            .await
        {
            Ok((text, metadata)) => Ok(Output {
                text,
                metadata,
                ..Output::default()
            }),
            Err(plasma_mcp::CallError::Cancelled) => Err(plasma_tools::Error::Cancelled),
            Err(plasma_mcp::CallError::Unknown(n)) => Err(plasma_tools::Error::Unknown(n)),
            Err(e) => Err(plasma_tools::Error::Failed(e.to_string())),
        }
    }

    /// Each permission or question becomes a durable request that stays open
    /// until `reply` answers it or its call ends. Permission hooks may answer
    /// first, in which case the operator is never asked.
    async fn ask(self, o: Arc<Owner>, req: Request) -> Reply {
        self.ask_until(o, req, None).await
    }

    /// Answers a tool's request. A granted permission starts the call's
    /// running state again, so its duration leaves out the wait for the
    /// operator.
    async fn asked(&self, mid: &str, o: Arc<Owner>, req: Request) -> Reply {
        let permission = matches!(req, Request::Permission { .. });
        let reply = self.clone().ask(Arc::clone(&o), req).await;
        if permission
            && reply == Reply::Allow
            && let Some(id) = &o.call.id
        {
            let call = Call {
                id: id.clone(),
                name: o.call.name.clone(),
                args: String::new(),
                extra: o.extra.clone(),
            };
            let running = tool_part(&o.sid, mid, &call, &o.call.arguments, "running", None);
            let _ = self.append(vec![running]).await;
        }
        reply
    }

    pub(crate) async fn cascade_question(
        &self,
        sid: &str,
        turn: &str,
        title: &str,
        approve: &str,
        cancel: &CancellationToken,
    ) -> Reply {
        let req = json!({"questions": [{"question": title, "options": ["Decline", approve]}]});
        let owner = Owner {
            sid: sid.into(),
            turn_id: turn.into(),
            call: ProposedToolCall {
                id: Some(turn.into()),
                name: "question".into(),
                arguments: req.clone(),
            },
            extra: None,
        };
        self.clone()
            .ask_until(Arc::new(owner), Request::Question(req), Some(cancel))
            .await
    }

    async fn ask_until(
        self,
        o: Arc<Owner>,
        req: Request,
        cancel: Option<&CancellationToken>,
    ) -> Reply {
        let sid = o.sid.clone();
        let call_id = o.call.id.clone().unwrap_or_default();
        let rid = id("req");
        if matches!(req, Request::Permission { .. }) {
            let asked = self
                .guard(
                    &sid,
                    Some(&o.turn_id),
                    Lifecycle::PermissionRequested(PermissionRequestedParams {
                        session_id: sid.clone(),
                        run_id: Some(o.turn_id.clone()),
                        agent_id: None,
                        request_id: Some(rid.clone()),
                        operation: Operation::Tool {
                            call: o.call.clone(),
                        },
                        options: options(),
                    }),
                )
                .await;
            let hooked = match asked {
                Err(_) => Some(Reply::Cancel),
                Ok(d) if d.deny.is_some() => Some(Reply::Deny(d.deny)),
                Ok(d) if d.allow => Some(Reply::Allow),
                Ok(_) => None,
            };
            if let Some(reply) = hooked {
                self.resolved(&o, &rid, &req, &reply);
                return reply;
            }
        }
        let (tx, rx) = oneshot::channel();
        self.asks().insert(
            rid.clone(),
            Pending {
                sid: sid.clone(),
                call_id: call_id.clone(),
                grant: match &req {
                    Request::Permission { tool, subject, .. } => {
                        Some((tool.clone(), subject.clone()))
                    }
                    Request::Question(_) => None,
                },
                tx,
            },
        );
        let mut data = match &req {
            Request::Permission {
                tool,
                subject,
                outside,
            } => {
                json!({ "type": "permission", "tool": tool, "subject": subject, "outside": outside })
            }
            Request::Question(q) => {
                json!({ "type": "question", "questions": q.get("questions") })
            }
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
        if let Request::Question(q) = &req {
            self.emit(
                &sid,
                Lifecycle::InteractionRequested(InteractionRequestedParams {
                    session_id: sid.clone(),
                    run_id: Some(o.turn_id.clone()),
                    agent_id: None,
                    request_id: Some(rid.clone()),
                    interaction: question(q),
                }),
            );
        }
        self.task_waiting(&sid, true).await;
        let reply = if let Some(cancel) = cancel {
            tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    self.asks().remove(&rid);
                    Reply::Cancel
                }
                reply = rx => reply.unwrap_or(Reply::Cancel),
            }
        } else {
            rx.await.unwrap_or(Reply::Cancel)
        };
        self.task_waiting(&sid, false).await;
        let _ = self
            .append(vec![ev(
                &sid,
                kind::REQUEST_RESOLVED,
                json!({ "request_id": rid, "reply": reply_json(&reply) }),
            )])
            .await;
        self.resolved(&o, &rid, &req, &reply);
        reply
    }

    fn resolved(&self, o: &Owner, rid: &str, req: &Request, reply: &Reply) {
        let lc = match req {
            Request::Permission { .. } => Lifecycle::PermissionResolved(PermissionResolvedParams {
                session_id: o.sid.clone(),
                run_id: Some(o.turn_id.clone()),
                agent_id: None,
                request_id: Some(rid.to_owned()),
                operation: Operation::Tool {
                    call: o.call.clone(),
                },
                decision: match reply {
                    Reply::Allow => PermissionResolvedDecision::Allowed,
                    Reply::Deny(_) => PermissionResolvedDecision::Denied,
                    Reply::Answer(_) | Reply::Cancel => PermissionResolvedDecision::Cancelled,
                },
                option_id: None,
                reason: match reply {
                    Reply::Deny(r) => r.clone(),
                    _ => None,
                },
            }),
            Request::Question(q) => Lifecycle::InteractionResolved(InteractionResolvedParams {
                session_id: o.sid.clone(),
                run_id: Some(o.turn_id.clone()),
                agent_id: None,
                request_id: Some(rid.to_owned()),
                interaction: question(q),
                response: match reply {
                    Reply::Answer(v) => json!({ "status": "accepted", "value": v }),
                    Reply::Deny(_) => json!({ "status": "declined" }),
                    Reply::Allow | Reply::Cancel => json!({ "status": "cancelled" }),
                },
            }),
        };
        self.emit(&o.sid, lc);
    }

    /// A `!command`: one assistant step holding a shell tool part, so the
    /// output streams like a tool call and the model sees it next turn. The
    /// user typed it, so it runs without asking.
    async fn run_shell(
        &self,
        sid: &str,
        command: &str,
        background: bool,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let s = self.session(sid)?;
        let turn_id = id("turn");
        let mid = id("msg");
        let call = Call {
            id: id("shell"),
            name: "shell".into(),
            args: String::new(),
            extra: None,
        };
        let mut input = json!({ "command": command });
        if background {
            input["run_in_background"] = json!(true);
        }
        let model = s
            .model
            .clone()
            .or_else(|| self.inner.cfg.model.clone())
            .unwrap_or_default();
        self.append(vec![
            ev(sid, kind::TURN_STARTED, json!({ "turn_id": turn_id, "kind": "shell" })),
            ev(
                sid,
                kind::SESSION_UPDATED,
                json!({ "status": "running", "claim": { "epoch": self.inner.epoch, "turn_id": turn_id } }),
            ),
            ev(
                sid,
                kind::STEP_STARTED,
                json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "model": model }),
            ),
            ev(
                sid,
                kind::MESSAGE_CREATED,
                json!({ "id": mid, "role": "assistant", "turn_id": turn_id, "step": 1, "model": model, "shell": true }),
            ),
            tool_part(sid, &mid, &call, &input, "pending", None),
        ])
        .await?;
        let owner = Owner {
            sid: sid.to_owned(),
            turn_id: turn_id.clone(),
            call: ProposedToolCall {
                id: Some(call.id.clone()),
                name: call.name.clone(),
                arguments: input.clone(),
            },
            extra: None,
        };
        let rules = Rules::new(vec![
            Rule::new("shell", "*", Action::Allow).map_err(|e| Error::Config(e.to_string()))?,
        ]);
        let res = self
            .run_tool(
                &mid,
                Path::new(&s.directory),
                owner,
                rules,
                cancel,
                background,
            )
            .await;
        let interrupted = if background {
            matches!(&res, Err(plasma_tools::Error::Cancelled))
        } else {
            cancel.is_cancelled()
        };
        let done = match &res {
            Ok(o) => tool_output_part(sid, &mid, &call, &input, o),
            Err(e) if interrupted => tool_error_part(sid, &mid, &call, &input, "interrupted", e),
            Err(e) => tool_error_part(sid, &mid, &call, &input, &e.to_string(), e),
        };
        let step = if interrupted {
            json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "error": "Step interrupted", "aborted": true, "retryable": false })
        } else {
            json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "model": model, "finish": "stop" })
        };
        let mut finished = json!({ "turn_id": turn_id, "reason": if interrupted { "interrupted" } else { "stop" } });
        if interrupted {
            finished["by"] = json!("user");
        }
        if let Some(run) = self.runs().get_mut(sid) {
            run.cancel = None;
        }
        self.append(vec![
            done,
            ev(
                sid,
                if interrupted {
                    kind::STEP_FAILED
                } else {
                    kind::STEP_FINISHED
                },
                step,
            ),
            ev(sid, kind::TURN_FINISHED, finished),
            ev(sid, kind::SESSION_UPDATED, json!({ "status": "idle" })),
        ])
        .await?;
        if background {
            res.map_err(Error::ShellStart)?;
        }
        Ok(())
    }

    /// Runs the agent type an operator prompt mentions as the turn's one
    /// `agent` call, with the prompt as its task, instead of a model step.
    async fn mentioned_agent(
        &self,
        sid: &str,
        turn_id: &str,
        agent: &str,
        text: &str,
        cancel: &CancellationToken,
    ) -> Result<&'static str> {
        let s = self.session(sid)?;
        let model = s
            .model
            .or_else(|| self.inner.cfg.model.clone())
            .unwrap_or_default();
        let mid = id("msg");
        let call = Call {
            id: id("call"),
            name: agent::NAME.into(),
            args: String::new(),
            extra: None,
        };
        let input = json!({ "description": agent, "prompt": text });
        self.append(vec![
            ev(
                sid,
                kind::STEP_STARTED,
                json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "model": model }),
            ),
            ev(
                sid,
                kind::MESSAGE_CREATED,
                json!({ "id": mid, "role": "assistant", "turn_id": turn_id, "step": 1, "model": model }),
            ),
            tool_part(sid, &mid, &call, &input, "pending", None),
        ])
        .await?;
        self.consume_inputs(sid, turn_id, &mid).await?;
        let spec = AgentSpec {
            agent: Some(agent.to_owned()),
            description: agent.to_owned(),
            prompt: text.to_owned(),
            model: None,
            call_id: Some(call.id.clone()),
            dir: None,
        };
        let res = self.delegate(sid, spec, false, cancel).await;
        let interrupted = cancel.is_cancelled();
        let done = match &res {
            Ok(o) => tool_part(sid, &mid, &call, &input, "completed", Some(&o.text)),
            Err(e) if interrupted => tool_error_part(sid, &mid, &call, &input, "interrupted", e),
            Err(e) => tool_error_part(sid, &mid, &call, &input, &e.to_string(), e),
        };
        let step = if interrupted {
            ev(
                sid,
                kind::STEP_FAILED,
                json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "error": "Step interrupted", "aborted": true, "retryable": false }),
            )
        } else {
            ev(
                sid,
                kind::STEP_FINISHED,
                json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "model": model, "finish": "stop" }),
            )
        };
        self.append(vec![done, step]).await?;
        Ok(if interrupted { "interrupted" } else { "stop" })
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

    /// `usage` is what the provider reported before the step failed, so
    /// usage totals count the tokens a failed step spent.
    async fn fail(
        &self,
        sid: &str,
        turn_id: &str,
        step: u32,
        mid: Option<&str>,
        usage: Option<&Usage>,
        error: &Error,
    ) -> Result<()> {
        let cause = FailureCause::from(error);
        let mut data = json!({ "turn_id": turn_id, "step": step, "message_id": mid, "error": cause.message, "retryable": cause.retryable, "cause": cause });
        if let Some(u) = usage {
            data["usage"] = usage_json(u);
        }
        self.append(vec![ev(sid, kind::STEP_FAILED, data)]).await?;
        Ok(())
    }

    /// The step an interrupt cut short ends as failed, so it never stays open.
    async fn aborted(
        &self,
        sid: &str,
        turn_id: &str,
        step: u32,
        mid: &str,
        usage: Option<&Usage>,
    ) -> Result<()> {
        self.append(vec![ev(
            sid,
            kind::STEP_FAILED,
            json!({ "turn_id": turn_id, "step": step, "message_id": mid, "error": "Step interrupted", "aborted": true, "retryable": true, "usage": usage.map(usage_json) }),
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
        let open = plasma_provider::stream(
            &self.inner.http,
            &m.cell,
            m.key.as_ref(),
            req,
            self.inner.cfg.idle,
        );
        let opened = tokio::select! {
            biased;
            () = cancel.cancelled() => return (Acc::default(), End::Cancelled),
            r = open => r,
        };
        let s = match opened {
            Ok(s) => s,
            Err(e) => return (Acc::default(), End::Failed(e)),
        };
        let mut visible = 0u64;
        plasma_agent::collect_with_step(s, cancel, |acc, d| {
            let data = match d {
                Delta::Text(t) => json!({ "message_id": mid, "part_id": "text", "delta": t }),
                Delta::Reasoning(t) if !t.is_empty() => {
                    // Step::push appends only to the last unsigned reasoning part.
                    // An empty unsigned part has not yet used a visible ordinal.
                    if !matches!(
                        acc.thoughts.last(),
                        Some(Part::Reasoning { text, signature: None }) if !text.is_empty()
                    ) {
                        visible += 1;
                    }
                    json!({
                        "message_id": mid, "part_id": "reasoning", "delta": t,
                        "ordinal": visible - 1,
                    })
                }
                _ => return,
            };
            self.live(sid, kind::PART_DELTA, data);
        })
        .await
    }
}

impl Kernel {
    /// One inline command of a skill, as a shell call: request hooks may deny
    /// or change it, and notification hooks see it start and finish.
    async fn skill_shell(
        &self,
        sid: &str,
        turn_id: &str,
        ctx: &Ctx,
        cmd: &str,
    ) -> std::result::Result<String, String> {
        let call = Call {
            id: id("call"),
            name: "shell".to_owned(),
            args: json!({ "command": cmd }).to_string(),
            extra: None,
        };
        let mut input = json!({ "command": cmd });
        let d = self
            .guard(
                sid,
                Some(turn_id),
                Lifecycle::ToolRequested(ToolRequestedParams {
                    session_id: sid.to_owned(),
                    run_id: Some(turn_id.to_owned()),
                    agent_id: None,
                    call: ProposedToolCall {
                        id: Some(call.id.clone()),
                        name: call.name.clone(),
                        arguments: input.clone(),
                    },
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
        if let Some(a) = d.args {
            input = a;
        }
        let res = match d.deny {
            Some(r) => Err(plasma_tools::Error::Denied(r)),
            None => {
                self.emit(
                    sid,
                    Lifecycle::ToolStarted(ToolStartedParams {
                        session_id: sid.to_owned(),
                        run_id: Some(turn_id.to_owned()),
                        agent_id: None,
                        call: observed(&call, &input),
                    }),
                );
                plasma_tools::run("shell", input.clone(), ctx).await
            }
        };
        self.emit(sid, tool_finished(sid, turn_id, &call, &input, &res));
        skill_output(cmd, res)
    }
}

impl Kernel {
    /// The definition a subagent session runs under. An agent type that is no
    /// longer defined is an error: running it would drop its tool limits. When
    /// a plugin list could not be read the type may only be missing for now,
    /// and the error is one to retry.
    fn session_agent<'a>(
        &self,
        defs: &'a [agent::Def],
        s: &Session,
    ) -> Result<Option<&'a agent::Def>> {
        let Some(name) = s.parent_id.as_ref().and(s.agent.as_deref()) else {
            return Ok(None);
        };
        match agent::find(defs, name) {
            Some(d) => Ok(Some(d)),
            None if self.index(Path::new(&s.directory)).incomplete => {
                Err(Error::Unavailable(format!(
                    "agent type `{name}` is unavailable: a plugin list could not be read just now; try again"
                )))
            }
            None => Err(Error::Agent(format!(
                "agent type `{name}` is not defined, so its tool limits cannot apply; define it again or start a new session"
            ))),
        }
    }
}

const NOT_ALLOWED: &str = "not allowed, and a skill's inline command never asks: allow it with a permission rule or the skill's allowed-tools";

/// The output of an inline command of a skill. It must exit 0, or 1 for a
/// command that uses 1 for "nothing found"; anything else, a refusal or a
/// timeout fails the whole skill. The failure is public, so it names the exit
/// status and never the command's output.
fn skill_output(cmd: &str, res: ToolRes) -> std::result::Result<String, String> {
    let failed = |why: &str| format!("Shell command failed for pattern !`{cmd}`: {why}");
    let o = res.map_err(|e| match e {
        plasma_tools::Error::Timeout(d, _) => {
            failed(&format!("timed out after {}ms", d.as_millis()))
        }
        e => failed(&e.to_string()),
    })?;
    match o.exit {
        Some(0) => Ok(command_output(&o.text)),
        Some(1) if finds_nothing(cmd) => Ok(command_output(&o.text)),
        _ => Err(failed(
            o.text
                .rsplit('\n')
                .next()
                .filter(|l| l.starts_with("Exit code: "))
                .unwrap_or("Exit code: unknown"),
        )),
    }
}

/// A shell call's text without its closing `Exit code:` line.
fn command_output(text: &str) -> String {
    let (body, last) = text.rsplit_once('\n').unwrap_or(("", text));
    if last.starts_with("Exit code: ") {
        body.trim_end().to_owned()
    } else {
        text.trim_end().to_owned()
    }
}

/// Whether the last command of `cmd` is one that exits 1 when it finds
/// nothing or a difference: `grep`, `find`, `diff` and `git diff`.
fn finds_nothing(cmd: &str) -> bool {
    let last = cmd
        .rsplit(['|', ';', '&', '\n'])
        .map(str::trim)
        .find(|p| !p.is_empty())
        .unwrap_or_default();
    let mut words = last
        .split_whitespace()
        .skip_while(|w| w.contains('=') && !w.starts_with('-'));
    match words.next() {
        Some("grep" | "egrep" | "fgrep" | "find" | "diff") => true,
        Some("git") => words.find(|w| !w.starts_with('-')) == Some("diff"),
        _ => false,
    }
}

fn options() -> Vec<PermissionOption> {
    let opt = |id: &str, label: &str, decision| PermissionOption {
        id: id.into(),
        label: label.into(),
        decision,
        scope: Some(PermissionOptionScope::Once),
    };
    vec![
        opt("allow", "Allow", PermissionOptionDecision::Allow),
        opt("deny", "Deny", PermissionOptionDecision::Deny),
    ]
}

fn question(q: &Value) -> Interaction {
    Interaction::Question {
        message: q.get("questions").unwrap_or(q).to_string(),
    }
}

fn observed(c: &Call, input: &Value) -> ObservedToolCall {
    ObservedToolCall {
        id: Some(c.id.clone()),
        name: c.name.clone(),
        arguments: Some(input.clone()),
    }
}

fn tool_finished(sid: &str, turn_id: &str, c: &Call, input: &Value, res: &ToolRes) -> Lifecycle {
    let outcome = match res {
        Ok(o) => match shell_failure(&c.name, o) {
            Some(message) => ToolCompletion::Failed {
                error: Some(Failure {
                    message,
                    code: None,
                }),
                output: None,
            },
            None => ToolCompletion::Succeeded { output: None },
        },
        Err(plasma_tools::Error::Denied(r)) => ToolCompletion::Denied {
            reason: Some(r.clone()),
        },
        Err(plasma_tools::Error::Cancelled) => ToolCompletion::Cancelled {
            reason: None,
            output: None,
        },
        Err(e) => ToolCompletion::Failed {
            error: Some(Failure {
                message: e.to_string(),
                code: None,
            }),
            output: None,
        },
    };
    Lifecycle::ToolFinished(ToolFinishedParams {
        session_id: sid.to_owned(),
        run_id: Some(turn_id.to_owned()),
        agent_id: None,
        call: observed(c, input),
        outcome,
    })
}

fn model_finished(
    sid: &str,
    turn_id: &str,
    mid: &str,
    model: &str,
    acc: &Acc,
    end: &End,
) -> Lifecycle {
    let outcome = match end {
        End::Done(_) => {
            let calls: Vec<ProposedToolCall> = acc
                .calls
                .iter()
                .map(|c| ProposedToolCall {
                    id: Some(c.id.clone()),
                    name: c.name.clone(),
                    arguments: c.input(),
                })
                .collect();
            let content = if acc.text.is_empty() {
                Vec::new()
            } else {
                vec![ContentBlock::Text {
                    text: acc.text.clone(),
                }]
            };
            ModelCompletion::Succeeded {
                output: Some(ModelOutput {
                    content,
                    structured_content: None,
                    calls: (!calls.is_empty()).then_some(calls),
                }),
            }
        }
        End::Failed(e) => {
            let cause = FailureCause::from(e);
            ModelCompletion::Failed {
                error: Some(Failure {
                    message: cause.message,
                    code: cause.status.map(|status| status.to_string()),
                }),
                output: None,
            }
        }
        End::Cancelled => ModelCompletion::Cancelled {
            reason: Some("interrupted".into()),
            output: None,
        },
    };
    Lifecycle::ModelFinished(ModelFinishedParams {
        session_id: sid.to_owned(),
        run_id: Some(turn_id.to_owned()),
        agent_id: None,
        model: Some(model_ref(model)),
        model_call_id: Some(mid.to_owned()),
        outcome,
        usage: acc.usage.map(|u| aclp::events::Usage {
            input_tokens: Some(u.input.into()),
            output_tokens: Some(u.output.into()),
            cached_input_tokens: Some(u.cache_read.into()),
        }),
    })
}

/// Arguments that are not a JSON object fail the call instead of running it.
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

fn add_usage(a: Option<Usage>, b: Usage) -> Usage {
    let a = a.unwrap_or_default();
    Usage {
        input: a.input + b.input,
        output: a.output + b.output,
        cache_read: a.cache_read + b.cache_read,
        cache_write: a.cache_write + b.cache_write,
        reasoning: a.reasoning + b.reasoning,
    }
}

pub(crate) fn usage_json(u: &Usage) -> Value {
    json!({
        "input": u.input,
        "output": u.output,
        "cache_read": u.cache_read,
        "cache_write": u.cache_write,
        "reasoning": u.reasoning,
    })
}

pub(crate) fn part(sid: &str, mid: &str, pid: &str, k: &str, data: Value) -> NewEvent {
    ev(
        sid,
        kind::MESSAGE_PART_UPDATED,
        json!({ "message_id": mid, "id": pid, "kind": k, "data": data }),
    )
}

fn shell_failure(name: &str, o: &Output) -> Option<String> {
    if !matches!(name, "shell" | "bash") {
        return None;
    }
    if let Some(signal) = o.metadata["signal"].as_i64() {
        return Some(format!("killed by signal {signal}"));
    }
    o.exit
        .filter(|&code| code != 0)
        .map(|code| format!("exit {code}"))
}

fn tool_output_part(sid: &str, mid: &str, c: &Call, input: &Value, o: &Output) -> NewEvent {
    let status = if shell_failure(&c.name, o).is_some() {
        "error"
    } else {
        "completed"
    };
    let mut done = tool_part(sid, mid, c, input, status, Some(&o.text));
    done.data["data"]["metadata"] = o.metadata.clone();
    done.data["data"]["exit"] = json!(o.exit);
    done.data["data"]["patch"] = json!(o.change.as_ref().map(Change::patch));
    if let Some((p, t)) = &o.file {
        done.data["data"]["file"] = json!({ "path": p.to_string_lossy(), "mtime": t });
    }
    done
}

/// A failed call. The tool's own typed facts, a timeout or a cancel, ride in
/// `metadata` so no client has to read them from the message text.
fn tool_error_part(
    sid: &str,
    mid: &str,
    c: &Call,
    input: &Value,
    text: &str,
    e: &plasma_tools::Error,
) -> NewEvent {
    let mut done = tool_part(sid, mid, c, input, "error", Some(text));
    let metadata = e.metadata();
    if !metadata.is_null() {
        done.data["data"]["metadata"] = metadata;
    }
    done
}

fn tool_part(
    sid: &str,
    mid: &str,
    c: &Call,
    input: &Value,
    status: &str,
    output: Option<&str>,
) -> NewEvent {
    let mut data = json!({ "call_id": c.id, "name": c.name, "input": input, "status": status, "output": output });
    if let Some(extra) = &c.extra {
        data["extra"] = extra.clone();
    }
    part(sid, mid, &format!("tool:{}", c.id), "tool", data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(session: &str, kind: &'static str, data: Value) -> Signal {
        Signal::Live {
            after: 0,
            session_id: session.into(),
            kind,
            data,
        }
    }

    #[test]
    fn an_unrecorded_turn_fails_only_the_wait_that_follows_it() {
        let sig = live(
            "child",
            UNRECORDED,
            json!({ "turn_id": "t1", "request_id": "r1", "error": "disk full" }),
        );
        let msg = unrecorded(&sig, "child", None, Some("r1")).unwrap_or_default();
        assert!(msg.contains("could not be recorded") && msg.contains("disk full"));
        assert!(unrecorded(&sig, "child", Some("t1"), Some("other")).is_some());
        assert!(unrecorded(&sig, "child", None, Some("r2")).is_none());
        assert!(unrecorded(&sig, "child", None, None).is_none());
        assert!(unrecorded(&sig, "child", Some("t2"), Some("r1")).is_none());
        assert!(unrecorded(&sig, "other", None, Some("r1")).is_none());
        let unnamed = live(
            "child",
            UNRECORDED,
            json!({ "turn_id": "t3", "request_id": null }),
        );
        assert!(unrecorded(&unnamed, "child", None, None).is_some());
        assert!(unrecorded(&unnamed, "child", None, Some("r1")).is_none());
    }

    #[derive(Debug, Default)]
    struct StopOnSecond {
        kernel: std::sync::Mutex<Option<Kernel>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl crate::Hook for StopOnSecond {
        fn actor(&self) -> &str {
            "stop-on-second"
        }
        fn revision(&self) -> &str {
            "1"
        }
        fn delivery(&self, method: &str) -> Option<crate::Delivery> {
            (method == "input.submitted").then_some(crate::Delivery::Request)
        }
        fn call<'a>(
            &'a self,
            _: &'a crate::Lifecycle,
        ) -> futures_util::future::BoxFuture<'a, std::result::Result<crate::hooks::Outcome, String>>
        {
            Box::pin(async move {
                let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let k = self
                    .kernel
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                if let (1, Some(k)) = (n, k) {
                    k.shutdown().await;
                }
                Ok(crate::hooks::Outcome::Noop)
            })
        }
    }

    #[tokio::test]
    async fn a_failed_steer_write_keeps_the_unwritten_jobs_queued()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let hook = Arc::new(StopOnSecond::default());
        let mut cfg = crate::Config::new(Vec::new(), dir.path().join("creds"));
        cfg.hooks.push(hook.clone());
        let k = Kernel::open(dir.path(), cfg)?;
        *hook
            .kernel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(k.clone());
        let sid = k
            .create(crate::NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let job = |r: &str| Job {
            request_id: Some(r.into()),
            text: Some(r.into()),
            steer: true,
            ..Job::default()
        };
        k.runs().entry(sid.clone()).or_default().queue =
            ["a", "b", "c"].into_iter().map(job).collect();
        assert!(k.steer(&sid, "turn").await.is_err());
        let left: Vec<Option<String>> = k
            .runs()
            .get(&sid)
            .map(|r| r.queue.iter().map(|j| j.request_id.clone()).collect())
            .unwrap_or_default();
        assert_eq!(left, [Some("b".into()), Some("c".into())]);
        Ok(())
    }

    fn mcp_seen(
        k: &Kernel,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, plasma_mcp::Catalog>> {
        k.inner
            .mcp_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    async fn leftovers(k: &Kernel, sid: &str) -> (bool, bool, bool) {
        let seen = mcp_seen(k).contains_key(sid);
        (
            k.runs().contains_key(sid),
            seen,
            k.notes().contains_key(sid),
        )
    }

    #[tokio::test]
    async fn a_subagent_leaves_no_per_session_state_after_its_turn_or_deletion()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            crate::Config::new(Vec::new(), dir.path().join("creds")),
        )?;
        let new = |parent_id| crate::NewSession {
            directory: dir.path().display().to_string(),
            parent_id,
            ..Default::default()
        };
        let parent = k.create(new(None)).await?;
        let child = k.create(new(Some(parent.clone()))).await?;
        let seed = |sid: &str| {
            mcp_seen(&k).insert(sid.to_owned(), plasma_mcp::Catalog::new());
            k.notes().entry(sid.to_owned()).or_default();
        };
        seed(&parent);
        seed(&child);
        k.shell(&parent, "printf parent").await?;
        k.shell(&child, "printf child").await?;
        tokio::time::timeout(Duration::from_secs(5), async {
            while k.runs().contains_key(&child) {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        assert_eq!(leftovers(&k, &child).await, (false, false, false));
        assert_eq!(
            leftovers(&k, &parent).await,
            (true, true, true),
            "a top-level session keeps its state between turns"
        );

        seed(&child);
        k.delete(&child).await?;
        assert_eq!(leftovers(&k, &child).await, (false, false, false));
        k.delete(&parent).await?;
        assert_eq!(leftovers(&k, &parent).await, (false, false, false));
        k.shutdown().await;
        Ok(())
    }

    #[test]
    fn only_the_unrecorded_signal_counts() {
        let other = live("child", "part.delta", json!({ "turn_id": "t1" }));
        assert!(unrecorded(&other, "child", Some("t1"), None).is_none());
    }
}
