use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_client_protocol_schema::v2::{
    AGENT_METHOD_NAMES, AbsolutePath, AgentCapabilities, AvailableCommand, AvailableCommandsUpdate,
    CancelRequestNotification, CancelSessionNotification, CancelTerminalRequest,
    CancelTerminalResponse, CancelToolCallRequest, CancelToolCallResponse, CloseSessionRequest,
    CloseSessionResponse, DeleteSessionRequest, DeleteSessionResponse, Error, IdleStateUpdate,
    Implementation, InitializeRequest, InitializeResponse, ListSessionsRequest,
    ListSessionsResponse, NewSessionRequest, NewSessionResponse, Notice, NoticeSeverity,
    PROTOCOL_LEVEL_METHOD_NAMES, PromptCapabilities, PromptEmbeddedContextCapabilities,
    PromptImageCapabilities, PromptRequest, PromptResponse, ReplayComplete, ReplayFrom, RequestId,
    ResumeSessionRequest, ResumeSessionResponse, RunningStateUpdate, SessionCapabilities,
    SessionDeleteCapabilities, SessionInfo, SessionListCursor, SessionUpdate,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse, StateUpdate, StopReason,
    UserMessage,
};
use agent_client_protocol_schema::{ProtocolVersion, v1 as acp_v1};
use plasma_kernel::local::is_archived;
use plasma_kernel::todo::TodoItem;
use plasma_kernel::{Admission, Error as KernelError, Kernel, NewSession, kind};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::io::AsyncWrite;
use tokio::sync::{Mutex, oneshot};

use crate::bridge::{AttachedSession, PendingPrompt, SessionRegistry, question_notice};
use crate::config::{self, CONFIG_MODEL, CONFIG_THOUGHT_LEVEL};
use crate::rpc::{Inbound, Wire};
use crate::{translate, v1};

const LIST_PAGE_SIZE: usize = 50;
const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

enum CallErr {
    Rpc(Error),
    Io(std::io::Error),
}

impl From<Error> for CallErr {
    fn from(e: Error) -> Self {
        Self::Rpc(e)
    }
}

impl From<std::io::Error> for CallErr {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub(crate) struct Server<W> {
    kernel: Kernel,
    version: String,
    default_model: Option<String>,
    registry: Arc<Mutex<SessionRegistry>>,
    wire: Wire<W>,
    v1: bool,
    initialized: bool,
    used: bool,
    run_nonce: String,
    prompt_seq: AtomicU64,
}

impl<W: AsyncWrite + Unpin + Send + 'static> Server<W> {
    pub(crate) fn new(
        kernel: Kernel,
        version: String,
        default_model: Option<String>,
        registry: Arc<Mutex<SessionRegistry>>,
        wire: Wire<W>,
    ) -> Self {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let run_nonce = format!("{now_ms:x}_{}", std::process::id());
        Self {
            kernel,
            version,
            default_model,
            registry,
            wire,
            v1: false,
            initialized: false,
            used: false,
            run_nonce,
            prompt_seq: AtomicU64::new(1),
        }
    }

    pub(crate) async fn handle(&mut self, msg: Inbound) -> std::io::Result<()> {
        match msg {
            Inbound::Error { id, error } => self.wire.send_error(id, error).await,
            Inbound::Response => Ok(()),
            Inbound::Notification { method, params } => {
                self.handle_notification(&method, params).await;
                Ok(())
            }
            Inbound::Request { id, method, params } => {
                self.handle_request(id, &method, params).await
            }
        }
    }

    async fn handle_notification(&mut self, method: &str, params: Option<Value>) {
        if method == AGENT_METHOD_NAMES.session_cancel {
            if !self.initialized {
                return;
            }
            let Ok(req) = parse_params::<CancelSessionNotification>(params) else {
                return;
            };
            let sid = req.session_id.0.as_ref();
            let attached = self.registry.lock().await.sessions.contains_key(sid);
            if attached {
                let _ = self.kernel.cancel_all(sid).await;
            }
        } else if method == PROTOCOL_LEVEL_METHOD_NAMES.cancel_request {
            let _ = parse_params::<CancelRequestNotification>(params);
        }
    }

    async fn handle_request(
        &mut self,
        id: RequestId,
        method: &str,
        params: Option<Value>,
    ) -> std::io::Result<()> {
        if method == AGENT_METHOD_NAMES.initialize {
            if self.used {
                return self
                    .wire
                    .send_error(
                        Some(id),
                        Error::invalid_request().data(
                            "initialize cannot be called after session requests have started",
                        ),
                    )
                    .await;
            }
            let version = params
                .as_ref()
                .and_then(|p| ProtocolVersion::deserialize(p.get("protocolVersion")?).ok());
            return match version {
                Some(v) if v < ProtocolVersion::V1 => {
                    let err = Error::unsupported_protocol_version(
                        v,
                        &[ProtocolVersion::V1, ProtocolVersion::V2],
                    );
                    self.wire.send_error(Some(id), err).await
                }
                Some(ProtocolVersion::V1) => {
                    let res = self.initialize_v1(params).await.map_err(CallErr::from);
                    self.reply(id, res).await
                }
                _ => {
                    let res = self.initialize(params).await.map_err(CallErr::from);
                    self.reply(id, res).await
                }
            };
        }

        if !self.initialized {
            return self
                .wire
                .send_error(
                    Some(id),
                    Error::invalid_request()
                        .data("connection must be initialized before calling session methods"),
                )
                .await;
        }
        self.used = true;

        if self.v1 {
            self.handle_v1_request(id, method, params).await
        } else {
            self.handle_v2_request(id, method, params).await
        }
    }

