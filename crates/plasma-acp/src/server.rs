//! ACP v2 JSON-RPC request and notification handlers backed by Plasma's `Kernel`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use agent_client_protocol_schema::ProtocolVersion;
use agent_client_protocol_schema::v2::{
    AGENT_METHOD_NAMES, AgentCapabilities, CancelRequestNotification, CancelSessionNotification,
    CancelTerminalRequest, CancelTerminalResponse, CancelToolCallRequest, CancelToolCallResponse,
    CloseSessionRequest, CloseSessionResponse, DeleteSessionRequest, DeleteSessionResponse, Error,
    IdleStateUpdate, Implementation, InitializeRequest, InitializeResponse, ListSessionsRequest,
    ListSessionsResponse, McpCapabilities, McpHttpCapabilities, McpServer, McpStdioCapabilities,
    NewSessionRequest, NewSessionResponse, PROTOCOL_LEVEL_METHOD_NAMES, PromptCapabilities,
    PromptEmbeddedContextCapabilities, PromptRequest, PromptResponse, ReplayComplete, ReplayFrom,
    RequestId, ResumeSessionRequest, ResumeSessionResponse, RunningStateUpdate,
    SessionCapabilities, SessionDeleteCapabilities, SessionInfo, SessionListCursor, SessionUpdate,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse, StateUpdate, StopReason,
    UserMessage,
};
use plasma_kernel::todo::TodoItem;
use plasma_kernel::{Admission, Error as KernelError, Kernel, NewSession, kind};
use plasma_mcp::{ServerCfg as McpServerCfg, Transport as McpTransport};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::AsyncWrite;
use tokio::sync::{Mutex, oneshot};

use crate::bridge::{AttachedSession, SessionRegistry};
use crate::config::{self, CONFIG_MODEL, CONFIG_THOUGHT_LEVEL};
use crate::rpc::{Inbound, Wire};
use crate::translate;

const LIST_PAGE_SIZE: usize = 50;
const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

/// Stateful ACP v2 connection handler.
pub(crate) struct Server<W> {
    kernel: Kernel,
    version: String,
    base_mcp: Vec<McpServerCfg>,
    registry: Arc<Mutex<SessionRegistry>>,
    wire: Wire<W>,
    initialized: bool,
    prompt_seq: AtomicU64,
}

impl<W: AsyncWrite + Unpin + Send> Server<W> {
    pub(crate) fn new(
        kernel: Kernel,
        version: String,
        base_mcp: Vec<McpServerCfg>,
        registry: Arc<Mutex<SessionRegistry>>,
        wire: Wire<W>,
    ) -> Self {
        Self {
            kernel,
            version,
            base_mcp,
            registry,
            wire,
            initialized: false,
            prompt_seq: AtomicU64::new(1),
        }
    }

