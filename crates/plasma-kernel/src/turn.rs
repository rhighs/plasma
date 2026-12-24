use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use plasma_provider::{
    Delta, Error as ProviderError, Finish, ModelRequest, Part, Provider, Tool, Usage,
};
use plasma_store::{NewEvent, Session};
use plasma_tools::{Change, Chunk, Ctx, Output, Reply, Request, Stream};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::{
    AgentSpec, Error, Invocation, Job, Kernel, Pending, Resolved, Result, Signal, agent, compact,
    ev, history, id, kind, prompt, skill, skills,
};

use crate::step::retry_limit;

pub(crate) const MAX_SUBAGENT_STEPS: u32 = 200;

const PARALLEL: usize = 10;

const CONTINUATIONS: u32 = 3;

const CONTINUE: &str =
    "Output limit reached. Continue exactly where you stopped; do not repeat or recap.";

const THINKING_DROPPED: &str = "The provider rejected the earlier thinking in this session, so it is no longer sent. Messages, tool calls and results are unchanged.";

pub(crate) async fn drive(k: Kernel, sid: String) {
    let _session_lock = plasma_store::Store::claim_session_at(&k.inner.dir, &sid)
        .ok()
        .flatten();
    loop {
        let next = {
            let _lock = k.goal_lock(&sid).await;
            let mut runs = k.runs();
            let Some(run) = runs.get_mut(&sid) else {
                return;
            };
            if run.deleting {
                return;
            }
            let Some(job) = run.queue.pop_front() else {
                run.task = None;
                run.active_request_id = None;
                drop(runs);
                k.release(&sid);
                return;
            };
            if job.steer_only {
                Err(job.request_id)
            } else {
                let cancel = CancellationToken::new();
                run.cancel = Some(cancel.clone());
                run.interrupted_by_user = false;
                run.model = None;
                run.compact_requested = false;
                run.active_request_id = job.request_id.clone();
                Ok((job, cancel, run.goal_generation))
            }
        };
        let (mut job, cancel, goal_generation) = match next {
            Ok(pair) => pair,
            Err(rid) => {
                if let Some(rid) = rid {
                    let _ = k
                        .append(vec![ev(
                            &sid,
                            kind::PROMPT_CANCELLED,
                            json!({ "request_id": rid }),
                        )])
                        .await;
                }
                continue;
            }
        };
        let turn_id = if job.shell.is_none() && job.compact.is_none() {
            id("turn")
        } else {
            String::new()
        };
        let started = Instant::now();
        log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "turn.start", "turn_id": turn_id}));
        let done = job.done.take();
        let report_shell_error = (k.inner.sandbox.is_some() && job.shell.is_some())
            || job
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
        let drives_goal = job.drives_goal();
        let mut recorded = Recorded::default();
        let mut out = match k.turn(&sid, &turn_id, job, &cancel, &mut recorded).await {
            Ok(o) => o,
            Err(e) if report_shell_error => {
                ack = Err(e);
                Outcome::default()
            }
            Err(e) => {
                k.error(&sid, &FailureCause::from(&e).message);
                if !turn_id.is_empty() {
                    k.end_failed(&sid, &turn_id, rid.as_deref(), &e, &recorded)
                        .await;
                    Outcome {
                        reason: "failed",
                        ..Outcome::default()
                    }
                } else {
                    Outcome::default()
                }
            }
        };
        log::info!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "turn.finish", "turn_id": turn_id, "reason": out.reason, "elapsed_ms": started.elapsed().as_millis()}));
        if let Some(run) = k.runs().get_mut(&sid) {
            run.cancel = None;
            run.model = None;
            run.compact_requested = false;
            run.active_request_id = None;
        }
        out.cont = cont;
        if drives_goal
            && !out.reason.is_empty()
            && let Err(e) = k.goal_step(&sid, goal_generation, &out).await
        {
            k.error(&sid, &e.to_string());
        }
        if let Some(d) = done {
            let _ = d.send(ack);
        }
    }
}

#[derive(Default)]
pub(crate) struct Recorded {
    started: bool,
    finished: bool,
}

pub(crate) const UNRECORDED: &str = "turn.unrecorded";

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

const END_TRIES: u32 = 6;
const END_WAIT: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(crate) struct Outcome {
    pub reason: &'static str,
    pub text: String,
    pub calls: usize,
    pub cont: bool,
}

#[derive(serde::Serialize)]
pub(crate) struct FailureCause {
    r#type: &'static str,
    pub(crate) message: String,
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
            ProviderError::Http { status, .. } if error.context_overflow() => (
                "the conversation is too long for this model's context window, even after compacting".into(),
                Some(*status),
            ),
            ProviderError::Http { status, .. } => {
                let code = error.code().map(|c| format!(" ({c})")).unwrap_or_default();
                (
                    format!("provider returned HTTP {status}{code}"),
                    Some(*status),
                )
            }
            ProviderError::Transport(_) => ("provider transport failed".into(), None),
            ProviderError::Request(_) => ("provider request is invalid".into(), None),
            ProviderError::Auth(_) => (error.to_string(), None),
            ProviderError::Config { .. } => ("invalid provider configuration".into(), None),
            ProviderError::Decode(_) => ("malformed provider stream".into(), None),
            ProviderError::Provider(_) => ("provider rejected the request".into(), None),
            ProviderError::Overloaded(_) => ("provider is overloaded".into(), None),
            ProviderError::MissingKey { .. }
            | ProviderError::Timeout(_)
            | ProviderError::Truncated
            | ProviderError::Refused(_)
            | ProviderError::PlanLimit(_) => (error.to_string(), None),
        };
        Self {
            r#type: "provider",
            message,
            retryable: error.retryable(),
            status,
        }
    }
}

use crate::step::{Call, End, Step as Acc};

type ToolRes = std::result::Result<Output, plasma_tools::Error>;

struct ToolCall {
    id: Option<String>,
    name: String,
    arguments: Value,
}