    async fn handle_v1_request(
        &mut self,
        id: RequestId,
        method: &str,
        mut params: Option<Value>,
    ) -> std::io::Result<()> {
        let names = acp_v1::AGENT_METHOD_NAMES;
        let mut fields = params.as_mut().and_then(Value::as_object_mut);
        match method {
            m if m == names.session_new => {
                let has_servers = take_mcp_servers(&mut fields);
                let created = match self.session_new(params).await {
                    Ok(created) => created,
                    Err(e) => return self.reply::<Value>(id, Err(e)).await,
                };
                let sid = created.session_id.0;
                let resp = acp_v1::NewSessionResponse::new(Arc::clone(&sid))
                    .config_options(v1::config_options(&created.config_options));
                self.wire.send_result(id, resp).await?;
                self.announce_v1(&sid, created.available_commands, has_servers)
                    .await
            }
            m if m == names.session_load => {
                let has_servers = take_mcp_servers(&mut fields);
                let mut sid = String::new();
                if let Some(fields) = fields {
                    fields.insert("replayFrom".into(), json!({ "type": "start" }));
                    if let Some(id) = fields.get("sessionId").and_then(Value::as_str) {
                        id.clone_into(&mut sid);
                    }
                }
                let loaded = match self.session_resume(params).await {
                    Ok(loaded) => loaded,
                    Err(e) => return self.reply::<Value>(id, Err(e)).await,
                };
                let resp = acp_v1::LoadSessionResponse::new()
                    .config_options(v1::config_options(&loaded.config_options));
                self.wire.send_result(id, resp).await?;
                self.announce_v1(&sid, loaded.available_commands, has_servers)
                    .await
            }
            m if m == names.session_prompt => {
                let (done, stopped) = oneshot::channel();
                if let Err(e) = self.session_prompt(params, Some(done)).await {
                    return self.reply::<Value>(id, Err(e)).await;
                }
                let wire = self.wire.clone();
                tokio::spawn(async move {
                    let stop = stopped.await.unwrap_or(StopReason::Cancelled);
                    let _ = match v1::prompt_response(stop) {
                        Ok(resp) => wire.send_result(id, resp).await,
                        Err(e) => wire.send_error(Some(id), e).await,
                    };
                });
                Ok(())
            }
            m if m == names.session_set_config_option => {
                if let Some(fields) = fields {
                    fields.entry("type").or_insert_with(|| "id".into());
                }
                let res = self.session_set_config_option(params).await.map(|set| {
                    acp_v1::SetSessionConfigOptionResponse::new(v1::config_options(
                        &set.config_options,
                    ))
                });
                self.reply(id, res.map_err(CallErr::from)).await
            }
            m if m == names.session_list
                || m == names.session_close
                || m == names.session_delete =>
            {
                self.handle_v2_request(id, method, params).await
            }
            _ => {
                self.wire
                    .send_error(Some(id), Error::method_not_found().data(method))
                    .await
            }
        }
    }