    /// Processes one parsed NDJSON message.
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
            let Ok(req) = parse_params::<CancelSessionNotification>(params) else {
                return;
            };
            let sid = req.session_id.0.as_ref();
            let _ = self.kernel.interrupt(sid);
        } else if method == PROTOCOL_LEVEL_METHOD_NAMES.cancel_request {
            // `$/cancel_request`: ignore unknown or already-answered request IDs per spec.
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
            match self.initialize(params) {
                Ok(resp) => return self.wire.send_result(id, resp).await,
                Err(err) => return self.wire.send_error(Some(id), err).await,
            }
        }

        if !self.initialized {
            return self
                .wire
                .send_error(
                    Some(id),
                    Error::invalid_request().data("connection must be initialized before calling session methods"),
                )
                .await;
        }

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
                let res = self.session_list(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_delete => {
                let res = self.session_delete(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_close => {
                let res = self.session_close(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_prompt => {
                let res = self.session_prompt(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.session_set_config_option => {
                let res = self.session_set_config_option(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.tool_call_cancel => {
                let res = self.tool_call_cancel(params).await;
                self.reply(id, res).await
            }
            m if m == AGENT_METHOD_NAMES.terminal_cancel => {
                let res = self.terminal_cancel(params).await;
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
        res: Result<T, Error>,
    ) -> std::io::Result<()> {
        match res {
            Ok(v) => self.wire.send_result(id, v).await,
            Err(e) => self.wire.send_error(Some(id), e).await,
        }
    }

    fn initialize(&mut self, params: Option<Value>) -> Result<InitializeResponse, Error> {
        let req: InitializeRequest = parse_params(params)?;
        if req.protocol_version < ProtocolVersion::V2 {
            return Err(Error::unsupported_protocol_version(
                req.protocol_version,
                &[ProtocolVersion::V2],
            ));
        }

        self.initialized = true;

        let capabilities = AgentCapabilities::new().session(
            SessionCapabilities::new()
                .delete(SessionDeleteCapabilities::new())
                .prompt(
                    PromptCapabilities::new()
                        .embedded_context(PromptEmbeddedContextCapabilities::new()),
                )
                .mcp(
                    McpCapabilities::new()
                        .stdio(McpStdioCapabilities::new())
                        .http(McpHttpCapabilities::new()),
                ),
        );

        let info = Implementation::new("plasma", &self.version).title("Plasma");
        Ok(InitializeResponse::new(ProtocolVersion::V2, info).capabilities(capabilities))
    }

    async fn session_new(&mut self, params: Option<Value>) -> Result<NewSessionResponse, Error> {
        let req: NewSessionRequest = parse_params(params)?;
        validate_abs_dir(&req.cwd.0)?;
        if req.system_prompt.is_some() {
            return Err(Error::invalid_params()
                .data("systemPrompt is not supported by this agent"));
        }
        let extra_mcp = validate_mcp_servers(&req.mcp_servers, &req.cwd.0)?;
        if !extra_mcp.is_empty() {
            self.apply_mcp_servers(extra_mcp).await;
        }

        let cwd_str = req.cwd.0.to_string_lossy().into_owned();
        let sid = self
            .kernel
            .create(NewSession {
                title: String::new(),
                directory: cwd_str,
                model: None,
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
                AttachedSession::new(req.cwd.0.clone(), snap.at, active_model.clone(), false),
            );
        }

        let config_options = config::config_options(&self.kernel, active_model.as_deref());
        let available_commands = config::available_commands(&self.kernel, &req.cwd.0);

        Ok(NewSessionResponse::new(sid)
            .config_options(config_options)
            .available_commands(available_commands))
    }

    async fn session_resume(
        &mut self,
        params: Option<Value>,
    ) -> Result<ResumeSessionResponse, Error> {
        let req: ResumeSessionRequest = parse_params(params)?;
        if !req.cwd.0.is_absolute() {
            return Err(Error::invalid_params().data("cwd must be an absolute path"));
        }
        if req.system_prompt.is_some() {
            return Err(Error::invalid_params()
                .data("systemPrompt is not supported by this agent"));
        }
        let replay_start = match &req.replay_from {
            None => false,
            Some(ReplayFrom::Start(_)) => true,
            Some(_) => {
                return Err(Error::invalid_params()
                    .data("unsupported replayFrom cursor; only `start` is supported"));
            }
        };
        let extra_mcp = validate_mcp_servers(&req.mcp_servers, &req.cwd.0)?;
        if !extra_mcp.is_empty() {
            self.apply_mcp_servers(extra_mcp).await;
        }

        let sid = req.session_id.0.to_string();
        let reader = self.kernel.reader().await.map_err(map_kernel_error)?;
        let Some(sess_info) = reader.session(&sid).map_err(map_store_error)?.val else {
            return Err(Error::session_not_found(req.session_id));
        };

        let stored_dir = PathBuf::from(&sess_info.directory);
        if !same_dir(&req.cwd.0, &stored_dir) {
            return Err(Error::invalid_params()
                .data("cwd does not match the resumed session's working directory"));
        }

        let msg_snap = reader.messages(&sid).map_err(map_store_error)?;
        let replay_floor = msg_snap.at;

        if replay_start {
            for msg in &msg_snap.val {
                for upd in translate::replay_message(msg, &stored_dir) {
                    let _ = self.wire.send_update(sid.as_str(), upd).await;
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
                let _ = self
                    .wire
                    .send_update(
                        sid.as_str(),
                        SessionUpdate::PlanUpdate(translate::todos_to_plan(&items)),
                    )
                    .await;
            }
            let _ = self
                .wire
                .send_update(sid.as_str(), SessionUpdate::ReplayComplete(ReplayComplete::new()))
                .await;
        }

        let running = self.kernel.running(&sid);
        // ACP v2 requirement: MUST send a current `state_update` after any replay and
        // before responding to `session/resume`, even when no replay was requested.
        let current_state = if running {
            StateUpdate::Running(RunningStateUpdate::new())
        } else {
            StateUpdate::Idle(IdleStateUpdate::new())
        };
        let _ = self
            .wire
            .send_update(sid.as_str(), SessionUpdate::StateUpdate(current_state))
            .await;

        {
            let mut reg = self.registry.lock().await;
            reg.sessions.insert(
                sid.clone(),
                AttachedSession::new(
                    stored_dir.clone(),
                    replay_floor,
                    sess_info.model.clone(),
                    running,
                ),
            );
        }

        let config_options = config::config_options(&self.kernel, sess_info.model.as_deref());
        let available_commands = config::available_commands(&self.kernel, &stored_dir);

        Ok(ResumeSessionResponse::new()
            .config_options(config_options)
            .available_commands(available_commands))
    }

    async fn session_list(
        &self,
        params: Option<Value>,
    ) -> Result<ListSessionsResponse, Error> {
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

        // Exclude child subagent sessions and optionally filter by cwd.
        sessions.retain(|s| s.parent_id.is_none());
        if let Some(filter_cwd) = &req.cwd {
            sessions.retain(|s| same_dir(&filter_cwd.0, Path::new(&s.directory)));
        }

        // Most recent activity first per ACP v2 spec.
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
        let next_cursor = (next_offset < total)
            .then(|| SessionListCursor::new(format!("offset:{next_offset}")));

        Ok(ListSessionsResponse::new(page).next_cursor(next_cursor))
    }

    async fn session_delete(
        &mut self,
        params: Option<Value>,
    ) -> Result<DeleteSessionResponse, Error> {
        let req: DeleteSessionRequest = parse_params(params)?;
        let sid = req.session_id.0.to_string();

        {
            let mut reg = self.registry.lock().await;
            reg.sessions.remove(&sid);
            reg.child_parents.retain(|_, parent| parent != &sid);
        }

        self.kernel
            .delete(&sid)
            .await
            .map_err(|e| map_session_error(e, &req.session_id))?;

        Ok(DeleteSessionResponse::new())
    }

    async fn session_close(
        &mut self,
        params: Option<Value>,
    ) -> Result<CloseSessionResponse, Error> {
        let req: CloseSessionRequest = parse_params(params)?;
        let sid = req.session_id.0.to_string();

        // Cancel background tasks owned by this session.
        if let Ok(tasks) = self.kernel.tasks(&sid).await {
            for t in tasks {
                if !t.done() {
                    let _ = self.kernel.cancel_task(&t.id);
                }
            }
        }

        // If foreground work is active on this attached session, cancel it and wait
        // for the bridge to emit final updates + `idle` with `stopReason: "cancelled"`.
        let waiter = {
            let mut reg = self.registry.lock().await;
            let Some(sess) = reg.sessions.get_mut(&sid) else {
                // Closing an unknown or inactive session succeeds per ACP v2 spec.
                return Ok(CloseSessionResponse::new());
            };
            if self.kernel.running(&sid) || sess.running {
                let (tx, rx) = oneshot::channel();
                sess.idle_waiter = Some(tx);
                Some(rx)
            } else {
                None
            }
        };

        if let Some(rx) = waiter {
            let _ = self.kernel.interrupt(&sid);
            if tokio::time::timeout(CLOSE_DRAIN_TIMEOUT, rx).await.is_err() {
                let _ = self
                    .wire
                    .send_update(
                        sid.as_str(),
                        SessionUpdate::StateUpdate(StateUpdate::Idle(
                            IdleStateUpdate::new().stop_reason(StopReason::Cancelled),
                        )),
                    )
                    .await;
            }
        }

        {
            let mut reg = self.registry.lock().await;
            reg.sessions.remove(&sid);
            reg.child_parents.retain(|_, parent| parent != &sid);
        }

        Ok(CloseSessionResponse::new())
    }

    async fn session_prompt(&mut self, params: Option<Value>) -> Result<PromptResponse, Error> {
        let req: PromptRequest = parse_params(params)?;
        let sid = req.session_id.0.to_string();

        let (cwd, cached_id) = {
            let reg = self.registry.lock().await;
            let Some(sess) = reg.sessions.get(&sid) else {
                return Err(Error::session_not_found(req.session_id));
            };
            let cached = req
                .idempotency_key
                .as_ref()
                .and_then(|k| sess.idempotency.get(k.as_str()).cloned());
            (sess.cwd.clone(), cached)
        };

        // Replay of an already-recorded idempotent submission returns the original messageId.
        if let Some(existing_msg_id) = cached_id {
            return Ok(PromptResponse::new(existing_msg_id));
        }

        let (text, files) = translate::prompt_to_plasma(&req.prompt)?;

        let request_id = match req.idempotency_key.as_ref() {
            Some(key) => format!("acp:{}", key.as_str()),
            None => {
                let n = self.prompt_seq.fetch_add(1, Ordering::Relaxed);
                format!("acp_n_{n}")
            }
        };
        let message_id = format!("usr_{request_id}");

        let trimmed = text.trim();
        let admission = if trimmed == "/compact" || trimmed.starts_with("/compact ") {
            let _cid = self
                .kernel
                .compact(&sid)
                .await
                .map_err(|e| map_session_error(e, &req.session_id))?;
            Admission::Started
        } else if let Some((cmd_name, cmd_args)) = parse_slash_command(trimmed)
            && self
                .kernel
                .skills(&cwd)
                .find(cmd_name)
                .is_some_and(|s| s.user)
        {
            self.kernel
                .command(&sid, &request_id, cmd_name, cmd_args)
                .await
                .map_err(|e| map_session_error(e, &req.session_id))?
        } else {
            self.kernel
                .prompt_files(&sid, &request_id, &text, files, true)
                .await
                .map_err(|e| map_session_error(e, &req.session_id))?
        };

        if let Some(key) = req.idempotency_key.as_ref() {
            let mut reg = self.registry.lock().await;
            if let Some(sess) = reg.sessions.get_mut(&sid) {
                sess.idempotency
                    .insert(key.as_str().to_owned(), message_id.clone());
            }
        }

        // Echo the user message once (duplicates were already echoed when originally inserted).
        if admission != Admission::Duplicate {
            let _ = self
                .wire
                .send_update(
                    sid.as_str(),
                    SessionUpdate::UserMessage(
                        UserMessage::new(message_id.as_str()).content(req.prompt),
                    ),
                )
                .await;
        }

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
                    .map_err(|e| map_config_error(e, &req.session_id))?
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
                    .map_err(|e| map_config_error(e, &req.session_id))?
                    .1
            }
            other => {
                return Err(Error::invalid_params()
                    .data(format!("unknown config option `{other}`")));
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
            return Err(Error::invalid_params()
                .data("tool call is unknown, finished, or not cancellable"));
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

        let task_id = {
            let reg = self.registry.lock().await;
            let Some(sess) = reg.sessions.get(sid) else {
                return Err(Error::session_not_found(req.session_id));
            };
            sess.cancellable_terminals.get(tid).cloned()
        };

        let Some(task_id) = task_id else {
            return Err(Error::invalid_params()
                .data("terminal is unknown, exited, or not cancellable"));
        };

        if !self.kernel.cancel_task(&task_id) {
            return Err(Error::invalid_params().data("terminal has already exited"));
        }

        Ok(CancelTerminalResponse::new())
    }

    async fn apply_mcp_servers(&self, extra: Vec<McpServerCfg>) {
        let mut combined = self.base_mcp.clone();
        for server in extra {
            combined.retain(|s| s.name != server.name);
            combined.push(server);
        }
        self.kernel
            .mcp_apply(plasma_kernel::mcpcfg::Resolved {
                run: combined,
                off: Vec::new(),
            })
            .await;
    }
}

fn parse_params<T: DeserializeOwned>(params: Option<Value>) -> Result<T, Error> {
    let val = params.ok_or_else(|| Error::invalid_params().data("missing params object"))?;
    serde_json::from_value(val).map_err(Error::from)
}

fn validate_abs_dir(path: &Path) -> Result<(), Error> {
    if !path.is_absolute() {
        return Err(Error::invalid_params().data("cwd must be an absolute path"));
    }
    if !path.is_dir() {
        return Err(
            Error::invalid_params().data(format!("cwd does not exist: {}", path.display()))
        );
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

fn validate_mcp_servers(servers: &[McpServer], cwd: &Path) -> Result<Vec<McpServerCfg>, Error> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(servers.len());

    for server in servers {
        match server {
            McpServer::Stdio(s) => {
                if !seen.insert(s.name.clone()) {
                    return Err(Error::invalid_params()
                        .data(format!("duplicate MCP server name `{}`", s.name)));
                }
                if !s.command.0.is_absolute() {
                    return Err(Error::invalid_params().data(format!(
                        "MCP stdio server `{}` command must be an absolute path",
                        s.name
                    )));
                }
                let env: Vec<(String, String)> = s
                    .env
                    .iter()
                    .map(|e| (e.name.clone(), e.value.clone()))
                    .collect();
                out.push(McpServerCfg {
                    name: s.name.clone(),
                    transport: McpTransport::Stdio {
                        command: s.command.0.to_string_lossy().into_owned(),
                        args: s.args.clone(),
                        env,
                        cwd: Some(cwd.to_path_buf()),
                    },
                    tools: None,
                    timeout: Duration::from_secs(60),
                });
            }
            McpServer::Http(h) => {
                if !seen.insert(h.name.clone()) {
                    return Err(Error::invalid_params()
                        .data(format!("duplicate MCP server name `{}`", h.name)));
                }
                let headers: Vec<(String, String)> = h
                    .headers
                    .iter()
                    .map(|hdr| (hdr.name.clone(), hdr.value.clone()))
                    .collect();
                out.push(McpServerCfg {
                    name: h.name.clone(),
                    transport: McpTransport::Http {
                        url: h.url.clone(),
                        headers,
                    },
                    tools: None,
                    timeout: Duration::from_secs(60),
                });
            }
            _ => {
                return Err(Error::invalid_params()
                    .data("unsupported MCP server transport (supported: stdio, http)"));
            }
        }
    }

    Ok(out)
}

fn map_store_error(err: plasma_store::Error) -> Error {
    Error::internal_error().data(err.to_string())
}

fn map_kernel_error(err: KernelError) -> Error {
    match err {
        KernelError::UnknownSession(sid) => Error::session_not_found(sid),
        KernelError::Invalid(msg) | KernelError::UnknownCommand(msg) => {
            Error::invalid_params().data(msg)
        }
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

fn map_config_error(
    err: KernelError,
    session_id: &agent_client_protocol_schema::v2::SessionId,
) -> Error {
    match err {
        KernelError::UnknownSession(_) => Error::session_not_found(session_id.clone()),
        KernelError::NoModel(msg) | KernelError::Invalid(msg) => Error::invalid_params().data(msg),
        other => Error::internal_error().data(other.to_string()),
    }
}