struct Owner {
    sid: String,
    turn_id: String,
    call: ToolCall,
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
        if let Some((cmd, background)) = &job.shell {
            return self
                .run_shell(sid, cmd, *background, cancel)
                .await
                .map(|()| Outcome::default());
        }
        if let Some(cid) = &job.compact {
            return self
                .compact_turn(
                    sid,
                    cid,
                    job.request_id.as_deref(),
                    job.acp_prompt.as_ref(),
                    cancel,
                )
                .await
                .map(|()| Outcome::default());
        }
        let mut evs = self.user_message(sid, turn_id, &job, "nextTurn")?;
        let start = json!({ "turn_id": turn_id, "request_id": job.request_id });
        evs.push(ev(sid, kind::TURN_STARTED, start));
        evs.push(ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "status": "running", "claim": { "epoch": self.inner.epoch, "turn_id": turn_id } }),
        ));
        if self.append(evs).await?.is_empty() {
            return Ok(Outcome::default());
        }
        recorded.started = true;
        self.clear_activity(sid);
        if let Some(text) = job.text.as_deref()
            && job.command.is_none()
            && job.agent.is_none()
        {
            let ask: String = text.chars().take(400).collect();
            self.note_activity(sid, format!("user request: {ask}"));
        }
        let mut out = Outcome::default();
        let res = match (&job.command, &job.agent, &job.text) {
            (Some(c), _, _) => self.invoke(sid, turn_id, c, cancel, &mut out).await,
            (None, Some(a), Some(t)) => self.mentioned_agent(sid, turn_id, a, t, cancel).await,
            _ => self.steps(sid, turn_id, cancel, &mut out).await,
        };
        let (reason, err) = match res {
            Ok(r) => (r, None),
            Err(e) => ("failed", Some(e)),
        };
        let by_user = self.finish_interrupt(sid);
        self.clear_activity(sid);
        let mut done = json!({
            "turn_id": turn_id,
            "request_id": job.request_id,
            "reason": reason,
        });
        if reason == "interrupted" {
            if by_user {
                done["by"] = json!("user");
            }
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
        if let Err(e) = self.finish_inputs(sid, turn_id).await {
            self.error(sid, &e.to_string());
        }
        self.append_ending(vec![
            ev(sid, kind::TURN_FINISHED, done),
            ev(sid, kind::SESSION_UPDATED, json!({ "status": "idle" })),
        ])
        .await?;
        recorded.finished = true;
        if let Some(e) = err {
            return Err(e);
        }
        out.reason = reason;
        Ok(out)
    }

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
        self.clear_activity(sid);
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
                json!({ "turn_id": turn_id, "request_id": rid, "reason": "failed", "error": cause.message, "retryable": cause.retryable, "cause": cause }),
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

    pub(crate) async fn append_ending(&self, evs: Vec<NewEvent>) -> Result<()> {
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

    fn user_message(
        &self,
        sid: &str,
        turn_id: &str,
        job: &Job,
        delivery: &str,
    ) -> Result<Vec<NewEvent>> {
        let mut evs = Vec::new();
        let Some(text) = &job.text else {
            return Ok(evs);
        };
        let mid = id("msg");
        let mut created = json!({ "id": mid, "role": "user", "request_id": job.request_id });
        if let Some(blocks) = &job.acp_prompt {
            created["acp_prompt"] = blocks.clone();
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
            let receipt = json!({
                "request_id": rid,
                "messageID": mid,
                "turnID": turn_id,
                "state": "delivered",
                "actualDelivery": delivery,
            });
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
        evs.extend(job.images.iter().enumerate().map(|(i, img)| {
            part(
                sid,
                &mid,
                &format!("image:{i}"),
                "image",
                json!({ "media_type": img.media_type, "data": img.data }),
            )
        }));
        if job.synthetic.is_none() && self.session(sid)?.title.is_empty() {
            let title: String = text
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or_default()
                .trim()
                .chars()
                .take(60)
                .collect();
            if !title.is_empty() {
                evs.push(ev(sid, kind::SESSION_UPDATED, json!({ "title": title })));
            }
        }
        Ok(evs)
    }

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
            let loaded = idx
                .find(&c.name)
                .filter(|k| k.user)
                .ok_or_else(|| format!("no skill named {}", c.name))?;
            self.apply_for_turn(sid, loaded);
            let vars = skill::Vars {
                session: sid,
                project: &s.directory,
            };
            let mut outs = Vec::new();
            for cmd in skills::commands(&c.name, &c.args, &idx.skills, &vars)? {
                let ctx = self.quiet(Path::new(&s.directory), cancel);
                outs.push(self.skill_shell(sid, &ctx, &cmd).await?);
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
        let text = if self.skill_in_history(sid, &c.name, &text).await? {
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

    async fn skill_in_history(&self, sid: &str, name: &str, text: &str) -> Result<bool> {
        let sid = sid.to_owned();
        let name = name.to_owned();
        let text = text.to_owned();
        self.query(move |r| {
            let msgs = r.messages(&sid)?.val;
            Ok(msgs.iter().any(|m| {
                m.data["metadata"]["source"] == "skill"
                    && m.data["metadata"]["name"] == name
                    && m.parts
                        .iter()
                        .any(|p| p.kind == "text" && p.data["text"] == text)
            }))
        })
        .await
    }

    fn quiet(&self, root: &Path, cancel: &CancellationToken) -> Ctx {
        Ctx {
            root: root.to_owned(),
            cwd: root.to_owned(),
            cancel: cancel.clone(),
            ask: Arc::new(|_| -> Pin<Box<dyn Future<Output = Reply> + Send>> {
                Box::pin(async { Reply::Cancel })
            }),
            out: None,
            read: None,
            confine_writes: false,
            web: Arc::clone(&self.inner.cfg.web),
        }
    }

    async fn skill_tool(&self, sid: &str, input: &Value, ctx: &Ctx) -> ToolRes {
        let name = input.get("name").and_then(Value::as_str).unwrap_or("");
        let args = input.get("arguments").and_then(Value::as_str).unwrap_or("");
        let fail = |e: String| plasma_tools::Error::Failed(e);
        let s = self.session(sid).map_err(|e| fail(e.to_string()))?;
        self.warm_index(Path::new(&s.directory)).await;
        let idx = self.skills(Path::new(&s.directory));
        let models = self.skill_settings().model;
        let loaded = idx
            .find(name)
            .filter(|k| models && idx.loadable().any(|l| l.name == k.name))
            .ok_or_else(|| fail(format!("no skill named {name} for the model")))?;
        self.apply_for_turn(sid, loaded);
        let vars = skill::Vars {
            session: sid,
            project: &s.directory,
        };
        let mut outs = Vec::new();
        for cmd in skills::commands(name, args, &idx.skills, &vars).map_err(fail)? {
            let quiet = self.quiet(&ctx.cwd, &ctx.cancel);
            outs.push(self.skill_shell(sid, &quiet, &cmd).await.map_err(fail)?);
        }
        let text = skills::fill(name, args, &idx.skills, &vars, outs).map_err(fail)?;
        Ok(Output {
            text,
            ..Output::default()
        })
    }

    async fn steer(&self, sid: &str, turn_id: &str) -> Result<bool> {
        let jobs: VecDeque<Job> = {
            let mut runs = self.runs();
            let Some(run) = runs.get_mut(sid) else {
                return Ok(false);
            };
            let (steer, keep) = std::mem::take(&mut run.queue)
                .into_iter()
                .partition(|j| j.steer);
            run.queue = keep;
            steer
        };
        for (i, j) in jobs.iter().enumerate() {
            #[cfg(test)]
            if let Ok(Some(k)) =
                tests::SHUTDOWN_ON_SECOND_STEER.try_with(|k| (i == 1).then(|| k.clone()))
            {
                k.shutdown().await;
            }
            let wrote = async {
                let evs = self.user_message(sid, turn_id, j, "steer")?;
                self.append(evs).await?;
                Ok::<_, Error>(())
            }
            .await;
            if let Err(e) = wrote {
                if let Some(run) = self.runs().get_mut(sid) {
                    for j in jobs.into_iter().skip(i).rev() {
                        run.queue.push_front(j);
                    }
                }
                return Err(e);
            }
        }
        Ok(!jobs.is_empty())
    }

    async fn stamps(&self, sid: &str) -> Result<BTreeMap<PathBuf, u64>> {
        let sid = sid.to_owned();
        self.query(move |r| Ok(r.stamps(&sid)?)).await
    }

    async fn remind(&self, sid: &str, turn_id: &str, root: &Path) -> Result<()> {
        if self.inner.sandbox.is_some() {
            return Ok(());
        }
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
        self.append(synthetic_msg(sid, turn_id, "mcp:0", &text))
            .await?;
        Ok(())
    }

    pub(crate) async fn date_note(&self, sid: &str, turn_id: &str) -> Result<()> {
        let today = prompt::day((self.inner.cfg.clock)());
        let started_today = prompt::day(self.session(sid)?.created) == today;
        let text = format!("Today's date is now {today}.");
        let stated = {
            let sid = sid.to_owned();
            self.query(move |r| Ok(history::last_date(&r.messages_since_compaction(&sid)?.val)))
                .await?
        };
        if stated.map_or(started_today, |s| s == text) {
            return Ok(());
        }
        self.append(synthetic_msg(sid, turn_id, history::DATE, &text))
            .await?;
        Ok(())
    }

    fn skill_budget(&self, s: &Session) -> usize {
        let window = s
            .model
            .as_deref()
            .and_then(|m| self.describe_model(m).ok())
            .and_then(|m| m.provider.spec(&m.id).context)
            .map_or(200_000, u64::from);
        usize::try_from(window / 25).unwrap_or(usize::MAX)
    }

    pub(crate) fn prefix(&self, s0: &Session) -> Result<(String, Vec<Tool>)> {
        let sandbox = self.inner.sandbox.is_some();
        let defs = self.agent_defs(Path::new(&s0.directory));
        let def = self.session_agent(&defs, s0)?;
        let allows = |n: &str| def.is_none_or(|d| d.allows(n));
        let specs = if sandbox {
            plasma_tools::docker_tools::specs()
        } else {
            plasma_tools::all_with(&self.inner.cfg.web)
        };
        let mut tools: Vec<Tool> = specs
            .into_iter()
            .filter(|t| allows(t.name))
            .map(|t| Tool {
                name: t.name.to_owned(),
                description: t.description.to_owned(),
                schema: t.schema,
            })
            .collect();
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
        if s0.parent_id.is_none() && !self.inner.cfg.docker_child && allows(agent::NAME) {
            let (description, schema) = agent::spec();
            tools.push(Tool {
                name: agent::NAME.to_owned(),
                description,
                schema,
            });
        }
        if sandbox {
            return Ok((prompt::sandbox(&prompt::day(s0.created)), tools));
        }
        if allows(crate::board::NAME) {
            tools.push(crate::board::spec());
        }
        if allows(crate::todo::NAME) {
            tools.push(crate::todo::spec());
        }
        if self.default_image_model(Some(s0)).is_some() && allows(crate::image::NAME) {
            tools.push(crate::image::spec());
        }
        let models = self.skill_settings().model;
        if models && allows(skills::TOOL) {
            let idx = self.skills(Path::new(&s0.directory));
            let mut listed = idx.loadable().peekable();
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
                let env = prompt::Env {
                    date: prompt::day(s0.created),
                    ..prompt::Env::detect(Path::new(&s0.directory)).map_err(Error::Config)?
                };
                let mut p = prompt::build(&env);
                if let Some(d) = def.filter(|d| !d.prompt.is_empty()) {
                    p.push_str("\n\n");
                    p.push_str(&d.prompt);
                }
                p
            }
        };
        for (server, text) in self.inner.mcp.instructions() {
            let owned = format!("{}{server}__", plasma_mcp::PREFIX);
            if tools.iter().any(|t| t.name.starts_with(&owned)) {
                system.push_str(&format!("\n\nMCP server {server} instructions:\n{text}"));
            }
        }
        Ok((system, tools))
    }

    async fn prepare_turn_prefix(
        &self,
        sid: &str,
        turn_id: &str,
    ) -> Result<(String, Vec<Tool>, PathBuf)> {
        let s0 = self.session(sid)?;
        self.inner.mcp.ensure_started();
        let first = !self
            .inner
            .mcp_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(sid);
        let wait = if first {
            self.inner.cfg.mcp_first_wait
        } else {
            self.inner.cfg.mcp_wait
        };
        self.inner.mcp.settled(wait).await;
        self.mcp_note(sid, turn_id).await?;
        self.date_note(sid, turn_id).await?;
        for (server, error) in self.inner.mcp.take_failures() {
            self.live(
                sid,
                kind::MCP_FAILED,
                json!({ "server": server, "error": error }),
            );
        }
        if let Some(staging) = self.sandbox_directory() {
            let (system, tools) = self.prefix(&s0)?;
            return Ok((system, tools, staging.to_owned()));
        }
        self.warm_index(Path::new(&s0.directory)).await;
        let (system, tools) = self.prefix(&s0)?;
        let shown =
            std::fs::canonicalize(&s0.directory).unwrap_or_else(|_| PathBuf::from(&s0.directory));
        Ok((system, tools, shown))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal step helper threads turn identifiers and resolved model request"
    )]
    pub(crate) async fn stream_step_with_retry(
        &self,
        sid: &str,
        turn_id: &str,
        step: u32,
        mid: &str,
        m: &Resolved,
        req: &ModelRequest,
        live: bool,
        cancel: &CancellationToken,
    ) -> Result<(Acc, End, StepUsage)> {
        let mut tries = 0;
        let mut attempts: Vec<Usage> = Vec::new();
        let (acc, end) = loop {
            self.append(vec![ev(
                sid,
                "step.provider.started",
                json!({"message_id": mid}),
            )])
            .await?;
            let attempt_started = Instant::now();
            let (mut acc, end) = self.call(sid, mid, m, req, live, cancel).await;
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
            let Some(wait) = crate::step::retry_wait(e, tries) else {
                break (acc, end);
            };
            tries += 1;
            attempts.extend(acc.usage.take());
            log::info!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.retry", "turn_id": turn_id, "step": step, "attempt": tries, "wait_ms": wait.as_millis()}));
            self.clear_activity(sid);
            let wait_ms = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
            self.append(vec![ev(
                sid,
                kind::STEP_RETRYING,
                json!({
                    "model_call_id": mid,
                    "attempt": tries,
                    "of": retry_limit(e),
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
                break (Acc::default(), End::Cancelled);
            }
        };
        let retried = attempts.iter().copied().reduce(add_usage);
        attempts.extend(acc.usage);
        let usage = StepUsage {
            current: acc.usage,
            retried,
            cost: attempts_cost(&m.provider, &m.id, &attempts),
        };
        Ok((acc, end, usage))
    }

    async fn record_step_parts(
        &self,
        sid: &str,
        mid: &str,
        acc: &Acc,
        calls: &[(&Call, Value)],
        end: &End,
    ) -> Result<()> {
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
                    Part::ReasoningDetails(d) => json!({ "details": d }),
                    _ => return None,
                };
                let id = if i == 0 {
                    "reasoning".to_owned()
                } else {
                    format!("reasoning-{i}")
                };
                Some(part(sid, mid, &id, "reasoning", data))
            })
            .collect();
        if !acc.text.is_empty() {
            let mut data = json!({ "text": acc.text });
            if let Some(phase) = &acc.phase {
                data["phase"] = json!(phase);
            }
            parts.push(part(sid, mid, "text", "text", data));
        }
        match end {
            End::Cancelled => {
                parts.extend(calls.iter().map(|(c, input)| {
                    tool_error_part(
                        sid,
                        mid,
                        c,
                        input,
                        "interrupted",
                        &plasma_tools::Error::Cancelled,
                    )
                }));
            }
            End::Failed(e) => {
                let msg = FailureCause::from(e).message;
                let err = plasma_tools::Error::Failed(msg.clone());
                parts.extend(
                    calls
                        .iter()
                        .map(|(c, input)| tool_error_part(sid, mid, c, input, &msg, &err)),
                );
            }
            End::Done(_) => {
                parts.extend(
                    calls
                        .iter()
                        .map(|(c, input)| tool_part(sid, mid, c, input, "pending", None)),
                );
            }
        }
        if !parts.is_empty() {
            self.append(parts).await?;
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal tool batch helper threads step context and cancellation token"
    )]
    async fn run_tool_batches(
        &self,
        sid: &str,
        turn_id: &str,
        step: u32,
        mid: &str,
        directory: &str,
        tools: &[Tool],
        finish: &Finish,
        calls: &[(&Call, Value)],
        usage: StepUsage,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let root = PathBuf::from(directory);
        let asks = calls.iter().any(|(c, input)| {
            c.name == "question" && input.get("blocking").and_then(Value::as_bool) != Some(false)
        });
        let exec = async |c: &Call, input: &Value| -> Result<(Value, ToolRes)> {
            let input = input.clone();
            let res = if cancel.is_cancelled() {
                Err(plasma_tools::Error::Cancelled)
            } else if asks && c.name != "question" {
                Err(plasma_tools::Error::Failed(
                    "not run: this reply asked the user a question, so its other actions wait for the answer. Decide again after reading it.".into(),
                ))
            } else if !tools.iter().any(|t| t.name == c.name) {
                Err(plasma_tools::Error::Unknown(c.name.clone()))
            } else if input.is_object() {
                self.append(vec![tool_part(sid, mid, c, &input, "running", None)])
                    .await?;
                let owner = Owner {
                    sid: sid.to_owned(),
                    turn_id: turn_id.to_owned(),
                    call: ToolCall {
                        id: Some(c.id.clone()),
                        name: c.name.clone(),
                        arguments: input.clone(),
                    },
                };
                if c.name == agent::NAME {
                    self.agent_tool(sid, &c.id, &input, cancel).await
                } else {
                    self.run_tool(mid, &root, owner, cancel, None).await
                }
            } else if *finish == Finish::Length || finish.overflowed() {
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
        let together = |n: &str| {
            matches!(n, "read" | "glob" | "grep" | "web_fetch" | "web_search")
                || n == agent::NAME
                || n == crate::board::NAME
                || n == crate::todo::NAME
                || n.starts_with(plasma_mcp::PREFIX)
        };
        let mut batches = calls.chunk_by(|a, b| together(&a.0.name) && together(&b.0.name));
        while let Some(batch) = batches.next() {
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
                let answered = c.name == "question" && res.is_ok();
                let interrupted = cancel.is_cancelled()
                    && !answered
                    && !(self.inner.sandbox.is_some() && res.is_err());
                let mut done = match &res {
                    _ if interrupted => tool_error_part(
                        sid,
                        mid,
                        c,
                        &input,
                        "interrupted",
                        &plasma_tools::Error::Cancelled,
                    ),
                    Ok(o) => tool_output_part(sid, mid, c, &input, o),
                    Err(e) => tool_error_part(sid, mid, c, &input, &e.to_string(), e),
                };
                done.data["data"]["elapsed_ms"] = json!(took.as_millis());
                self.append(vec![done]).await?;
            }
            if cancel.is_cancelled() {
                let rest: Vec<NewEvent> = batches
                    .flatten()
                    .map(|(c, input)| {
                        tool_error_part(
                            sid,
                            mid,
                            c,
                            input,
                            "interrupted",
                            &plasma_tools::Error::Cancelled,
                        )
                    })
                    .collect();
                if !rest.is_empty() {
                    self.append(rest).await?;
                }
                self.aborted(sid, turn_id, step, mid, usage).await?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn session_stats(&self, sid: &str) -> (Option<u64>, f64) {
        let sid = sid.to_owned();
        let Ok(evs) = self
            .query(move |r| {
                Ok(r.aggregate_of(
                    &sid,
                    &[
                        kind::STEP_FINISHED,
                        kind::STEP_FAILED,
                        kind::SESSION_COMPACTED,
                    ],
                )?)
            })
            .await
        else {
            return (None, 0.0);
        };
        let mut last_ctx = None;
        let mut cost = 0.0;
        for e in evs {
            if e.kind == kind::SESSION_COMPACTED {
                last_ctx = None;
                continue;
            }
            cost += e.data.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
            if e.kind == kind::STEP_FAILED || e.data.get("compaction") == Some(&json!(true)) {
                continue;
            }
            if let Some(u) = e
                .data
                .get("context_usage")
                .or_else(|| e.data.get("usage"))
                .filter(|v| v.is_object())
            {
                let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                let total = n("input")
                    .saturating_add(n("cache_read"))
                    .saturating_add(n("cache_write"));
                if total > 0 {
                    last_ctx = Some(total);
                }
            }
        }
        (last_ctx, cost)
    }

    async fn steps(
        &self,
        sid: &str,
        turn_id: &str,
        cancel: &CancellationToken,
        out: &mut Outcome,
    ) -> Result<&'static str> {
        let (system, tools, shown) = self.prepare_turn_prefix(sid, turn_id).await?;
        let is_subagent = self.inner.cfg.docker_child || self.session(sid)?.parent_id.is_some();
        let (mut last_ctx, mut session_cost) = self.session_stats(sid).await;
        let mut continued = 0;
        let mut overflow_compacted = false;
        let mut thinking_dropped = false;
        let mut step: u32 = 0;
        loop {
            step += 1;
            if is_subagent && step > MAX_SUBAGENT_STEPS {
                let e = Error::Agent(format!(
                    "subagent stopped after reaching the {MAX_SUBAGENT_STEPS}-step limit"
                ));
                self.fail(sid, turn_id, step, None, StepUsage::default(), &e)
                    .await?;
                return Err(e);
            }
            self.remind(sid, turn_id, &shown).await?;
            let s = self.session(sid)?;
            let resolved = tokio::select! {
                biased;
                () = cancel.cancelled() => return Ok("interrupted"),
                model = self.model_for(&s) => model,
            };
            let m = match resolved {
                Ok(m) => m,
                Err(e) => {
                    self.fail(sid, turn_id, step, None, StepUsage::default(), &e)
                        .await?;
                    return Err(e);
                }
            };
            let mut req = ModelRequest {
                model: m.id.clone(),
                system: Some(system.clone()),
                messages: Vec::new(),
                tools: tools.clone(),
                max_tokens: None,
                effort: None,
                budget: None,
                clear: compact::clear(&m),
                cache_key: Some(sid.to_owned()),
            };
            m.provider.tune(&mut req, &m.effort);
            let (messages, at, prev_state) = self.history(sid, &m, &req).await?;
            req.messages = messages;
            if cancel.is_cancelled() {
                return Ok("interrupted");
            }
            let state = self
                .runtime_state(
                    sid,
                    is_subagent,
                    step,
                    Path::new(&s.directory),
                    &m,
                    &system,
                    &req.messages,
                    last_ctx,
                    session_cost,
                    prev_state.as_ref(),
                )
                .await;
            let mid = id("msg");
            let mut created = json!({ "id": mid, "role": "assistant", "turn_id": turn_id, "step": step, "model": m.full, "prefix": compact::prefix_id(&req) });
            if let Some(state) = &state {
                created["state"] = json!(state);
                crate::runtime_stats::attach(&mut req.messages, state);
            }
            self.append(vec![
                ev(
                    sid,
                    kind::STEP_STARTED,
                    json!({ "turn_id": turn_id, "step": step, "message_id": mid, "model": m.full }),
                ),
                ev(sid, kind::MESSAGE_CREATED, created),
            ])
            .await?;
            let started = Instant::now();
            log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.start", "turn_id": turn_id, "step": step}));
            if cancel.is_cancelled() {
                self.aborted(sid, turn_id, step, &mid, StepUsage::default())
                    .await?;
                return Ok("interrupted");
            }
            self.consume_inputs(sid, turn_id, &mid).await?;
            let (mut acc, end, usage) = self
                .stream_step_with_retry(sid, turn_id, step, &mid, &m, &req, true, cancel)
                .await?;
            crate::runtime_stats::strip_echo(&mut acc.text);
            let outcome = match &end {
                End::Done(_) => "completed",
                End::Failed(_) => "failed",
                End::Cancelled => "cancelled",
            };
            log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.finish", "turn_id": turn_id, "step": step, "outcome": outcome, "elapsed_ms": started.elapsed().as_millis(), "tool_calls": acc.calls.len(), "input_tokens": acc.usage.map(|u| u.input), "output_tokens": acc.usage.map(|u| u.output)}));
            let calls: Vec<(&Call, Value)> = acc.calls.iter().map(|c| (c, c.input())).collect();
            out.text.clone_from(&acc.text);
            out.calls += calls.len();
            if !calls.is_empty() {
                let said: String = acc.text.chars().take(300).collect();
                let doing: Vec<String> = calls
                    .iter()
                    .take(6)
                    .map(|(c, input)| crate::activity::call_brief(&c.name, input))
                    .collect();
                self.note_activity(sid, format!("{said}\ncalls: {}", doing.join("; ")));
            }
            self.record_step_parts(sid, &mid, &acc, &calls, &end)
                .await?;
            let finish = match end {
                End::Cancelled => {
                    self.aborted(sid, turn_id, step, &mid, usage).await?;
                    return Ok("interrupted");
                }
                End::Failed(e) => {
                    let overflow = e.context_overflow() && !overflow_compacted;
                    let mismatch = e.thinking_mismatch() && !thinking_dropped;
                    let error = Error::Provider(e);
                    self.fail(sid, turn_id, step, Some(&mid), usage, &error)
                        .await?;
                    if mismatch {
                        thinking_dropped = true;
                        self.append(synthetic_msg(
                            sid,
                            turn_id,
                            history::THINKING_DROPPED,
                            THINKING_DROPPED,
                        ))
                        .await?;
                        continue;
                    }
                    if overflow {
                        overflow_compacted = true;
                        log::info!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.overflow_compact", "turn_id": turn_id, "step": step}));
                        if self
                            .compact_overflow(sid, turn_id, &mut step, &m, &req, cancel)
                            .await?
                        {
                            last_ctx = None;
                            session_cost = self.session_stats(sid).await.1;
                            continue;
                        }
                        if cancel.is_cancelled() {
                            return Ok("interrupted");
                        }
                    }
                    return Err(error);
                }
                End::Done(f) => f,
            };
            if self
                .run_tool_batches(
                    sid,
                    turn_id,
                    step,
                    &mid,
                    &s.directory,
                    &tools,
                    &finish,
                    &calls,
                    usage,
                    cancel,
                )
                .await?
            {
                return Ok("interrupted");
            }
            let u = acc.usage;
            if let Some(c) = usage.cost {
                session_cost += c;
            }
            if let Some(u) = u {
                let used = u
                    .input
                    .saturating_add(u.cache_read)
                    .saturating_add(u.cache_write);
                if used > 0 {
                    last_ctx = Some(used);
                }
            }
            let mut data = json!({
                "turn_id": turn_id,
                "step": step,
                "message_id": mid,
                "model": m.full,
                "finish": finish_str(&finish),
                "first_token_ms": acc.first.and_then(|t| u64::try_from(t.duration_since(started).as_millis()).ok()),
            });
            usage.record(&mut data);
            self.append(vec![ev(sid, kind::STEP_FINISHED, data)])
                .await?;
            if finish.overflowed() {
                if overflow_compacted {
                    return Ok("length");
                }
                overflow_compacted = true;
                log::info!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "step.overflow_compact", "turn_id": turn_id, "step": step}));
                if !self
                    .compact_overflow(sid, turn_id, &mut step, &m, &req, cancel)
                    .await?
                {
                    return Ok(if cancel.is_cancelled() {
                        "interrupted"
                    } else {
                        "length"
                    });
                }
                last_ctx = None;
                session_cost = self.session_stats(sid).await.1;
                if calls.is_empty() {
                    self.append(synthetic_msg(sid, turn_id, "text", CONTINUE))
                        .await?;
                }
                continue;
            }
            overflow_compacted = false;
            let compacted = if self.take_compact_request(sid) {
                self.compact_now(sid, turn_id, &mut step, &m, &req, cancel)
                    .await?
            } else if let Some(u) = u {
                self.compact_after(sid, turn_id, &mut step, &m, &req, at, &u, cancel)
                    .await?
            } else {
                false
            };
            if compacted {
                last_ctx = None;
                session_cost = self.session_stats(sid).await.1;
            }
            if cancel.is_cancelled() {
                return Ok("interrupted");
            }
            let steered = self.steer(sid, turn_id).await?;
            if !calls.is_empty() || steered {
                continue;
            }
            if let Finish::Other(reason) = &finish
                && finish.refused()
            {
                return Err(Error::Provider(ProviderError::Refused(reason.clone())));
            }
            if finish != Finish::Length {
                return Ok("stop");
            }
            if continued == CONTINUATIONS {
                return Ok("length");
            }
            continued += 1;
            self.append(synthetic_msg(sid, turn_id, "text", CONTINUE))
                .await?;
        }
    }

    async fn run_tool(
        &self,
        mid: &str,
        cwd: &Path,
        owner: Owner,
        cancel: &CancellationToken,
        operator: Option<bool>,
    ) -> ToolRes {
        if let Some(sb) = &self.inner.sandbox {
            if operator == Some(true) {
                return Err(plasma_tools::Error::Failed(
                    "background shell disabled in Docker sandbox".into(),
                ));
            }
            if owner.call.name.starts_with(plasma_mcp::PREFIX) {
                return self
                    .call_mcp(&owner.call.name, owner.call.arguments, cancel)
                    .await;
            }
            let permit = if owner.call.name == "shell" {
                Some(
                    self.acquire_shell_permit(
                        &owner.sid,
                        mid,
                        owner.call.id.as_deref().unwrap_or_default(),
                        cancel,
                    )
                    .await?,
                )
            } else {
                None
            };
            let run_cancel = cancel.child_token();
            let watcher = permit.as_ref().map(|p| {
                let breach = p.breach_token();
                let target = run_cancel.clone();
                tokio::spawn(async move {
                    breach.cancelled().await;
                    target.cancel();
                })
            });
            let res = plasma_tools::docker_tools::run(
                &sb.runner,
                &owner.call.name,
                owner.call.arguments,
                run_cancel,
            )
            .await;
            if let Some(handle) = watcher {
                handle.abort();
            }
            if !cancel.is_cancelled()
                && let Some(p) = &permit
                && p.is_breached()
            {
                let reason = p
                    .breach_reason()
                    .unwrap_or_else(|| "sandbox exceeded resource budget".into());
                return Err(sandbox_breach_error(reason, &res));
            }
            return res;
        }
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
        let (root, confine_writes) = match self.worktree_root(cwd) {
            Some(wt) => (wt, true),
            None => (cwd.to_owned(), false),
        };
        let ask_cancel = cancel.clone();
        let ask_mid = mid.to_owned();
        let ctx = Ctx {
            root,
            cwd: cwd.to_owned(),
            cancel: cancel.clone(),
            ask: Arc::new(move |req| -> Pin<Box<dyn Future<Output = Reply> + Send>> {
                let (k, owner, cancel) = (k.clone(), Arc::clone(&ask_owner), ask_cancel.clone());
                let mid = ask_mid.clone();
                Box::pin(async move { k.ask(owner, req, cancel, mid).await })
            }),
            out: Some(tx),
            read,
            confine_writes,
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
        let run = self.dispatch(&owner, mid, &ctx, operator);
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

    async fn dispatch(
        &self,
        owner: &Owner,
        mid: &str,
        ctx: &Ctx,
        operator: Option<bool>,
    ) -> ToolRes {
        let (sid, _) = (owner.sid.as_str(), owner.turn_id.as_str());
        let name = owner.call.name.as_str();
        let input = owner.call.arguments.clone();
        if name == crate::board::NAME {
            return self.board_tool(sid, input).await;
        }
        if name == crate::todo::NAME {
            return self.todo_tool(sid, input).await;
        }
        if name == crate::image::NAME {
            return self.image_tool(sid, ctx, input).await;
        }
        if matches!(name, "shell" | "bash") {
            let command = input
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|c| !c.trim().is_empty());
            if !command && input.get("wait").is_some_and(|w| !w.is_null()) {
                return self.shell_wait(sid, &input, ctx).await;
            }
            if operator == Some(true) {
                return self.operator_shell_bg(sid, input, ctx).await;
            }
            if plasma_tools::shell_is_background(&input) {
                return self.shell_bg(sid, input, ctx).await;
            }
            if let Some(e) = self.shell_guard(sid, &input) {
                return Err(e);
            }
            let grace = match operator {
                Some(_) => crate::task::FOREGROUND_GRACE,
                None => self.inner.cfg.shell_grace,
            };
            return self
                .shell_interactive(
                    sid,
                    mid,
                    owner.call.id.as_deref().unwrap_or_default(),
                    input,
                    ctx,
                    grace,
                )
                .await;
        }
        if name == skills::TOOL {
            return self.skill_tool(sid, &input, ctx).await;
        }
        if !name.starts_with(plasma_mcp::PREFIX) {
            return plasma_tools::run(name, input, ctx).await;
        }
        self.call_mcp(name, input, &ctx.cancel).await
    }

    async fn call_mcp(&self, name: &str, input: Value, cancel: &CancellationToken) -> ToolRes {
        match self.inner.mcp.call_with_images(name, input, cancel).await {
            Ok((text, images)) => Ok(Output {
                text,
                metadata: if images.is_empty() {
                    Value::Null
                } else {
                    json!({ "images": images })
                },
                ..Output::default()
            }),
            Err(plasma_mcp::CallError::Cancelled) => Err(plasma_tools::Error::Cancelled),
            Err(plasma_mcp::CallError::Unknown(n)) => Err(plasma_tools::Error::Unknown(n)),
            Err(plasma_mcp::CallError::InputRequired(reason)) => {
                Err(plasma_tools::Error::Failed(format!("{name}: {reason}")))
            }
            Err(e) => Err(plasma_tools::Error::Failed(e.to_string())),
        }
    }

    async fn ask(
        self,
        o: Arc<Owner>,
        req: Request,
        cancel: CancellationToken,
        mid: String,
    ) -> Reply {
        let sid = o.sid.clone();
        let call_id = o.call.id.clone().unwrap_or_default();
        let rid = id("req");
        let Request::Question(q) = req;
        let blocking = q.get("blocking").and_then(Value::as_bool).unwrap_or(true);
        let cap = if blocking {
            None
        } else {
            Some(self.inner.question_lock.lock().await)
        };
        if cap.is_some()
            && self.open_posted(&sid).await.unwrap_or(0) >= crate::questions::MAX_POSTED
        {
            return Reply::Deny(Some(
                "too many unanswered questions; continue without asking again".into(),
            ));
        }
        struct AskGuard {
            k: Kernel,
            rid: Option<String>,
        }
        impl Drop for AskGuard {
            fn drop(&mut self) {
                if let Some(rid) = self.rid.take() {
                    self.k.asks().remove(&rid);
                }
            }
        }
        let mut guard = AskGuard {
            k: self.clone(),
            rid: None,
        };
        let (tx, rx) = oneshot::channel();
        if blocking {
            self.asks().insert(
                rid.clone(),
                Pending {
                    result: Some(part(&sid, &mid, &format!("tool:{call_id}"), "tool", json!({
                        "call_id":call_id, "name":o.call.name, "input":o.call.arguments, "status":"completed"
                    }))),
                    cancel: cancel.clone(),
                    sid: sid.clone(),
                    call_id: call_id.clone(),
                    tx,
                },
            );
            guard.rid = Some(rid.clone());
        }
        let data = json!({
            "type": "question",
            "questions": q.get("questions"),
            "request_id": rid,
            "call_id": call_id,
            "blocking": blocking,
            "turn_id": o.turn_id,
        });
        if self
            .append(vec![ev(&sid, kind::REQUEST_OPENED, data)])
            .await
            .is_err()
        {
            return Reply::Cancel;
        }
        drop(cap);
        if !blocking {
            return Reply::Posted(rid);
        }
        self.task_waiting(&sid, true).await;
        let mut rx = rx;
        let (reply, recorded) = tokio::select! {
            biased;
            reply = &mut rx => reply.unwrap_or((Reply::Cancel, true)),
            () = cancel.cancelled() => {
                let _serial = self.inner.question_lock.lock().await;
                if self.asks().remove(&rid).is_some() {
                    let _ = self.append(vec![crate::questions::deferred(&sid, &rid)]).await;
                }
                rx.try_recv().unwrap_or((Reply::Cancel, true))
            }
        };
        guard.rid = None;
        self.task_waiting(&sid, false).await;
        if !recorded && !matches!(reply, Reply::Posted(_)) {
            let mut closed = ev(
                &sid,
                kind::REQUEST_RESOLVED,
                json!({"request_id":rid,"reply":reply_json(&reply)}),
            );
            closed.id = format!("question:{rid}:closed");
            let _ = self.append(vec![closed]).await;
        }
        reply
    }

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
            call: ToolCall {
                id: Some(call.id.clone()),
                name: call.name.clone(),
                arguments: input.clone(),
            },
        };
        let started = Instant::now();
        let res = self
            .run_tool(
                &mid,
                Path::new(&s.directory),
                owner,
                cancel,
                Some(background),
            )
            .await;
        let took = started.elapsed();
        let interrupted = if background {
            matches!(&res, Err(plasma_tools::Error::Cancelled))
        } else {
            cancel.is_cancelled()
        };
        let mut done = match &res {
            Ok(o) => tool_output_part(sid, &mid, &call, &input, o),
            Err(e) if interrupted && self.inner.sandbox.is_none() => {
                tool_error_part(sid, &mid, &call, &input, "interrupted", e)
            }
            Err(e) => tool_error_part(sid, &mid, &call, &input, &e.to_string(), e),
        };
        done.data["data"]["elapsed_ms"] = json!(took.as_millis());
        let step = if interrupted {
            json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "error": "Step interrupted", "aborted": true, "retryable": false })
        } else {
            json!({ "turn_id": turn_id, "step": 1, "message_id": mid, "model": model, "finish": "stop" })
        };
        let mut finished = json!({ "turn_id": turn_id, "reason": if interrupted { "interrupted" } else { "stop" } });
        let by_user = self.finish_interrupt(sid);
        if interrupted && by_user {
            finished["by"] = json!("user");
        }
        self.append_ending(vec![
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
        if self.inner.sandbox.is_some() {
            res.map_err(|e| Error::Unavailable(format!("Docker sandbox shell: {e}")))?;
        } else if background {
            res.map_err(Error::ShellStart)?;
        }
        Ok(())
    }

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
            name: None,
        };
        let started = Instant::now();
        let res = self.delegate(sid, spec, false, false, cancel).await;
        let took = started.elapsed();
        let interrupted = cancel.is_cancelled();
        let mut done = match &res {
            Ok(o) => tool_part(sid, &mid, &call, &input, "completed", Some(&o.text)),
            Err(e) if interrupted => tool_error_part(sid, &mid, &call, &input, "interrupted", e),
            Err(e) => tool_error_part(sid, &mid, &call, &input, &e.to_string(), e),
        };
        done.data["data"]["elapsed_ms"] = json!(took.as_millis());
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
                .map(|i| crate::questions::deferred(sid, i))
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
        usage: StepUsage,
        error: &Error,
    ) -> Result<()> {
        let cause = FailureCause::from(error);
        let mut data = json!({ "turn_id": turn_id, "step": step, "message_id": mid, "error": cause.message, "retryable": cause.retryable, "cause": cause });
        usage.record(&mut data);
        self.append(vec![ev(sid, kind::STEP_FAILED, data)]).await?;
        Ok(())
    }

    async fn aborted(
        &self,
        sid: &str,
        turn_id: &str,
        step: u32,
        mid: &str,
        usage: StepUsage,
    ) -> Result<()> {
        let mut data = json!({ "turn_id": turn_id, "step": step, "message_id": mid, "error": "Step interrupted", "aborted": true, "retryable": true });
        usage.record(&mut data);
        self.append(vec![ev(sid, kind::STEP_FAILED, data)]).await?;
        Ok(())
    }

    async fn call(
        &self,
        sid: &str,
        mid: &str,
        m: &Resolved,
        req: &ModelRequest,
        live: bool,
        cancel: &CancellationToken,
    ) -> (Acc, End) {
        let open = plasma_provider::stream(
            &self.inner.http,
            &m.provider,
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
        crate::step::collect_with_step(s, cancel, |acc, d| {
            if !live {
                return;
            }
            let data = match d {
                Delta::Text(t) => json!({ "message_id": mid, "part_id": "text", "delta": t }),
                Delta::Reasoning(t) if !t.is_empty() => {
                    if !acc.is_reasoning_open()
                        || !matches!(
                            acc.thoughts.last(),
                            Some(Part::Reasoning { text, signature: None }) if !text.is_empty()
                        )
                    {
                        visible += 1;
                    }
                    json!({
                        "message_id": mid, "part_id": "reasoning", "delta": t,
                        "ordinal": visible - 1,
                    })
                }
                Delta::ToolStart { id, name, .. } => json!({
                    "message_id": mid,
                    "part_id": format!("tool_input:{id}"),
                    "id": id,
                    "name": name,
                    "delta": "",
                }),
                Delta::ToolArgs { idx, fragment } => {
                    let Some(call) = usize::try_from(*idx).ok().and_then(|i| acc.calls.get(i))
                    else {
                        return;
                    };
                    json!({
                        "message_id": mid,
                        "part_id": format!("tool_input:{}", call.id),
                        "id": call.id,
                        "delta": fragment,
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
    async fn skill_shell(
        &self,
        sid: &str,
        ctx: &Ctx,
        cmd: &str,
    ) -> std::result::Result<String, String> {
        let permit = self
            .governor()
            .acquire(self.shell_priority(sid, false), &ctx.cancel, |_| {})
            .await;
        let res = match permit {
            Ok(permit) => {
                plasma_tools::shell_run_with(json!({ "command": cmd }), ctx, permit.shell_control())
                    .await
            }
            Err(err) => Err(err),
        };
        skill_output(cmd, res)
    }
}

impl Kernel {
    fn session_agent<'a>(
        &self,
        defs: &'a [agent::Def],
        s: &Session,
    ) -> Result<Option<&'a agent::Def>> {
        let Some(name) = s.agent.as_deref() else {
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

fn command_output(text: &str) -> String {
    let (body, last) = text.rsplit_once('\n').unwrap_or(("", text));
    if last.starts_with("Exit code: ") {
        body.trim_end().to_owned()
    } else {
        text.trim_end().to_owned()
    }
}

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

fn reply_json(r: &Reply) -> Value {
    match r {
        Reply::Deny(m) => json!({ "type": "deny", "message": m }),
        Reply::Answer(v) => json!({ "type": "answer", "value": v }),
        Reply::Cancel => json!({ "type": "cancel" }),
        Reply::Posted(id) => json!({ "type": "posted", "id": id }),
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

#[derive(Clone, Copy, Default)]
pub(crate) struct StepUsage {
    current: Option<Usage>,
    retried: Option<Usage>,
    cost: Option<f64>,
}

impl StepUsage {
    fn billed(self) -> Option<Usage> {
        match (self.retried, self.current) {
            (Some(prior), Some(cur)) => Some(add_usage(prior, cur)),
            (prior, cur) => prior.or(cur),
        }
    }

    pub(crate) fn record(self, data: &mut Value) {
        data["usage"] = json!(self.billed().as_ref().map(usage_json));
        data["cost"] = json!(self.cost);
        if self.retried.is_some() {
            data["context_usage"] = json!(self.current.as_ref().map(usage_json));
        }
    }
}

fn attempts_cost(provider: &Provider, model: &str, attempts: &[Usage]) -> Option<f64> {
    attempts
        .iter()
        .map(|u| provider.cost(model, u))
        .reduce(|a, b| a.zip(b).map(|(x, y)| x + y))
        .flatten()
}

fn add_usage(a: Usage, b: Usage) -> Usage {
    Usage {
        input: a.input + b.input,
        output: a.output + b.output,
        cache_read: a.cache_read + b.cache_read,
        cache_write: a.cache_write + b.cache_write,
        reasoning: a.reasoning + b.reasoning,
        charge: None,
    }
}

fn usage_json(u: &Usage) -> Value {
    json!({
        "input": u.input,
        "output": u.output,
        "cache_read": u.cache_read,
        "cache_write": u.cache_write,
        "reasoning": u.reasoning,
    })
}

fn synthetic_msg(sid: &str, turn_id: &str, pid: &str, text: &str) -> Vec<NewEvent> {
    let mid = id("msg");
    vec![
        ev(
            sid,
            kind::MESSAGE_CREATED,
            json!({ "id": mid, "role": "user", "turn_id": turn_id }),
        ),
        part(
            sid,
            &mid,
            pid,
            "text",
            json!({ "text": text, "synthetic": true }),
        ),
    ]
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

fn tool_error_part(
    sid: &str,
    mid: &str,
    c: &Call,
    input: &Value,
    text: &str,
    e: &plasma_tools::Error,
) -> NewEvent {
    let mut done = tool_part(sid, mid, c, input, "error", Some(text));
    done.data["data"]["elapsed_ms"] = json!(0);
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

fn sandbox_breach_error(
    reason: String,
    res: &std::result::Result<plasma_tools::Output, plasma_tools::Error>,
) -> plasma_tools::Error {
    let msg = match res {
        Err(err) => {
            let detail = err.to_string();
            if let Some(idx) = detail.find("sandbox stop") {
                format!("{reason}; {}", &detail[idx..])
            } else {
                reason
            }
        }
        Ok(_) => reason,
    };
    plasma_tools::Error::Failed(msg)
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

    tokio::task_local! {
        pub(super) static SHUTDOWN_ON_SECOND_STEER: Kernel;
    }

    #[tokio::test]
    async fn a_failed_steer_write_keeps_the_unwritten_jobs_queued()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let cfg = crate::Config::new(Vec::new(), dir.path().join("creds"));
        let k = Kernel::open(dir.path(), cfg)?;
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
        assert!(
            SHUTDOWN_ON_SECOND_STEER
                .scope(k.clone(), k.steer(&sid, "turn"))
                .await
                .is_err()
        );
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
    fn a_retried_step_sums_its_charges_only_when_every_attempt_has_one() {
        let provider = &plasma_provider::builtins()[0];
        let cost = |charges: &[Option<f64>]| {
            let attempts: Vec<Usage> = charges
                .iter()
                .map(|&charge| Usage {
                    input: 1,
                    charge,
                    ..Usage::default()
                })
                .collect();
            attempts_cost(provider, "unpriced", &attempts)
        };
        assert_eq!(cost(&[Some(0.5), Some(0.25)]), Some(0.75));
        assert_eq!(cost(&[Some(0.5)]), Some(0.5));
        assert_eq!(cost(&[None, Some(0.25)]), None);
        assert_eq!(cost(&[]), None);
    }

    #[test]
    fn only_the_unrecorded_signal_counts() {
        let other = live("child", "part.delta", json!({ "turn_id": "t1" }));
        assert!(unrecorded(&other, "child", Some("t1"), None).is_none());
    }

    #[test]
    fn sandbox_breach_error_preserves_sandbox_stopped_notice() {
        let stopped = Err(plasma_tools::Error::Failed(
            "tool cancelled; sandbox stopped; resume it before running another tool".into(),
        ));
        let err = sandbox_breach_error("sandbox exceeded memory budget".into(), &stopped);
        assert_eq!(
            err.to_string(),
            "sandbox exceeded memory budget; sandbox stopped; resume it before running another tool"
        );

        let unconfirmed = Err(plasma_tools::Error::Failed(
            "tool cancelled; sandbox stop unconfirmed; verify the container state before resuming"
                .into(),
        ));
        let err = sandbox_breach_error("sandbox exceeded process limit".into(), &unconfirmed);
        assert_eq!(
            err.to_string(),
            "sandbox exceeded process limit; sandbox stop unconfirmed; verify the container state before resuming"
        );

        let cancelled = Err(plasma_tools::Error::Cancelled);
        let err = sandbox_breach_error("sandbox exceeded memory budget".into(), &cancelled);
        assert_eq!(err.to_string(), "sandbox exceeded memory budget");
    }

    #[tokio::test]
    async fn top_level_agent_profile_tools_allowlist_excludes_agent_tool()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let work = dir.path().join("work");
        std::fs::create_dir_all(work.join(".plasma/agents"))?;
        std::fs::write(
            work.join(".plasma/agents/reader.md"),
            "---\nname: reader\ntools: [read]\n---\nRead only.",
        )?;
        std::fs::write(
            work.join(".plasma/agents/lead.md"),
            "---\nname: lead\ntools: [read, agent]\n---\nCan delegate.",
        )?;
        let k = Kernel::open(
            &dir.path().join("store"),
            crate::Config::new(Vec::new(), dir.path().join("creds")),
        )?;
        let reader = k
            .create(crate::NewSession {
                directory: work.display().to_string(),
                agent: Some("reader".into()),
                ..Default::default()
            })
            .await?;
        let (_, reader_tools) = k.prefix(&k.session(&reader)?)?;
        let names: Vec<String> = reader_tools.into_iter().map(|t| t.name).collect();
        assert_eq!(names, vec!["read"]);

        let lead = k
            .create(crate::NewSession {
                directory: work.display().to_string(),
                agent: Some("lead".into()),
                ..Default::default()
            })
            .await?;
        let (_, lead_tools) = k.prefix(&k.session(&lead)?)?;
        let lead_names: Vec<String> = lead_tools.into_iter().map(|t| t.name).collect();
        assert_eq!(lead_names, vec!["read", "agent"]);
        k.shutdown().await;
        Ok(())
    }
}
