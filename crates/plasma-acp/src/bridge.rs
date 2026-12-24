use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_client_protocol_schema::MaybeUndefined;
use agent_client_protocol_schema::v2::{
    AgentMessage, AgentThought, CompactionStatus, CompactionUpdate, ConfigOptionUpdate,
    ContentBlock, ContentChunk, Cost, Error, ErrorStopReason, IdleStateUpdate, Notice,
    NoticeSeverity, PlanRemoved, RunningStateUpdate, SessionInfoUpdate, SessionReference,
    SessionUpdate, StateUpdate, StopReason, SubagentSessionCapabilities, SubagentUpdate, Terminal,
    TerminalCancelCapabilities, TerminalCapabilities, TerminalOutput, TerminalOutputChunk,
    TerminalUpdate, ToolCallCancelCapabilities, ToolCallCapabilities, ToolCallContent,
    ToolCallContentChunk, ToolCallStatus, ToolCallUpdate, UsageUpdate,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use plasma_kernel::todo::TodoItem;
use plasma_kernel::{Kernel, Signal, Task, kind};
use plasma_store::{Event, Tail};
use serde_json::{Value, json};
use tokio::io::AsyncWrite;
use tokio::sync::{Mutex, broadcast, oneshot};

use crate::config;
use crate::rpc::Wire;
use crate::translate;

#[derive(Default)]
pub(crate) struct SessionRegistry {
    pub(crate) sessions: HashMap<String, AttachedSession>,
    pub(crate) child_parents: HashMap<String, String>,
}

pub(crate) struct AttachedSession {
    pub(crate) cwd: PathBuf,
    pub(crate) replay_floor: i64,
    pub(crate) replaying: bool,
    pub(crate) pending_updates: Vec<(String, SessionUpdate)>,
    pub(crate) cumulative_cost: f64,
    pub(crate) last_finish: Option<String>,
    pub(crate) active_tools: HashMap<String, bool>,
    pub(crate) streamed_text: HashSet<String>,
    pub(crate) streamed_reasoning: HashSet<(String, u64)>,
    pub(crate) tool_inputs_started: HashSet<(String, String)>,
    pub(crate) cancellable_terminals: HashSet<String>,
    pub(crate) cancellable_tools: HashMap<String, String>,
    pub(crate) tool_sessions: HashMap<String, String>,
    pub(crate) idempotency: HashMap<String, String>,
    pub(crate) idle_waiter: Option<oneshot::Sender<()>>,
    pub(crate) prompts: Vec<PendingPrompt>,
    pub(crate) running: bool,
    pub(crate) user_messages: HashSet<String>,
    pub(crate) model: Option<String>,
    pub(crate) lossy: bool,
}

impl AttachedSession {
    pub(crate) fn new(
        cwd: PathBuf,
        replay_floor: i64,
        model: Option<String>,
        running: bool,
        cumulative_cost: f64,
    ) -> Self {
        Self {
            cwd,
            replay_floor,
            replaying: false,
            pending_updates: Vec::new(),
            cumulative_cost,
            last_finish: None,
            active_tools: HashMap::new(),
            streamed_text: HashSet::new(),
            streamed_reasoning: HashSet::new(),
            tool_inputs_started: HashSet::new(),
            cancellable_terminals: HashSet::new(),
            cancellable_tools: HashMap::new(),
            tool_sessions: HashMap::new(),
            idempotency: HashMap::new(),
            idle_waiter: None,
            prompts: Vec::new(),
            running,
            user_messages: HashSet::new(),
            model,
            lossy: false,
        }
    }

    fn track_prompts(&mut self, e: &Event) {
        if self.prompts.is_empty() {
            return;
        }
        let rid = e.data.get("request_id").and_then(Value::as_str);
        match e.kind.as_str() {
            kind::MESSAGE_CREATED | kind::TURN_STARTED => {
                for p in &mut self.prompts {
                    p.started |= rid == Some(p.request_id.as_str());
                }
            }
            kind::TURN_FINISHED => {
                let stop = map_stop_reason(&e.data, self.last_finish.as_deref());
                for p in self.prompts.iter_mut().filter(|p| p.started) {
                    p.stop.get_or_insert_with(|| stop.clone());
                }
            }
            kind::PROMPT_CANCELLED => {
                for p in &mut self.prompts {
                    if rid == Some(p.request_id.as_str()) {
                        p.stop = Some(StopReason::Cancelled);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn answer_prompts(&mut self) {
        for p in std::mem::take(&mut self.prompts) {
            match p.stop {
                Some(stop) => {
                    let _ = p.done.send(stop);
                }
                None => self.prompts.push(p),
            }
        }
    }
}

pub(crate) struct PendingPrompt {
    pub(crate) request_id: String,
    started: bool,
    stop: Option<StopReason>,
    done: oneshot::Sender<StopReason>,
}

impl PendingPrompt {
    pub(crate) fn new(request_id: String, done: oneshot::Sender<StopReason>) -> Self {
        Self {
            request_id,
            started: false,
            stop: None,
            done,
        }
    }
}

type Outgoing = (Vec<(String, SessionUpdate)>, Option<oneshot::Sender<()>>);

pub(crate) async fn run<W: AsyncWrite + Unpin + Send + 'static>(
    kernel: Kernel,
    mut rx: broadcast::Receiver<Signal>,
    mut last: i64,
    registry: Arc<Mutex<SessionRegistry>>,
    wire: Wire<W>,
) -> Result<(), String> {
    let mut floor = last;
    loop {
        match rx.recv().await {
            Ok(Signal::Durable(e)) if e.stream_seq > last => {
                last = e.stream_seq;
                forward(&kernel, &registry, &wire, &e).await?;
            }
            Ok(Signal::Live {
                after,
                session_id,
                kind: sig_kind,
                data,
            }) if after >= floor => {
                let out = handle_live(&registry, &session_id, sig_kind, &data).await;
                deliver(&wire, out).await?;
            }
            Ok(_) => {}
            Err(broadcast::error::RecvError::Lagged(_)) => {
                mark_lossy(&registry).await;
                last = catch_up(&kernel, &registry, &wire, last).await?;
                mark_lossy(&registry).await;
                floor = last;
            }
            Err(e) => return Err(lost_updates(e)),
        }
    }
}

fn lost_updates(why: impl std::fmt::Display) -> String {
    format!(
        "ACP lost session updates ({why}); reconnect, resume the session and check /questions in Plasma"
    )
}

async fn forward<W: AsyncWrite + Unpin + Send>(
    kernel: &Kernel,
    registry: &Arc<Mutex<SessionRegistry>>,
    wire: &Wire<W>,
    e: &Event,
) -> Result<(), String> {
    let (out, idle_waiter) = handle_durable(kernel, registry, e).await?;
    deliver(wire, out).await?;
    if matches!(
        e.kind.as_str(),
        kind::TURN_FINISHED | kind::PROMPT_CANCELLED
    ) && let Some(sess) = registry.lock().await.sessions.get_mut(&e.aggregate_id)
        && !sess.replaying
    {
        sess.answer_prompts();
    }
    if let Some(waiter) = idle_waiter {
        let _ = waiter.send(());
    }
    Ok(())
}

async fn deliver<W: AsyncWrite + Unpin + Send>(
    wire: &Wire<W>,
    out: Vec<(String, SessionUpdate)>,
) -> Result<(), String> {
    for (sid, update) in out {
        wire.send_update(sid, update)
            .await
            .map_err(|e| format!("ACP session update failed: {e}"))?;
    }
    Ok(())
}

async fn mark_lossy(registry: &Mutex<SessionRegistry>) {
    for sess in registry.lock().await.sessions.values_mut() {
        sess.lossy = true;
    }
}

async fn catch_up<W: AsyncWrite + Unpin + Send>(
    kernel: &Kernel,
    registry: &Arc<Mutex<SessionRegistry>>,
    wire: &Wire<W>,
    mut last: i64,
) -> Result<i64, String> {
    let reader = kernel.reader().await.map_err(lost_updates)?;
    let events = match reader
        .events_after(last, usize::MAX)
        .map_err(lost_updates)?
    {
        Tail::Events(events) => events,
        Tail::Reset { .. } => return Err(lost_updates("the stored history was reset")),
    };
    for e in events {
        last = e.stream_seq;
        forward(kernel, registry, wire, &e).await?;
    }
    Ok(last)
}

fn replaying_buffer_owner(reg: &SessionRegistry, sid: &str) -> Option<String> {
    let mut cur = sid;
    let mut seen = HashSet::new();
    while seen.insert(cur) {
        if reg.sessions.get(cur).is_some_and(|s| s.replaying) {
            return Some(cur.to_owned());
        }
        let Some(parent) = reg.child_parents.get(cur) else {
            break;
        };
        cur = parent.as_str();
    }
    None
}

pub(crate) async fn question_notice(
    kernel: &Kernel,
    id: &str,
    blocking: bool,
) -> Result<Option<SessionUpdate>, String> {
    let title = if blocking {
        match kernel.defer_question(id).await {
            Ok(()) => "Question deferred: ACP cannot collect answers",
            Err(plasma_kernel::Error::QuestionClosed(_)) => return Ok(None),
            Err(e) => {
                return Err(format!(
                    "cannot defer ACP question {id}: {e}; open /questions in Plasma to check its status"
                ));
            }
        }
    } else {
        "Question posted to the Plasma inbox"
    };
    Ok(Some(SessionUpdate::Notice(
        Notice::new(NoticeSeverity::Info, title)
            .description(format!("Open /questions in Plasma to answer {id}.")),
    )))
}

async fn handle_durable(
    kernel: &Kernel,
    registry: &Arc<Mutex<SessionRegistry>>,
    e: &Event,
) -> Result<Outgoing, String> {
    let sid = e.aggregate_id.as_str();
    let d = &e.data;

    let mut reg = registry.lock().await;
    let Some(sess) = reg.sessions.get_mut(sid) else {
        return Ok((Vec::new(), None));
    };
    sess.track_prompts(e);
    if e.stream_seq <= sess.replay_floor {
        return Ok((Vec::new(), None));
    }

    let mut out: Vec<(String, SessionUpdate)> = Vec::new();
    let mut idle_waiter: Option<oneshot::Sender<()>> = None;
    let emit = |list: &mut Vec<(String, SessionUpdate)>, u: SessionUpdate| {
        list.push((sid.to_owned(), u));
    };

    let compaction = d.get("compaction") == Some(&json!(true));

    if matches!(e.kind.as_str(), kind::STEP_FINISHED | kind::STEP_FAILED)
        && let Some(cost) = d.get("cost").and_then(Value::as_f64)
        && cost.is_finite()
        && cost > 0.0
    {
        sess.cumulative_cost += cost;
    }
    match e.kind.as_str() {
        kind::REQUEST_OPENED if d["type"] == "question" => {
            let id = d["request_id"]
                .as_str()
                .ok_or("opened question has no request ID")?;
            if let Some(notice) =
                question_notice(kernel, id, d["blocking"].as_bool().unwrap_or(true)).await?
            {
                emit(&mut out, notice);
            }
        }
        kind::MESSAGE_CREATED if d.get("role").and_then(Value::as_str) == Some("user") => {
            if let Some(mid) = d.get("id").and_then(Value::as_str) {
                sess.user_messages.insert(mid.to_owned());
            }
        }
        kind::TURN_STARTED => {
            sess.running = true;
            sess.last_finish = None;
            emit(
                &mut out,
                SessionUpdate::StateUpdate(StateUpdate::Running(RunningStateUpdate::new())),
            );
        }
        kind::TURN_FINISHED => {
            sess.running = false;
            let stop = map_stop_reason(d, sess.last_finish.as_deref());
            emit(
                &mut out,
                SessionUpdate::StateUpdate(StateUpdate::Idle(
                    IdleStateUpdate::new().stop_reason(stop),
                )),
            );
            idle_waiter = sess.idle_waiter.take();
        }
        kind::STEP_STARTED if compaction => {
            let cid = d
                .get("message_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("compaction");
            emit(
                &mut out,
                SessionUpdate::CompactionUpdate(
                    CompactionUpdate::new(cid).status(CompactionStatus::InProgress),
                ),
            );
        }
        kind::STEP_STARTED => {
            if let Some(m) = d.get("model").and_then(Value::as_str) {
                sess.model = Some(m.to_owned());
            }
        }
        kind::STEP_FINISHED => {
            if !compaction {
                let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
                sess.streamed_text.remove(mid);
                sess.streamed_reasoning.retain(|(m, _)| m != mid);
                sess.tool_inputs_started.retain(|(m, _)| m != mid);
                sess.last_finish = d.get("finish").and_then(Value::as_str).map(str::to_owned);
                sess.lossy = false;
            }

            if let Some(used) = extract_used_tokens(d) {
                let size = config::context_window(kernel, sess.model.as_deref());
                let mut usage = UsageUpdate::new(used, size);
                if sess.cumulative_cost > 0.0 {
                    usage = usage.cost(Cost::new(sess.cumulative_cost, "USD"));
                }
                emit(&mut out, SessionUpdate::UsageUpdate(usage));
            }
        }
        kind::STEP_FAILED if compaction => {
            let cid = d
                .get("message_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("compaction");
            let aborted = d.get("aborted").and_then(Value::as_bool).unwrap_or(false);
            let mut upd = CompactionUpdate::new(cid).status(if aborted {
                CompactionStatus::Cancelled
            } else {
                CompactionStatus::Failed
            });
            if !aborted
                && let Some(err) = d.get("error").and_then(Value::as_str)
                && !err.is_empty()
            {
                upd = upd.error(err);
            }
            emit(&mut out, SessionUpdate::CompactionUpdate(upd));
        }
        kind::STEP_FAILED => {
            let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
            sess.streamed_text.remove(mid);
            sess.streamed_reasoning.retain(|(m, _)| m != mid);
            sess.tool_inputs_started.retain(|(m, _)| m != mid);
            sess.lossy = false;
        }
        kind::STEP_RETRYING => {
            let mid = d.get("model_call_id").and_then(Value::as_str).unwrap_or("");
            if sess.streamed_text.remove(mid) && !mid.is_empty() {
                emit(
                    &mut out,
                    SessionUpdate::AgentMessage(AgentMessage::new(mid).content(Vec::new())),
                );
            }
            let mut reset_reasoning: Vec<u64> = Vec::new();
            sess.streamed_reasoning.retain(|(m, ord)| {
                if m == mid {
                    reset_reasoning.push(*ord);
                    false
                } else {
                    true
                }
            });
            reset_reasoning.sort_unstable();
            for ord in reset_reasoning {
                let tid = format!("{mid}:reasoning:{ord}");
                emit(
                    &mut out,
                    SessionUpdate::AgentThought(AgentThought::new(tid).content(Vec::new())),
                );
            }
            sess.tool_inputs_started.retain(|(m, _)| m != mid);
            let attempt = d.get("attempt").and_then(Value::as_u64).unwrap_or(1);
            let of = d.get("of").and_then(Value::as_u64).unwrap_or(attempt);
            let mut notice = Notice::new(
                NoticeSeverity::Warning,
                format!("Retrying model request ({attempt}/{of})"),
            );
            if let Some(err) = d.get("error").and_then(Value::as_str) {
                notice = notice.description(err);
            }
            emit(&mut out, SessionUpdate::Notice(notice));
        }
        kind::MESSAGE_PART_UPDATED => {
            handle_part_update(sid, sess, d, &mut out);
        }
        kind::TODO_UPDATED => {
            let items: Vec<TodoItem> = d
                .get("todos")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            if items.is_empty() {
                emit(
                    &mut out,
                    SessionUpdate::PlanRemoved(PlanRemoved::new("default")),
                );
            } else {
                emit(
                    &mut out,
                    SessionUpdate::PlanUpdate(translate::todos_to_plan(&items)),
                );
            }
        }
        kind::SESSION_COMPACTED => {
            let cid = d.get("id").and_then(Value::as_str).unwrap_or("compaction");
            let summary = d.get("summary").and_then(Value::as_str).unwrap_or("");
            let mut upd = CompactionUpdate::new(cid).status(CompactionStatus::Completed);
            if !summary.is_empty() {
                upd = upd.summary(vec![ContentBlock::from(summary)]);
            }
            emit(&mut out, SessionUpdate::CompactionUpdate(upd));
        }
        kind::SESSION_UPDATED => {
            if let Some(title) = d.get("title").and_then(Value::as_str)
                && !title.is_empty()
            {
                emit(
                    &mut out,
                    SessionUpdate::SessionInfoUpdate(
                        SessionInfoUpdate::new()
                            .title(title)
                            .updated_at(translate::format_rfc3339_ms(e.created)),
                    ),
                );
            }
            if let Some(model) = d.get("model").and_then(Value::as_str) {
                sess.model = Some(model.to_owned());
                let opts = config::config_options(kernel, Some(model));
                emit(
                    &mut out,
                    SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(opts)),
                );
            }
        }
        kind::TASK_UPDATED => {
            if let Some(task) = d
                .get("task")
                .and_then(|v| serde_json::from_value::<Task>(v.clone()).ok())
            {
                handle_task_update(sid, &mut reg, &task, &mut out);
            }
        }
        _ => {}
    }

    if let Some(owner) = replaying_buffer_owner(&reg, sid)
        && let Some(buf_sess) = reg.sessions.get_mut(&owner)
    {
        buf_sess.pending_updates.extend(out);
        return Ok((Vec::new(), None));
    }

    Ok((out, idle_waiter))
}

fn handle_part_update(
    sid: &str,
    sess: &mut AttachedSession,
    d: &Value,
    out: &mut Vec<(String, SessionUpdate)>,
) {
    let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
    if sess.user_messages.contains(mid) {
        return;
    }
    let p = d.get("data").unwrap_or(&Value::Null);
    match d.get("kind").and_then(Value::as_str) {
        Some("text") => {
            if (sess.lossy || !sess.streamed_text.contains(mid))
                && let Some(text) = p.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                out.push((
                    sid.to_owned(),
                    SessionUpdate::AgentMessage(
                        AgentMessage::new(mid).content(vec![ContentBlock::from(text)]),
                    ),
                ));
            }
        }
        Some("reasoning") => {
            let hidden = p.get("hidden").and_then(Value::as_bool).unwrap_or(false);
            let ordinal = p.get("ordinal").and_then(Value::as_u64).unwrap_or(0);
            if !hidden
                && (sess.lossy || !sess.streamed_reasoning.contains(&(mid.to_owned(), ordinal)))
                && let Some(text) = p.get("text").and_then(Value::as_str)
                && !text.trim().is_empty()
            {
                let tid = format!("{mid}:reasoning:{ordinal}");
                out.push((
                    sid.to_owned(),
                    SessionUpdate::AgentThought(
                        AgentThought::new(tid).content(vec![ContentBlock::from(text)]),
                    ),
                ));
            }
        }
        Some("tool") => {
            let Some(call_id) = p.get("call_id").and_then(Value::as_str) else {
                return;
            };
            let name = p.get("name").and_then(Value::as_str).unwrap_or("tool");
            let input = p.get("input").cloned().unwrap_or_else(|| json!({}));
            let status_str = p.get("status").and_then(Value::as_str).unwrap_or("running");
            let cwd = sess.cwd.clone();

            match status_str {
                "completed" | "error" => {
                    sess.active_tools.remove(call_id);
                    sess.cancellable_tools.remove(call_id);
                    let session_ref = sess.tool_sessions.remove(call_id);
                    let status = if status_str == "completed" {
                        ToolCallStatus::Completed
                    } else if translate::is_cancelled_tool_error(p) {
                        ToolCallStatus::Cancelled
                    } else {
                        ToolCallStatus::Failed
                    };

                    for upd in translate::completed_tool_updates(
                        name,
                        call_id,
                        &input,
                        p,
                        status,
                        &cwd,
                        false,
                        true,
                        session_ref.as_deref(),
                    ) {
                        out.push((sid.to_owned(), upd));
                    }
                }
                "pending" => {
                    sess.active_tools.insert(call_id.to_owned(), false);
                    let mut tc = ToolCallUpdate::new(call_id)
                        .name(name)
                        .title(translate::tool_title(name, &input))
                        .kind(translate::tool_kind(name))
                        .status(ToolCallStatus::Pending)
                        .raw_input(input.clone());
                    let locations = translate::tool_locations(&input, p, &cwd);
                    if !locations.is_empty() {
                        tc = tc.locations(locations);
                    }
                    out.push((sid.to_owned(), SessionUpdate::ToolCallUpdate(tc)));
                }
                _ => {
                    let is_fg_shell = translate::is_foreground_shell(name, &input);
                    sess.active_tools.insert(call_id.to_owned(), is_fg_shell);
                    let mut tc = ToolCallUpdate::new(call_id)
                        .name(name)
                        .title(translate::tool_title(name, &input))
                        .kind(translate::tool_kind(name))
                        .status(ToolCallStatus::InProgress)
                        .raw_input(input.clone());

                    if is_fg_shell {
                        let tid = translate::terminal_id_for_call(call_id);
                        let mut term = TerminalUpdate::new(tid.as_str()).cwd(cwd);
                        if let Some(cmd) = input.get("command").and_then(Value::as_str) {
                            term = term.command(cmd);
                        }
                        out.push((sid.to_owned(), SessionUpdate::TerminalUpdate(term)));
                        tc = tc
                            .content(vec![ToolCallContent::Terminal(Terminal::new(tid.as_str()))]);
                    } else {
                        let locations = translate::tool_locations(&input, p, &cwd);
                        if !locations.is_empty() {
                            tc = tc.locations(locations);
                        }
                    }

                    out.push((sid.to_owned(), SessionUpdate::ToolCallUpdate(tc)));
                }
            }
        }
        _ => {}
    }
}

fn task_terminal_update(task: &Task, parent_cwd: &Path) -> TerminalUpdate {
    let mut term = TerminalUpdate::new(task.id.as_str())
        .command(&task.prompt)
        .cwd(parent_cwd.to_path_buf());
    if task.done() {
        term = term
            .exit_status(translate::parse_bg_shell_exit(task))
            .capabilities(MaybeUndefined::Null);
        if let Some(res) = task.result.as_deref() {
            term = term.output(TerminalOutput::new(BASE64.encode(res.as_bytes())));
        }
    } else {
        term = term
            .capabilities(TerminalCapabilities::new().cancel(TerminalCancelCapabilities::new()));
    }
    term
}

fn task_subagent_update(task: &Task) -> SubagentUpdate {
    let child_state = match task.status.as_str() {
        "completed" => StateUpdate::Idle(IdleStateUpdate::new().stop_reason(StopReason::EndTurn)),
        "cancelled" => StateUpdate::Idle(IdleStateUpdate::new().stop_reason(StopReason::Cancelled)),
        "failed" => {
            let err = match task.error.as_deref() {
                Some(msg) => Error::internal_error().data(msg),
                None => Error::internal_error(),
            };
            StateUpdate::Idle(
                IdleStateUpdate::new()
                    .stop_reason(StopReason::Error(ErrorStopReason::new().error(err))),
            )
        }
        _ => StateUpdate::Running(RunningStateUpdate::new()),
    };
    let mut sub = SubagentUpdate::new(task.session_id.as_str())
        .title(&task.title)
        .state(child_state);
    if !task.done() {
        sub = sub.capabilities(SubagentSessionCapabilities::new());
    }
    sub
}

pub(crate) fn task_replay_updates(task: &Task, parent_cwd: &Path) -> Vec<SessionUpdate> {
    if task.kind == "shell" {
        return vec![SessionUpdate::TerminalUpdate(task_terminal_update(
            task, parent_cwd,
        ))];
    }
    if !task.session_id.is_empty() {
        return vec![SessionUpdate::SubagentUpdate(task_subagent_update(task))];
    }
    Vec::new()
}

fn handle_task_update(
    sid: &str,
    reg: &mut SessionRegistry,
    task: &Task,
    out: &mut Vec<(String, SessionUpdate)>,
) {
    let Some(parent_cwd) = reg.sessions.get(sid).map(|s| s.cwd.clone()) else {
        return;
    };

    if task.kind == "shell" {
        let Some(sess) = reg.sessions.get_mut(sid) else {
            return;
        };
        if task.done() {
            sess.cancellable_terminals.remove(&task.id);
        } else {
            sess.cancellable_terminals.insert(task.id.clone());
        }
        out.push((
            sid.to_owned(),
            SessionUpdate::TerminalUpdate(task_terminal_update(task, &parent_cwd)),
        ));
        return;
    }

    if let Some(sess) = reg.sessions.get_mut(sid)
        && let Some(call_id) = task.call_id.as_deref()
    {
        if task.done() {
            sess.cancellable_tools.remove(call_id);
        } else if sess.active_tools.contains_key(call_id) {
            sess.cancellable_tools
                .insert(call_id.to_owned(), task.id.clone());
            let mut tc = ToolCallUpdate::new(call_id).capabilities(
                ToolCallCapabilities::new().cancel(ToolCallCancelCapabilities::new()),
            );
            if !task.session_id.is_empty() {
                sess.tool_sessions
                    .insert(call_id.to_owned(), task.session_id.clone());
                tc = tc.content(vec![ToolCallContent::Session(SessionReference::new(
                    task.session_id.as_str(),
                ))]);
            }
            out.push((sid.to_owned(), SessionUpdate::ToolCallUpdate(tc)));
        }
    }

    if !task.session_id.is_empty() {
        out.push((
            sid.to_owned(),
            SessionUpdate::SubagentUpdate(task_subagent_update(task)),
        ));

        let child_cwd = task
            .worktree
            .as_ref()
            .map(|w| PathBuf::from(&w.root))
            .unwrap_or(parent_cwd);
        reg.child_parents
            .insert(task.session_id.clone(), sid.to_owned());
        reg.sessions
            .entry(task.session_id.clone())
            .or_insert_with(|| {
                AttachedSession::new(child_cwd, 0, task.model.clone(), !task.done(), 0.0)
            });
    }
}

async fn handle_live(
    registry: &Arc<Mutex<SessionRegistry>>,
    sid: &str,
    sig_kind: &str,
    d: &Value,
) -> Vec<(String, SessionUpdate)> {
    let mut reg = registry.lock().await;
    let Some(sess) = reg.sessions.get_mut(sid) else {
        return Vec::new();
    };

    let out = if sig_kind == kind::MCP_FAILED {
        let server = d.get("server").and_then(Value::as_str).unwrap_or("unknown");
        let mut notice = Notice::new(
            NoticeSeverity::Warning,
            format!("MCP server `{server}` failed"),
        );
        if let Some(err) = d.get("error").and_then(Value::as_str) {
            notice = notice.description(err);
        }
        vec![(sid.to_owned(), SessionUpdate::Notice(notice))]
    } else if sig_kind != kind::PART_DELTA {
        return Vec::new();
    } else {
        let mid = d.get("message_id").and_then(Value::as_str).unwrap_or("");
        let delta = d.get("delta").and_then(Value::as_str).unwrap_or("");
        let pid = d.get("part_id").and_then(Value::as_str).unwrap_or("");

        match pid {
            "text" => {
                if delta.is_empty() || mid.is_empty() {
                    Vec::new()
                } else {
                    sess.streamed_text.insert(mid.to_owned());
                    vec![(
                        sid.to_owned(),
                        SessionUpdate::AgentMessageChunk(ContentChunk::new(
                            ContentBlock::from(delta),
                            mid,
                        )),
                    )]
                }
            }
            "reasoning" => {
                let Some(ordinal) = d.get("ordinal").and_then(Value::as_u64) else {
                    return Vec::new();
                };
                if delta.is_empty() || mid.is_empty() {
                    Vec::new()
                } else {
                    sess.streamed_reasoning.insert((mid.to_owned(), ordinal));
                    let tid = format!("{mid}:reasoning:{ordinal}");
                    vec![(
                        sid.to_owned(),
                        SessionUpdate::AgentThoughtChunk(ContentChunk::new(
                            ContentBlock::from(delta),
                            tid,
                        )),
                    )]
                }
            }
            _ if pid.starts_with("tool_input:") => {
                let Some(call_id) = pid.strip_prefix("tool_input:") else {
                    return Vec::new();
                };
                let Some(name) = d.get("name").and_then(Value::as_str) else {
                    return Vec::new();
                };
                if !sess
                    .tool_inputs_started
                    .insert((mid.to_owned(), call_id.to_owned()))
                {
                    Vec::new()
                } else {
                    sess.active_tools.insert(call_id.to_owned(), false);
                    vec![(
                        sid.to_owned(),
                        SessionUpdate::ToolCallUpdate(
                            ToolCallUpdate::new(call_id)
                                .name(name)
                                .title(translate::tool_title(name, &Value::Null))
                                .kind(translate::tool_kind(name))
                                .status(ToolCallStatus::Pending),
                        ),
                    )]
                }
            }
            _ if pid.starts_with("tool:") => {
                let Some(call_id) = pid.strip_prefix("tool:") else {
                    return Vec::new();
                };
                if delta.is_empty() {
                    Vec::new()
                } else {
                    let is_terminal = sess.active_tools.get(call_id).copied().unwrap_or(false);
                    if is_terminal {
                        let tid = translate::terminal_id_for_call(call_id);
                        vec![(
                            sid.to_owned(),
                            SessionUpdate::TerminalOutputChunk(TerminalOutputChunk::new(
                                tid,
                                BASE64.encode(delta.as_bytes()),
                            )),
                        )]
                    } else {
                        vec![(
                            sid.to_owned(),
                            SessionUpdate::ToolCallContentChunk(ToolCallContentChunk::new(
                                call_id,
                                ContentBlock::from(delta),
                            )),
                        )]
                    }
                }
            }
            _ => Vec::new(),
        }
    };

    if let Some(owner) = replaying_buffer_owner(&reg, sid)
        && let Some(buf_sess) = reg.sessions.get_mut(&owner)
    {
        buf_sess.pending_updates.extend(out);
        return Vec::new();
    }
    out
}

fn map_stop_reason(data: &Value, last_finish: Option<&str>) -> StopReason {
    match data.get("reason").and_then(Value::as_str) {
        Some("interrupted") => StopReason::Cancelled,
        Some("failed")
            if last_finish
                .is_some_and(|f| plasma_provider::Finish::Other(f.to_owned()).refused()) =>
        {
            StopReason::Refusal
        }
        Some("failed") => {
            let msg = data
                .get("error")
                .and_then(Value::as_str)
                .or_else(|| data.pointer("/cause/message").and_then(Value::as_str))
                .map(str::to_owned);
            let err = match msg {
                Some(m) => Error::internal_error().data(m),
                None => Error::internal_error(),
            };
            StopReason::Error(ErrorStopReason::new().error(err))
        }
        _ => match last_finish {
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            _ => StopReason::EndTurn,
        },
    }
}

fn extract_used_tokens(step_finished: &Value) -> Option<u64> {
    let usage = step_finished
        .get("context_usage")
        .or_else(|| step_finished.get("usage"))?;
    if usage.is_null() {
        return None;
    }
    let input = usage.get("input").and_then(Value::as_u64).unwrap_or(0);
    let output = usage.get("output").and_then(Value::as_u64).unwrap_or(0);
    let cache_read = usage.get("cache_read").and_then(Value::as_u64).unwrap_or(0);
    let cache_write = usage
        .get("cache_write")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total = input
        .saturating_add(output)
        .saturating_add(cache_read)
        .saturating_add(cache_write);
    (total > 0).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_lagging_bridge_catches_up_and_keeps_running()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let kernel = Kernel::open(
            tmp.path(),
            plasma_kernel::Config::new(Vec::new(), tmp.path().join("credentials")),
        )?;
        let sid = kernel
            .create(plasma_kernel::NewSession {
                title: String::new(),
                directory: tmp.path().to_string_lossy().into_owned(),
                model: None,
                agent: None,
                parent_id: None,
            })
            .await?;
        let last = kernel.reader().await?.head()?;
        kernel.set_title(&sid, "caught up").await?;
        let head = kernel.reader().await?.head()?;
        let delta = |after: i64, text: &str| Signal::Live {
            after,
            session_id: sid.clone(),
            kind: kind::PART_DELTA,
            data: json!({ "message_id": "m1", "part_id": "text", "delta": text }),
        };

        let registry = Arc::new(Mutex::new(SessionRegistry::default()));
        registry.lock().await.sessions.insert(
            sid.clone(),
            AttachedSession::new(tmp.path().to_path_buf(), last, None, true, 0.0),
        );
        let (tx, rx) = broadcast::channel(4);
        for _ in 0..5 {
            tx.send(delta(last, "stale"))?;
        }
        let (client, server) = tokio::io::duplex(64 * 1024);
        let bridge = tokio::spawn(run(kernel.clone(), rx, last, registry, Wire::new(server)));
        let mut lines = tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(client));
        let mut next = async || -> Result<Value, Box<dyn std::error::Error>> {
            let line = tokio::time::timeout(std::time::Duration::from_secs(15), lines.next_line())
                .await??
                .ok_or("the bridge stopped")?;
            Ok(serde_json::from_str::<Value>(&line)?["params"]["update"].clone())
        };

        let update = next().await?;
        assert_eq!(update["sessionUpdate"], "session_info_update");
        assert_eq!(update["title"], "caught up");

        tx.send(delta(head, "tail"))?;
        let update = next().await?;
        assert_eq!(update["sessionUpdate"], "agent_message_chunk");
        assert_eq!(update["content"]["text"], "tail");

        tx.send(Signal::Durable(Event {
            id: "e1".into(),
            aggregate_id: sid.clone(),
            aggregate_seq: 0,
            stream_seq: head + 1,
            kind: kind::MESSAGE_PART_UPDATED.into(),
            version: 1,
            created: 0,
            data: json!({ "message_id": "m1", "kind": "text", "data": { "text": "head and tail" } }),
        }))?;
        let update = next().await?;
        assert_eq!(update["sessionUpdate"], "agent_message");
        assert_eq!(update["content"][0]["text"], "head and tail");

        assert!(!bridge.is_finished());
        bridge.abort();
        kernel.shutdown().await;
        Ok(())
    }

    #[test]
    fn live_tool_part_reports_cancelled_status_and_bg_shell_tracking() {
        let mut sess = AttachedSession::new(PathBuf::from("/workspace"), 0, None, true, 0.0);
        let mut out = Vec::new();

        for (call_id, metadata) in [
            ("call_cancelled", json!({ "cancelled": true })),
            ("call_aborted", json!({ "aborted": true })),
            ("call_failed", json!({})),
        ] {
            handle_part_update(
                "ses_1",
                &mut sess,
                &json!({
                    "message_id": "msg_1",
                    "kind": "tool",
                    "data": {
                        "call_id": call_id,
                        "name": "read",
                        "input": { "path": "a.txt" },
                        "status": "error",
                        "output": "stopped",
                        "metadata": metadata
                    }
                }),
                &mut out,
            );
        }

        let status_for = |call_id: &str| {
            out.iter().find_map(|(_, u)| match u {
                SessionUpdate::ToolCallUpdate(tc) if tc.tool_call_id.0.as_ref() == call_id => {
                    tc.status.value().cloned()
                }
                _ => None,
            })
        };
        assert_eq!(
            status_for("call_cancelled"),
            Some(ToolCallStatus::Cancelled)
        );
        assert_eq!(status_for("call_aborted"), Some(ToolCallStatus::Cancelled));
        assert_eq!(status_for("call_failed"), Some(ToolCallStatus::Failed));

        out.clear();
        handle_part_update(
            "ses_1",
            &mut sess,
            &json!({
                "message_id": "msg_1",
                "kind": "tool",
                "data": {
                    "call_id": "call_bg",
                    "name": "shell",
                    "input": { "command": "sleep 5", "run_in_background": true },
                    "status": "running"
                }
            }),
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert!(matches!(
            &out[0].1,
            SessionUpdate::ToolCallUpdate(tc) if tc.tool_call_id.0.as_ref() == "call_bg"
        ));
        assert_eq!(sess.active_tools.get("call_bg"), Some(&false));

        out.clear();
        handle_part_update(
            "ses_1",
            &mut sess,
            &json!({
                "message_id": "msg_1",
                "kind": "tool",
                "data": {
                    "call_id": "call_fg",
                    "name": "shell",
                    "input": { "command": "echo hi" },
                    "status": "running"
                }
            }),
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert!(matches!(
            &out[0].1,
            SessionUpdate::TerminalUpdate(t) if t.terminal_id.0.as_ref() == "term_call_fg"
        ));
        assert_eq!(sess.active_tools.get("call_fg"), Some(&true));
    }
}