    async fn announce_v1(
        &self,
        sid: &str,
        commands: Vec<AvailableCommand>,
        has_servers: bool,
    ) -> std::io::Result<()> {
        self.wire
            .send_update(
                sid,
                SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(commands)),
            )
            .await?;
        if !has_servers {
            return Ok(());
        }
        let notice = Notice::new(
            NoticeSeverity::Warning,
            "MCP servers from the client were not started",
        )
        .description("Plasma uses the MCP servers in its own [mcp] config.");
        self.wire
            .send_update(sid, SessionUpdate::Notice(notice))
            .await
    }

    async fn handle_v2_request(
        &mut self,
        id: RequestId,
        method: &str,
        params: Option<Value>,
    ) -> std::io::Result<()> {
        match method {
            m if m == AGENT_METHOD_NAMES.session_new => {
                let res = self.session_new(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_resume => {
                let res = self.session_resume(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_list => {
                let res = self.session_list(params).await.map_err(CallErr::from);
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_delete => {
                let res = self.session_delete(params).await.map_err(CallErr::from);
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_close => self.session_close(id, params).await,
            m if m == AGENT_METHOD_NAMES.session_prompt => {
                let res = self.session_prompt(params, None).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_set_config_option => {
                let res = self
                    .session_set_config_option(params)
                    .await
                    .map_err(CallErr::from);
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.tool_call_cancel => {
                let res = self.tool_call_cancel(params).await.map_err(CallErr::from);
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.terminal_cancel => {
                let res = self.terminal_cancel(params).await.map_err(CallErr::from);
                self.reply(id, res).await
            }
            _ => {
                self.wire
                    .send_error(Some(id), Error::method_not_found().data(method))
                    .await
            }
        }
    }

    async fn reply<T: serde::Serialize>(
        &self,
        id: RequestId,
        res: Result<T, CallErr>,
    ) -> std::io::Result<()> {
        match res {
            Ok(v) => self.wire.send_result(id, v).await,
            Err(CallErr::Rpc(e)) => self.wire.send_error(Some(id), e).await,
            Err(CallErr::Io(e)) => Err(e),
        }
    }

    async fn initialize_v1(
        &mut self,
        params: Option<Value>,
    ) -> Result<acp_v1::InitializeResponse, Error> {
        let req: acp_v1::InitializeRequest = parse_params(params)?;
        self.wire
            .set_v1(Some(v1::Translator::new(&req.client_capabilities)))
            .await;
        self.v1 = true;
        self.initialized = true;
        Ok(v1::initialize_response(&self.version))
    }

    async fn initialize(&mut self, params: Option<Value>) -> Result<InitializeResponse, Error> {
        parse_params::<InitializeRequest>(params)?;
        self.wire.set_v1(None).await;
        self.v1 = false;
        self.initialized = true;

        let capabilities = AgentCapabilities::new().session(
            SessionCapabilities::new()
                .delete(SessionDeleteCapabilities::new())
                .prompt(
                    PromptCapabilities::new()
                        .embedded_context(PromptEmbeddedContextCapabilities::new())
                        .image(PromptImageCapabilities::new()),
                ),
        );

        let info = Implementation::new("plasma", &self.version).title("Plasma");
        Ok(InitializeResponse::new(ProtocolVersion::V2, info).capabilities(capabilities))
    }

    async fn session_new(&mut self, params: Option<Value>) -> Result<NewSessionResponse, CallErr> {
        let req: NewSessionRequest = parse_params(params)?;
        validate_abs_dir(&req.cwd.0)?;
        validate_session_workspace_options(
            req.system_prompt.is_some(),
            &req.additional_directories,
        )?;
        if !req.mcp_servers.is_empty() {
            return Err(Error::invalid_params()
                .data("session MCP servers are not supported")
                .into());
        }

        let cwd_str = req.cwd.0.to_string_lossy().into_owned();
        let sid = self
            .kernel
            .create(NewSession {
                title: String::new(),
                directory: cwd_str,
                model: self.default_model.clone(),
                agent: None,
                parent_id: None,
            })
            .await
            .map_err(map_kernel_error)?;

        let reader = self.kernel.reader().await.map_err(map_kernel_error)?;
        let snap = reader.session(&sid).map_err(map_store_error)?;
        let active_model = snap.val.and_then(|s| s.model);

        {
            let mut reg = self.registry.lock().await;
            reg.sessions.insert(
                sid.clone(),
                AttachedSession::new(req.cwd.0.clone(), snap.at, active_model.clone(), false, 0.0),
            );
        }
        self.wire.open_session(&sid).await;

        let config_options = config::config_options(&self.kernel, active_model.as_deref());
        let available_commands = config::available_commands(&self.kernel, &req.cwd.0);

        Ok(NewSessionResponse::new(sid)
            .config_options(config_options)
            .available_commands(available_commands))
    }

    async fn session_resume(
        &mut self,
        params: Option<Value>,
    ) -> Result<ResumeSessionResponse, CallErr> {
        let req: ResumeSessionRequest = parse_params(params)?;
        if !req.cwd.0.is_absolute() {
            return Err(Error::invalid_params()
                .data("cwd must be an absolute path")
                .into());
        }
        validate_session_workspace_options(
            req.system_prompt.is_some(),
            &req.additional_directories,
        )?;
        let replay_start = match &req.replay_from {
            None => false,
            Some(ReplayFrom::Start(_)) => true,
            Some(_) => {
                return Err(Error::invalid_params()
                    .data("unsupported replayFrom cursor; only `start` is supported")
                    .into());
            }
        };
        if !req.mcp_servers.is_empty() {
            return Err(Error::invalid_params()
                .data("session MCP servers are not supported")
                .into());
        }

        let sid = req.session_id.0.to_string();
        let reader = self.kernel.reader().await.map_err(map_kernel_error)?;
        let Some(sess_info) = reader.session(&sid).map_err(map_store_error)?.val else {
            return Err(Error::session_not_found(req.session_id).into());
        };

        let stored_dir = PathBuf::from(&sess_info.directory);
        if !same_dir(&req.cwd.0, &stored_dir) {
            return Err(Error::invalid_params()
                .data("cwd does not match the resumed session's working directory")
                .into());
        }

        let (msg_snap, running, tasks, question_notices) = {
            let mut reg = self.registry.lock().await;
            let msg_snap = reader.messages(&sid).map_err(map_store_error)?;
            let replay_floor = msg_snap.at;
            let seeded_cost = replay_cost(&reader, &sid, replay_floor).map_err(map_store_error)?;
            let running = self.kernel.running(&sid);
            let tasks = self.kernel.tasks(&sid).await.map_err(map_kernel_error)?;
            let mut notices = Vec::new();
            for owner in std::iter::once(sid.as_str()).chain(
                tasks
                    .iter()
                    .filter(|t| !t.done() && !t.session_id.is_empty())
                    .map(|t| t.session_id.as_str()),
            ) {
                for asked in self
                    .kernel
                    .questions_for(owner)
                    .await
                    .map_err(map_kernel_error)?
                {
                    let q = &asked.question;
                    if let Some(notice) = question_notice(&self.kernel, &q.id, q.blocking)
                        .await
                        .map_err(|e| Error::internal_error().data(e))?
                    {
                        notices.push((owner.to_owned(), notice));
                    }
                }
            }
            let entry = reg.sessions.entry(sid.clone()).or_insert_with(|| {
                AttachedSession::new(
                    stored_dir.clone(),
                    replay_floor,
                    sess_info.model.clone(),
                    running,
                    seeded_cost,
                )
            });
            entry.cwd.clone_from(&stored_dir);
            entry.replay_floor = replay_floor;
            entry.model.clone_from(&sess_info.model);
            entry.running = running;
            entry.cumulative_cost = seeded_cost;
            entry.replaying = true;
            entry.pending_updates.clear();
            let mut live_children: Vec<(String, PathBuf, Option<String>)> = Vec::new();
            for task in tasks.iter().filter(|t| !t.done()) {
                if task.kind == "shell" {
                    entry.cancellable_terminals.insert(task.id.clone());
                } else {
                    if let Some(call_id) = task.call_id.as_deref() {
                        entry
                            .cancellable_tools
                            .insert(call_id.to_owned(), task.id.clone());
                        if !task.session_id.is_empty() {
                            entry
                                .tool_sessions
                                .insert(call_id.to_owned(), task.session_id.clone());
                        }
                    }
                    if !task.session_id.is_empty() {
                        let child_cwd = task
                            .worktree
                            .as_ref()
                            .map(|w| PathBuf::from(&w.root))
                            .unwrap_or_else(|| stored_dir.clone());
                        live_children.push((
                            task.session_id.clone(),
                            child_cwd,
                            task.model.clone(),
                        ));
                    }
                }
            }
            for (child_sid, child_cwd, child_model) in live_children {
                reg.child_parents.insert(child_sid.clone(), sid.clone());
                reg.sessions
                    .entry(child_sid)
                    .or_insert_with(|| AttachedSession::new(child_cwd, 0, child_model, true, 0.0));
            }
            (msg_snap, running, tasks, notices)
        };

        let replay_tool_sessions: HashMap<String, String> = tasks
            .iter()
            .filter_map(|t| {
                let call_id = t.call_id.as_deref()?;
                (!t.session_id.is_empty()).then(|| (call_id.to_owned(), t.session_id.clone()))
            })
            .collect();

        let replay_result: std::io::Result<()> = async {
            if replay_start {
                self.wire.open_session(&sid).await;
                for msg in &msg_snap.val {
                    for upd in translate::replay_message(msg, &stored_dir, &replay_tool_sessions) {
                        self.wire.send_update(sid.as_str(), upd).await?;
                    }
                }
                if let Ok(todo_evs) = reader.aggregate_of(&sid, &[kind::TODO_UPDATED])
                    && let Some(last) = todo_evs.last()
                    && let Some(items) = last
                        .data
                        .get("todos")
                        .and_then(|v| serde_json::from_value::<Vec<TodoItem>>(v.clone()).ok())
                    && !items.is_empty()
                {
                    self.wire
                        .send_update(
                            sid.as_str(),
                            SessionUpdate::PlanUpdate(translate::todos_to_plan(&items)),
                        )
                        .await?;
                }
                for task in &tasks {
                    for upd in crate::bridge::task_replay_updates(task, &stored_dir) {
                        self.wire.send_update(sid.as_str(), upd).await?;
                    }
                }
                self.wire
                    .send_update(
                        sid.as_str(),
                        SessionUpdate::ReplayComplete(ReplayComplete::new()),
                    )
                    .await?;
            }

            for (owner, notice) in question_notices {
                self.wire.send_update(owner.as_str(), notice).await?;
            }
            let current_state = if running {
                StateUpdate::Running(RunningStateUpdate::new())
            } else {
                StateUpdate::Idle(IdleStateUpdate::new())
            };
            self.wire
                .send_update(sid.as_str(), SessionUpdate::StateUpdate(current_state))
                .await
        }
        .await;

        if let Err(err) = replay_result {
            let mut reg = self.registry.lock().await;
            if let Some(sess) = reg.sessions.get_mut(&sid) {
                sess.replaying = false;
                sess.pending_updates.clear();
            }
            return Err(err.into());
        }

        self.flush_buffered_updates(&sid).await?;

        let config_options = config::config_options(&self.kernel, sess_info.model.as_deref());
        let available_commands = config::available_commands(&self.kernel, &stored_dir);

        Ok(ResumeSessionResponse::new()
            .config_options(config_options)
            .available_commands(available_commands))
    }

    async fn session_list(&self, params: Option<Value>) -> Result<ListSessionsResponse, Error> {
        let req: ListSessionsRequest = match params {
            None => ListSessionsRequest::new(),
            Some(v) => serde_json::from_value(v)?,
        };
        if let Some(cwd) = &req.cwd
            && !cwd.0.is_absolute()
        {
            return Err(Error::invalid_params().data("cwd filter must be an absolute path"));
        }

        let offset = match req.cursor.as_ref() {
            None => 0usize,
            Some(c) => parse_list_cursor(c.as_ref())?,
        };

        let reader = self.kernel.reader().await.map_err(map_kernel_error)?;
        let mut sessions = reader.sessions().map_err(map_store_error)?.val;

        sessions.retain(|s| s.parent_id.is_none() && !is_archived(s));
        if let Some(filter_cwd) = &req.cwd {
            sessions.retain(|s| same_dir(&filter_cwd.0, Path::new(&s.directory)));
        }

        sessions.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| b.id.cmp(&a.id)));

        let total = sessions.len();
        let page: Vec<SessionInfo> = sessions
            .into_iter()
            .skip(offset)
            .take(LIST_PAGE_SIZE)
            .map(|s| {
                let mut info = SessionInfo::new(s.id, PathBuf::from(&s.directory))
                    .updated_at(translate::format_rfc3339_ms(s.updated));
                if !s.title.trim().is_empty() {
                    info = info.title(s.title);
                }
                info
            })
            .collect();

        let next_offset = offset.saturating_add(page.len());
        let next_cursor =
            (next_offset < total).then(|| SessionListCursor::new(format!("offset:{next_offset}")));

        Ok(ListSessionsResponse::new(page).next_cursor(next_cursor))
    }

    async fn session_delete(
        &mut self,
        params: Option<Value>,
    ) -> Result<DeleteSessionResponse, Error> {
        let req: DeleteSessionRequest = parse_params(params)?;
        let sid = req.session_id.0.to_string();

        let res = self.kernel.delete(&sid).await;
        if matches!(res, Ok(()) | Err(KernelError::UnknownSession(_))) {
            detach_session(&self.registry, &sid).await;
        }
        res.map_err(|e| map_session_error(e, &req.session_id))?;

        Ok(DeleteSessionResponse::new())
    }

    async fn session_close(&mut self, id: RequestId, params: Option<Value>) -> std::io::Result<()> {
        let req: CloseSessionRequest = match parse_params(params) {
            Ok(req) => req,
            Err(err) => return self.wire.send_error(Some(id), err).await,
        };
        let sid = req.session_id.0.to_string();

        let (waiter, bridge_running) = {
            let mut reg = self.registry.lock().await;
            let Some(sess) = reg.sessions.get_mut(&sid) else {
                return self.wire.send_result(id, CloseSessionResponse::new()).await;
            };
            let bridge_running = sess.running;
            if self.kernel.running(&sid) || bridge_running {
                let (tx, rx) = oneshot::channel();
                sess.idle_waiter = Some(tx);
                (Some(rx), bridge_running)
            } else {
                (None, false)
            }
        };

        let cancelled_active = match self.kernel.cancel_all_for_close(&sid).await {
            Ok(v) => v,
            Err(err) => return self.wire.send_error(Some(id), map_kernel_error(err)).await,
        };

        let Some(rx) = waiter.filter(|_| bridge_running || cancelled_active) else {
            detach_session(&self.registry, &sid).await;
            return self.wire.send_result(id, CloseSessionResponse::new()).await;
        };

        let registry = Arc::clone(&self.registry);
        let wire = self.wire.clone();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(CLOSE_DRAIN_TIMEOUT, rx).await;
            detach_session(&registry, &sid).await;
            let _ = wire.send_result(id, CloseSessionResponse::new()).await;
        });
        Ok(())
    }

    async fn session_prompt(
        &mut self,
        params: Option<Value>,
        done: Option<oneshot::Sender<StopReason>>,
    ) -> Result<PromptResponse, CallErr> {
        let req: PromptRequest = parse_params(params)?;
        let sid = req.session_id.0.to_string();

        let (cwd, cached_id) = {
            let reg = self.registry.lock().await;
            let Some(sess) = reg.sessions.get(&sid) else {
                return Err(Error::session_not_found(req.session_id).into());
            };
            let cached = req
                .idempotency_key
                .as_ref()
                .and_then(|k| sess.idempotency.get(k.as_str()).cloned());
            (sess.cwd.clone(), cached)
        };

        if let Some(existing_msg_id) = cached_id {
            return Ok(PromptResponse::new(existing_msg_id));
        }

        let (text, files, images) = translate::prompt_to_plasma(&req.prompt).await?;

        let blocks = Some(serde_json::to_value(&req.prompt).map_err(Error::from)?);
        let request_id = match req.idempotency_key.as_ref() {
            Some(key) => format!("acp:{}", key.as_str()),
            None => {
                let n = self.prompt_seq.fetch_add(1, Ordering::Relaxed);
                format!("acp_n_{}_{n}", self.run_nonce)
            }
        };
        let message_id = format!("usr_{request_id}");
        let echo = done.is_none();

        {
            let mut reg = self.registry.lock().await;
            if let Some(sess) = reg.sessions.get_mut(&sid) {
                sess.replaying = true;
                sess.prompts
                    .extend(done.map(|done| PendingPrompt::new(request_id.clone(), done)));
            }
        }

        let trimmed = text.trim();
        let slash = parse_slash_command(trimmed);
        let admitted = if slash.is_some_and(|(name, _)| name == "compact") {
            self.kernel.compact_with_id(&sid, &request_id, blocks).await
        } else if let Some((cmd_name, cmd_args)) = slash
            && self
                .kernel
                .skills(&cwd)
                .find(cmd_name)
                .is_some_and(|s| s.user)
        {
            self.kernel
                .command_with_blocks(&sid, &request_id, cmd_name, cmd_args, files, images, blocks)
                .await
        } else {
            self.kernel
                .prompt_files_with_blocks(&sid, &request_id, &text, files, images, true, blocks)
                .await
        };

        let admission = match admitted {
            Ok(a) => a,
            Err(e) => {
                let mut reg = self.registry.lock().await;
                if let Some(sess) = reg.sessions.get_mut(&sid) {
                    sess.prompts.retain(|p| p.request_id != request_id);
                }
                drop(reg);
                let _ = self.flush_buffered_updates(&sid).await;
                return Err(map_session_error(e, &req.session_id).into());
            }
        };

        if let Some(key) = req.idempotency_key.as_ref() {
            let mut reg = self.registry.lock().await;
            if let Some(sess) = reg.sessions.get_mut(&sid) {
                sess.idempotency
                    .insert(key.as_str().to_owned(), message_id.clone());
            }
        }

        if echo
            && admission != Admission::Duplicate
            && let Err(err) = self
                .wire
                .send_update(
                    sid.as_str(),
                    SessionUpdate::UserMessage(
                        UserMessage::new(message_id.as_str()).content(req.prompt),
                    ),
                )
                .await
        {
            let mut reg = self.registry.lock().await;
            if let Some(sess) = reg.sessions.get_mut(&sid) {
                sess.replaying = false;
                sess.pending_updates.clear();
            }
            return Err(err.into());
        }

        self.flush_buffered_updates(&sid).await?;

        Ok(PromptResponse::new(message_id))
    }

    async fn session_set_config_option(
        &mut self,
        params: Option<Value>,
    ) -> Result<SetSessionConfigOptionResponse, Error> {
        let req: SetSessionConfigOptionRequest = parse_params(params)?;
        let sid = req.session_id.0.to_string();

        {
            let reg = self.registry.lock().await;
            if !reg.sessions.contains_key(&sid) {
                return Err(Error::session_not_found(req.session_id));
            }
        }

        let effective = match req.config_id.0.as_ref() {
            CONFIG_MODEL => {
                let Some(val) = req.value.as_id() else {
                    return Err(Error::invalid_params()
                        .data("`model` config option requires `type: \"id\"`"));
                };
                self.kernel
                    .select_model_for(Some(&sid), Some(val.0.as_ref()), None)
                    .await
                    .map_err(|e| map_session_error(e, &req.session_id))?
                    .1
            }
            CONFIG_THOUGHT_LEVEL => {
                let Some(val) = req.value.as_id() else {
                    return Err(Error::invalid_params()
                        .data("`thought_level` config option requires `type: \"id\"`"));
                };
                self.kernel
                    .select_model_for(Some(&sid), None, Some(val.0.as_ref()))
                    .await
                    .map_err(|e| map_session_error(e, &req.session_id))?
                    .1
            }
            other => {
                return Err(
                    Error::invalid_params().data(format!("unknown config option `{other}`"))
                );
            }
        };

        {
            let mut reg = self.registry.lock().await;
            if let Some(sess) = reg.sessions.get_mut(&sid) {
                sess.model = effective.clone();
            }
        }

        let opts = config::config_options(&self.kernel, effective.as_deref());
        Ok(SetSessionConfigOptionResponse::new(opts))
    }

    async fn tool_call_cancel(
        &mut self,
        params: Option<Value>,
    ) -> Result<CancelToolCallResponse, Error> {
        let req: CancelToolCallRequest = parse_params(params)?;
        let sid = req.session_id.0.as_ref();
        let call_id = req.tool_call_id.0.as_ref();

        let task_id = {
            let reg = self.registry.lock().await;
            let Some(sess) = reg.sessions.get(sid) else {
                return Err(Error::session_not_found(req.session_id));
            };
            sess.cancellable_tools.get(call_id).cloned()
        };

        let Some(task_id) = task_id else {
            return Err(
                Error::invalid_params().data("tool call is unknown, finished, or not cancellable")
            );
        };

        if !self.kernel.cancel_task(&task_id) {
            return Err(Error::invalid_params().data("tool call has already finished"));
        }

        Ok(CancelToolCallResponse::new())
    }

    async fn terminal_cancel(
        &mut self,
        params: Option<Value>,
    ) -> Result<CancelTerminalResponse, Error> {
        let req: CancelTerminalRequest = parse_params(params)?;
        let sid = req.session_id.0.as_ref();
        let tid = req.terminal_id.0.as_ref();

        let cancellable = {
            let reg = self.registry.lock().await;
            let Some(sess) = reg.sessions.get(sid) else {
                return Err(Error::session_not_found(req.session_id));
            };
            sess.cancellable_terminals.contains(tid)
        };

        if !cancellable {
            return Err(
                Error::invalid_params().data("terminal is unknown, exited, or not cancellable")
            );
        }

        if !self.kernel.cancel_task(tid) {
            return Err(Error::invalid_params().data("terminal has already exited"));
        }

        Ok(CancelTerminalResponse::new())
    }

    async fn flush_buffered_updates(&self, sid: &str) -> std::io::Result<()> {
        loop {
            let buffered = {
                let mut reg = self.registry.lock().await;
                let Some(sess) = reg.sessions.get_mut(sid) else {
                    break;
                };
                if sess.pending_updates.is_empty() {
                    sess.replaying = false;
                    sess.answer_prompts();
                    break;
                }
                std::mem::take(&mut sess.pending_updates)
            };
            for (target_sid, upd) in buffered {
                if let Err(err) = self.wire.send_update(target_sid, upd).await {
                    let mut reg = self.registry.lock().await;
                    if let Some(sess) = reg.sessions.get_mut(sid) {
                        sess.replaying = false;
                        sess.pending_updates.clear();
                    }
                    return Err(err);
                }
            }
        }
        Ok(())
    }
}

async fn detach_session(registry: &Mutex<SessionRegistry>, sid: &str) {
    let mut reg = registry.lock().await;
    let mut drop_ids = vec![sid.to_owned()];
    let mut idx = 0;
    while idx < drop_ids.len() {
        let parent = drop_ids[idx].clone();
        idx += 1;
        for (child, p) in &reg.child_parents {
            if p == &parent && !drop_ids.contains(child) {
                drop_ids.push(child.clone());
            }
        }
    }
    for id in &drop_ids {
        reg.sessions.remove(id);
        reg.child_parents.remove(id);
    }
}

fn parse_params<T: DeserializeOwned>(params: Option<Value>) -> Result<T, Error> {
    let val = params.ok_or_else(|| Error::invalid_params().data("missing params object"))?;
    serde_json::from_value(val).map_err(Error::from)
}

fn take_mcp_servers(params: &mut Option<&mut Map<String, Value>>) -> bool {
    params
        .as_mut()
        .and_then(|p| p.remove("mcpServers"))
        .is_some_and(|servers| servers.as_array().is_some_and(|s| !s.is_empty()))
}

fn validate_session_workspace_options(
    has_system_prompt: bool,
    additional_directories: &[AbsolutePath],
) -> Result<(), Error> {
    if has_system_prompt {
        return Err(Error::invalid_params().data("systemPrompt is not supported by this agent"));
    }
    if !additional_directories.is_empty() {
        return Err(
            Error::invalid_params().data("additionalDirectories are not supported by this agent")
        );
    }
    Ok(())
}

fn validate_abs_dir(path: &Path) -> Result<(), Error> {
    if !path.is_absolute() {
        return Err(Error::invalid_params().data("cwd must be an absolute path"));
    }
    if !path.is_dir() {
        return Err(Error::invalid_params().data(format!("cwd does not exist: {}", path.display())));
    }
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn parse_list_cursor(cursor: &str) -> Result<usize, Error> {
    cursor
        .strip_prefix("offset:")
        .and_then(|n| n.parse::<usize>().ok())
        .ok_or_else(|| Error::invalid_params().data("invalid session list cursor"))
}

fn parse_slash_command(trimmed: &str) -> Option<(&str, &str)> {
    let rest = trimmed.strip_prefix('/')?;
    if rest.is_empty() {
        return None;
    }
    match rest.split_once(char::is_whitespace) {
        Some((name, args)) if !name.is_empty() => Some((name, args.trim())),
        None => Some((rest, "")),
        _ => None,
    }
}

fn replay_cost(
    reader: &plasma_store::Reader,
    sid: &str,
    through: i64,
) -> plasma_store::Result<f64> {
    Ok(reader
        .aggregate_of(sid, &[kind::STEP_FINISHED, kind::STEP_FAILED])?
        .iter()
        .filter(|e| e.stream_seq <= through)
        .filter_map(|e| e.data.get("cost").and_then(Value::as_f64))
        .filter(|c| c.is_finite() && *c > 0.0)
        .sum())
}

fn map_store_error(err: plasma_store::Error) -> Error {
    Error::internal_error().data(err.to_string())
}

fn map_kernel_error(err: KernelError) -> Error {
    match err {
        KernelError::UnknownSession(sid) => Error::session_not_found(sid),
        KernelError::NoModel(msg)
        | KernelError::Invalid(msg)
        | KernelError::UnknownCommand(msg) => Error::invalid_params().data(msg),
        KernelError::Provider(
            e @ (plasma_provider::Error::MissingKey { .. } | plasma_provider::Error::Auth(_)),
        ) => Error::auth_required().data(e.to_string()),
        other => Error::internal_error().data(other.to_string()),
    }
}

fn map_session_error(
    err: KernelError,
    session_id: &agent_client_protocol_schema::v2::SessionId,
) -> Error {
    match err {
        KernelError::UnknownSession(_) => Error::session_not_found(session_id.clone()),
        other => map_kernel_error(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plasma_kernel::Config;
    use plasma_store::{NewEvent, Store};
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, BufReader};

    #[test]
    fn resume_cost_stops_at_message_snapshot() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        let step = |id: &str, kind: &str, cost: f64| NewEvent {
            id: id.into(),
            aggregate_id: "s".into(),
            kind: kind.into(),
            version: 1,
            data: json!({"cost": cost}),
        };
        store.append(vec![
            step("first", kind::STEP_FINISHED, 1.0),
            step("retry", kind::STEP_FAILED, 0.5),
        ])?;
        let reader = store.reader()?;
        let snapshot = reader.messages("s")?;
        store.append(vec![step("later", kind::STEP_FINISHED, 2.0)])?;
        assert_eq!(replay_cost(&reader, "s", snapshot.at)?, 1.5);
        assert_eq!(replay_cost(&reader, "s", reader.head()?)?, 3.5);
        Ok(())
    }

    #[tokio::test]
    async fn a_draining_close_does_not_block_requests_and_still_detaches()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut cfg = Config::new(Vec::new(), dir.path().join("creds"));
        cfg.activity = false;
        cfg.discover = false;
        let kernel = Kernel::open(dir.path(), cfg)?;
        let sid = kernel
            .create(NewSession {
                title: String::new(),
                directory: dir.path().to_string_lossy().into_owned(),
                model: None,
                agent: None,
                parent_id: None,
            })
            .await?;
        let registry = Arc::new(Mutex::new(SessionRegistry::default()));
        registry.lock().await.sessions.insert(
            sid.clone(),
            AttachedSession::new(dir.path().to_path_buf(), 0, None, true, 0.0),
        );
        let (client, server_io) = tokio::io::duplex(64 * 1024);
        let mut srv = Server::new(
            kernel.clone(),
            "test".into(),
            None,
            Arc::clone(&registry),
            Wire::new(server_io),
        );
        srv.initialized = true;
        let req = |id: i64, method: &str, params: Value| Inbound::Request {
            id: RequestId::Number(id),
            method: method.into(),
            params: Some(params),
        };
        let mut lines = BufReader::new(client).lines();

        tokio::time::timeout(
            Duration::from_secs(1),
            srv.handle(req(1, "session/close", json!({ "sessionId": sid }))),
        )
        .await??;
        srv.handle(req(2, "session/list", json!({}))).await?;
        let listed: Value = serde_json::from_str(&lines.next_line().await?.ok_or("eof")?)?;
        assert_eq!(listed["id"], 2);
        assert!(listed.get("error").is_none(), "{listed}");
        assert!(registry.lock().await.sessions.contains_key(&sid));

        let closed = tokio::time::timeout(CLOSE_DRAIN_TIMEOUT * 2, lines.next_line())
            .await??
            .ok_or("eof")?;
        let closed: Value = serde_json::from_str(&closed)?;
        assert_eq!(closed["id"], 1);
        assert!(closed.get("error").is_none(), "{closed}");
        assert!(!registry.lock().await.sessions.contains_key(&sid));

        srv.handle(req(3, "session/close", json!({ "sessionId": sid })))
            .await?;
        let again: Value = serde_json::from_str(&lines.next_line().await?.ok_or("eof")?)?;
        assert_eq!(again["id"], 3);
        assert!(again.get("error").is_none(), "{again}");

        kernel.shutdown().await;
        Ok(())
    }
}
