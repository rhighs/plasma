//! Typed in-process operations for the Plasma client.

use crate::error::{Error, Result};
use crate::location::LocationQuery;
use crate::types::{
    AclpDraft, AclpInfo, AclpProbe, AgentInfo, AttemptStatus, CommandAttempt, CommandInfo,
    CompactionSettings, ConfigEntry, ContextBreakdown, FileDiff, FileEntry, FormAnswer, FormInfo,
    InboxUser, IntegrationInfo, InterruptResponse, LocationInfo, LocationList, McpCandidate,
    McpConfig, McpDraft, McpImported, McpLogin, McpSaved, McpServer, MessagePage, ModelInfo,
    ModelRef, ModelSelection, ModelSelectionUpdate, OAuthAttempt, PermissionReply,
    PermissionRequest, ProviderInfo, ProviderPatch, RetryResponse, ServerInfo, SessionInfo,
    SessionPage, SkillInfo, SkillSettings, SkillSettingsPatch, TaskInfo, ToolsInfo, VcsFileStatus,
    VcsInfo,
};
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use url::Url;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

fn unimplemented<T: Send + 'static>(op: &'static str) -> BoxFuture<'static, Result<T>> {
    Box::pin(async move {
        Err(Error::Rejected {
            status: 501,
            message: format!("{op} is not implemented"),
        })
    })
}

/// Typed in-process backend implemented by the local kernel adapter (and test doubles).
pub trait Backend: Send + Sync {
    fn server_info(&self) -> BoxFuture<'_, Result<ServerInfo>> {
        unimplemented("server_info")
    }
    fn model_selection(&self) -> BoxFuture<'_, Result<ModelSelection>> {
        unimplemented("model_selection")
    }
    fn select_model<'a>(
        &'a self,
        _update: &'a ModelSelectionUpdate,
    ) -> BoxFuture<'a, Result<ModelSelection>> {
        unimplemented("select_model")
    }
    fn config<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<ConfigEntry>>> {
        unimplemented("config")
    }
    fn location<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<LocationInfo>> {
        unimplemented("location")
    }
    fn vcs<'a>(&'a self, _location: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<VcsInfo>> {
        unimplemented("vcs")
    }
    fn reload_location(&self) -> BoxFuture<'_, Result<()>> {
        unimplemented("reload_location")
    }
    fn sessions<'a>(&'a self, _query: &'a SessionListQuery) -> BoxFuture<'a, Result<SessionPage>> {
        unimplemented("sessions")
    }
    fn create_session<'a>(
        &'a self,
        _request: &'a SessionCreateRequest,
    ) -> BoxFuture<'a, Result<SessionInfo>> {
        unimplemented("create_session")
    }
    fn active_sessions(&self) -> BoxFuture<'_, Result<Vec<String>>> {
        unimplemented("active_sessions")
    }
    fn session<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<SessionInfo>> {
        unimplemented("session")
    }
    fn messages<'a>(
        &'a self,
        _session_id: &'a str,
        _query: &'a MessageListQuery,
    ) -> BoxFuture<'a, Result<MessagePage>> {
        unimplemented("messages")
    }
    fn prompt<'a>(
        &'a self,
        _session_id: &'a str,
        _request: &'a PromptRequest,
    ) -> BoxFuture<'a, Result<InboxUser>> {
        unimplemented("prompt")
    }
    fn command<'a>(
        &'a self,
        _session_id: &'a str,
        _request: &'a CommandRequest,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("command")
    }
    fn shell<'a>(&'a self, _session_id: &'a str, _command: &'a str) -> BoxFuture<'a, Result<()>> {
        unimplemented("shell")
    }
    fn user_shell<'a>(
        &'a self,
        _session_id: &'a str,
        _command: &'a str,
        _background: bool,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("user_shell")
    }
    fn switch_model<'a>(
        &'a self,
        _session_id: &'a str,
        _model: &'a ModelRef,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("switch_model")
    }
    fn input<'a>(
        &'a self,
        _session_id: &'a str,
        _request_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<crate::InputReceipt>>> {
        unimplemented("input")
    }
    fn interrupt<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<InterruptResponse>> {
        unimplemented("interrupt")
    }
    fn permissions<'a>(
        &'a self,
        _session_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PermissionRequest>>> {
        unimplemented("permissions")
    }
    fn reply_permission<'a>(
        &'a self,
        _session_id: &'a str,
        _request_id: &'a str,
        _reply: PermissionReply,
        _message: Option<&'a str>,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("reply_permission")
    }
    fn reply_permission_project<'a>(
        &'a self,
        _session_id: &'a str,
        _request_id: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("reply_permission_project")
    }
    fn forms<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<Vec<FormInfo>>> {
        unimplemented("forms")
    }
    fn reply_form<'a>(
        &'a self,
        _session_id: &'a str,
        _form_id: &'a str,
        _answer: FormAnswer,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("reply_form")
    }
    fn cancel_form<'a>(
        &'a self,
        _session_id: &'a str,
        _form_id: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("cancel_form")
    }
    fn questions(&self) -> BoxFuture<'_, Result<Vec<FormInfo>>> {
        unimplemented("questions")
    }
    fn reply_question<'a>(
        &'a self,
        _question_id: &'a str,
        _answer: FormAnswer,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("reply_question")
    }
    fn cancel_question<'a>(&'a self, _question_id: &'a str) -> BoxFuture<'a, Result<()>> {
        unimplemented("cancel_question")
    }
    fn commands<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<CommandInfo>>> {
        unimplemented("commands")
    }
    fn models<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<ModelInfo>>> {
        unimplemented("models")
    }
    fn aclp<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<AclpInfo>>> {
        unimplemented("aclp")
    }
    fn aclp_set<'a>(
        &'a self,
        _name: &'a str,
        _enabled: bool,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<AclpInfo>> {
        unimplemented("aclp_set")
    }
    fn aclp_test<'a>(
        &'a self,
        _name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<AclpProbe>> {
        unimplemented("aclp_test")
    }
    fn aclp_add<'a>(
        &'a self,
        _draft: &'a AclpDraft,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<AclpInfo>> {
        unimplemented("aclp_add")
    }
    fn aclp_remove<'a>(
        &'a self,
        _name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("aclp_remove")
    }
    fn mcp_config<'a>(
        &'a self,
        _name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpConfig>> {
        unimplemented("mcp_config")
    }
    fn mcp_set<'a>(
        &'a self,
        _name: &'a str,
        _draft: &'a McpDraft,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpSaved>> {
        unimplemented("mcp_set")
    }
    fn mcp_remove<'a>(
        &'a self,
        _name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("mcp_remove")
    }
    fn mcp_login<'a>(
        &'a self,
        _name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpLogin>> {
        unimplemented("mcp_login")
    }
    fn mcp_logout<'a>(
        &'a self,
        _name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("mcp_logout")
    }
    fn mcp_candidates<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<McpCandidate>>> {
        unimplemented("mcp_candidates")
    }
    fn mcp_import<'a>(
        &'a self,
        _ids: &'a [String],
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<McpImported>>> {
        unimplemented("mcp_import")
    }
    fn agents<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<AgentInfo>>> {
        unimplemented("agents")
    }
    fn tasks<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<Vec<TaskInfo>>> {
        unimplemented("tasks")
    }
    fn task<'a>(&'a self, _task_id: &'a str) -> BoxFuture<'a, Result<TaskInfo>> {
        unimplemented("task")
    }
    fn cancel_task<'a>(&'a self, _task_id: &'a str) -> BoxFuture<'a, Result<TaskInfo>> {
        unimplemented("cancel_task")
    }
    fn restart_task<'a>(&'a self, _task_id: &'a str) -> BoxFuture<'a, Result<TaskInfo>> {
        unimplemented("restart_task")
    }
    fn find_files<'a>(
        &'a self,
        _query: &'a str,
        _limit: u32,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<LocationList<FileEntry>>> {
        unimplemented("find_files")
    }
    fn vcs_status<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<VcsFileStatus>>> {
        unimplemented("vcs_status")
    }
    fn update_session<'a>(
        &'a self,
        _session_id: &'a str,
        _update: &'a SessionUpdate,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("update_session")
    }
    fn move_session<'a>(
        &'a self,
        _session_id: &'a str,
        _directory: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("move_session")
    }
    fn synthetic<'a>(
        &'a self,
        _session_id: &'a str,
        _request: &'a SyntheticRequest,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("synthetic")
    }
    fn compact<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<()>> {
        unimplemented("compact")
    }
    fn retry<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<RetryResponse>> {
        unimplemented("retry")
    }
    fn cancel_inbox<'a>(
        &'a self,
        _session_id: &'a str,
        _inbox_id: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("cancel_inbox")
    }
    fn wait_idle<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<()>> {
        unimplemented("wait_idle")
    }
    fn skills<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<SkillInfo>>> {
        unimplemented("skills")
    }
    fn skill_settings(&self) -> BoxFuture<'_, Result<SkillSettings>> {
        unimplemented("skill_settings")
    }
    fn set_skill_settings<'a>(
        &'a self,
        _patch: &'a SkillSettingsPatch,
    ) -> BoxFuture<'a, Result<SkillSettings>> {
        unimplemented("set_skill_settings")
    }
    fn set_compaction_at(&self, _at: u8) -> BoxFuture<'_, Result<CompactionSettings>> {
        unimplemented("set_compaction_at")
    }
    fn mcp_servers<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<McpServer>>> {
        unimplemented("mcp_servers")
    }
    fn mcp_connect<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _server: &'a str,
        _connect: bool,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("mcp_connect")
    }
    fn integrations<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<IntegrationInfo>>> {
        unimplemented("integrations")
    }
    fn connect_key<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _integration: &'a str,
        _key: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("connect_key")
    }
    fn providers<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<ProviderInfo>>> {
        unimplemented("providers")
    }
    fn provider<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _provider: &'a str,
    ) -> BoxFuture<'a, Result<ProviderInfo>> {
        unimplemented("provider")
    }
    fn create_provider<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _provider: &'a str,
        _body: &'a ProviderPatch,
    ) -> BoxFuture<'a, Result<ProviderInfo>> {
        unimplemented("create_provider")
    }
    fn update_provider<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _provider: &'a str,
        _body: &'a ProviderPatch,
    ) -> BoxFuture<'a, Result<ProviderInfo>> {
        unimplemented("update_provider")
    }
    fn delete_provider<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _provider: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("delete_provider")
    }
    fn connect_custom<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _integration: &'a str,
        _base_url: &'a str,
        _key: Option<&'a str>,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("connect_custom")
    }
    fn connect_oauth<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _integration: &'a str,
        _method: &'a str,
    ) -> BoxFuture<'a, Result<OAuthAttempt>> {
        unimplemented("connect_oauth")
    }
    fn oauth_status<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _integration: &'a str,
        _attempt: &'a str,
    ) -> BoxFuture<'a, Result<AttemptStatus>> {
        unimplemented("oauth_status")
    }
    fn complete_oauth<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _integration: &'a str,
        _attempt: &'a str,
        _code: Option<&'a str>,
    ) -> BoxFuture<'a, Result<()>> {
        unimplemented("complete_oauth")
    }
    fn connect_command<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _integration: &'a str,
        _method: &'a str,
    ) -> BoxFuture<'a, Result<CommandAttempt>> {
        unimplemented("connect_command")
    }
    fn command_status<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        _integration: &'a str,
        _attempt: &'a str,
    ) -> BoxFuture<'a, Result<AttemptStatus>> {
        unimplemented("command_status")
    }
    fn context_breakdown<'a>(
        &'a self,
        _session_id: &'a str,
    ) -> BoxFuture<'a, Result<ContextBreakdown>> {
        unimplemented("context_breakdown")
    }
    fn session_tools<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<ToolsInfo>> {
        unimplemented("session_tools")
    }
    fn session_diff<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Result<Vec<FileDiff>>> {
        unimplemented("session_diff")
    }
}

/// Typed operations against one in-process backend.
#[derive(Clone)]
pub struct Client {
    backend: Arc<dyn Backend>,
}

impl Client {
    pub fn new(backend: impl Backend + 'static) -> Self {
        Self {
            backend: Arc::new(backend),
        }
    }

    pub async fn server_info(&self) -> Result<ServerInfo> {
        self.backend.server_info().await
    }
    pub async fn model_selection(&self) -> Result<ModelSelection> {
        self.backend.model_selection().await
    }
    pub async fn select_model(&self, update: &ModelSelectionUpdate) -> Result<ModelSelection> {
        self.backend.select_model(update).await
    }
    pub async fn config(&self, location: Option<&LocationQuery>) -> Result<Vec<ConfigEntry>> {
        self.backend.config(location).await
    }
    pub async fn location(&self, location: Option<&LocationQuery>) -> Result<LocationInfo> {
        self.backend.location(location).await
    }
    pub async fn vcs(&self, location: Option<&LocationQuery>) -> Result<VcsInfo> {
        self.backend.vcs(location).await
    }
    pub async fn reload_location(&self) -> Result<()> {
        self.backend.reload_location().await
    }
    pub async fn sessions(&self, query: &SessionListQuery) -> Result<SessionPage> {
        self.backend.sessions(query).await
    }
    pub async fn create_session(&self, request: &SessionCreateRequest) -> Result<SessionInfo> {
        self.backend.create_session(request).await
    }
    pub async fn active_sessions(&self) -> Result<Vec<String>> {
        self.backend.active_sessions().await
    }
    pub async fn session(&self, session_id: &str) -> Result<SessionInfo> {
        self.backend.session(session_id).await
    }
    pub async fn messages(
        &self,
        session_id: &str,
        query: &MessageListQuery,
    ) -> Result<MessagePage> {
        self.backend.messages(session_id, query).await
    }
    pub async fn prompt(&self, session_id: &str, request: &PromptRequest) -> Result<InboxUser> {
        self.backend.prompt(session_id, request).await
    }
    pub async fn command(&self, session_id: &str, request: &CommandRequest) -> Result<()> {
        self.backend.command(session_id, request).await
    }
    pub async fn shell(&self, session_id: &str, command: &str) -> Result<()> {
        self.backend.shell(session_id, command).await
    }
    pub async fn user_shell(
        &self,
        session_id: &str,
        command: &str,
        background: bool,
    ) -> Result<()> {
        self.backend
            .user_shell(session_id, command, background)
            .await
    }
    pub async fn switch_model(&self, session_id: &str, model: &ModelRef) -> Result<()> {
        self.backend.switch_model(session_id, model).await
    }
    pub async fn input(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<crate::InputReceipt>> {
        self.backend.input(session_id, request_id).await
    }
    pub async fn interrupt(&self, session_id: &str) -> Result<InterruptResponse> {
        self.backend.interrupt(session_id).await
    }
    pub async fn permissions(&self, session_id: &str) -> Result<Vec<PermissionRequest>> {
        self.backend.permissions(session_id).await
    }
    pub async fn reply_permission(
        &self,
        session_id: &str,
        request_id: &str,
        reply: PermissionReply,
        message: Option<&str>,
    ) -> Result<()> {
        self.backend
            .reply_permission(session_id, request_id, reply, message)
            .await
    }
    pub async fn reply_permission_project(&self, session_id: &str, request_id: &str) -> Result<()> {
        self.backend
            .reply_permission_project(session_id, request_id)
            .await
    }
    pub async fn forms(&self, session_id: &str) -> Result<Vec<FormInfo>> {
        self.backend.forms(session_id).await
    }
    pub async fn reply_form(
        &self,
        session_id: &str,
        form_id: &str,
        answer: FormAnswer,
    ) -> Result<()> {
        self.backend.reply_form(session_id, form_id, answer).await
    }
    pub async fn cancel_form(&self, session_id: &str, form_id: &str) -> Result<()> {
        self.backend.cancel_form(session_id, form_id).await
    }
    pub async fn questions(&self) -> Result<Vec<FormInfo>> {
        self.backend.questions().await
    }
    pub async fn reply_question(&self, question_id: &str, answer: FormAnswer) -> Result<()> {
        self.backend.reply_question(question_id, answer).await
    }
    pub async fn cancel_question(&self, question_id: &str) -> Result<()> {
        self.backend.cancel_question(question_id).await
    }
    pub async fn commands(&self, location: Option<&LocationQuery>) -> Result<Vec<CommandInfo>> {
        self.backend.commands(location).await
    }
    pub async fn models(&self, location: Option<&LocationQuery>) -> Result<Vec<ModelInfo>> {
        self.backend.models(location).await
    }
    pub async fn aclp(&self, location: Option<&LocationQuery>) -> Result<Vec<AclpInfo>> {
        self.backend.aclp(location).await
    }
    pub async fn aclp_set(
        &self,
        name: &str,
        enabled: bool,
        location: Option<&LocationQuery>,
    ) -> Result<AclpInfo> {
        self.backend.aclp_set(name, enabled, location).await
    }
    pub async fn aclp_test(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<AclpProbe> {
        self.backend.aclp_test(name, location).await
    }
    pub async fn aclp_add(
        &self,
        draft: &AclpDraft,
        location: Option<&LocationQuery>,
    ) -> Result<AclpInfo> {
        self.backend.aclp_add(draft, location).await
    }
    pub async fn aclp_remove(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        self.backend.aclp_remove(name, location).await
    }
    pub async fn mcp_config(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<McpConfig> {
        self.backend.mcp_config(name, location).await
    }
    pub async fn mcp_set(
        &self,
        name: &str,
        draft: &McpDraft,
        location: Option<&LocationQuery>,
    ) -> Result<McpSaved> {
        self.backend.mcp_set(name, draft, location).await
    }
    pub async fn mcp_remove(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        self.backend.mcp_remove(name, location).await
    }
    pub async fn mcp_login(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<McpLogin> {
        self.backend.mcp_login(name, location).await
    }
    pub async fn mcp_logout(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        self.backend.mcp_logout(name, location).await
    }
    pub async fn mcp_candidates(
        &self,
        location: Option<&LocationQuery>,
    ) -> Result<Vec<McpCandidate>> {
        self.backend.mcp_candidates(location).await
    }
    pub async fn mcp_import(
        &self,
        ids: &[String],
        location: Option<&LocationQuery>,
    ) -> Result<Vec<McpImported>> {
        self.backend.mcp_import(ids, location).await
    }
    pub async fn agents(&self, location: Option<&LocationQuery>) -> Result<Vec<AgentInfo>> {
        self.backend.agents(location).await
    }
    pub async fn tasks(&self, session_id: &str) -> Result<Vec<TaskInfo>> {
        self.backend.tasks(session_id).await
    }
    pub async fn task(&self, task_id: &str) -> Result<TaskInfo> {
        self.backend.task(task_id).await
    }
    pub async fn cancel_task(&self, task_id: &str) -> Result<TaskInfo> {
        self.backend.cancel_task(task_id).await
    }
    pub async fn restart_task(&self, task_id: &str) -> Result<TaskInfo> {
        self.backend.restart_task(task_id).await
    }
    pub async fn find_files(
        &self,
        query: &str,
        limit: u32,
        location: Option<&LocationQuery>,
    ) -> Result<LocationList<FileEntry>> {
        self.backend.find_files(query, limit, location).await
    }
    pub async fn vcs_status(&self, location: Option<&LocationQuery>) -> Result<Vec<VcsFileStatus>> {
        self.backend.vcs_status(location).await
    }
    pub async fn update_session(&self, session_id: &str, update: &SessionUpdate) -> Result<()> {
        self.backend.update_session(session_id, update).await
    }
    pub async fn move_session(&self, session_id: &str, directory: &str) -> Result<()> {
        self.backend.move_session(session_id, directory).await
    }
    pub async fn synthetic(&self, session_id: &str, request: &SyntheticRequest) -> Result<()> {
        self.backend.synthetic(session_id, request).await
    }
    pub async fn compact(&self, session_id: &str) -> Result<()> {
        self.backend.compact(session_id).await
    }
    pub async fn retry(&self, session_id: &str) -> Result<RetryResponse> {
        self.backend.retry(session_id).await
    }
    pub async fn cancel_inbox(&self, session_id: &str, inbox_id: &str) -> Result<()> {
        self.backend.cancel_inbox(session_id, inbox_id).await
    }
    pub async fn wait_idle(&self, session_id: &str) -> Result<()> {
        self.backend.wait_idle(session_id).await
    }
    pub async fn skills(&self, location: Option<&LocationQuery>) -> Result<Vec<SkillInfo>> {
        self.backend.skills(location).await
    }
    pub async fn skill_settings(&self) -> Result<SkillSettings> {
        self.backend.skill_settings().await
    }
    pub async fn set_skill_settings(&self, patch: &SkillSettingsPatch) -> Result<SkillSettings> {
        self.backend.set_skill_settings(patch).await
    }
    pub async fn set_compaction_at(&self, at: u8) -> Result<CompactionSettings> {
        self.backend.set_compaction_at(at).await
    }
    pub async fn mcp_servers(&self, location: Option<&LocationQuery>) -> Result<Vec<McpServer>> {
        self.backend.mcp_servers(location).await
    }
    pub async fn mcp_connect(
        &self,
        location: Option<&LocationQuery>,
        server: &str,
        connect: bool,
    ) -> Result<()> {
        self.backend.mcp_connect(location, server, connect).await
    }
    pub async fn integrations(
        &self,
        location: Option<&LocationQuery>,
    ) -> Result<Vec<IntegrationInfo>> {
        self.backend.integrations(location).await
    }
    pub async fn connect_key(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        key: &str,
    ) -> Result<()> {
        self.backend.connect_key(location, integration, key).await
    }
    pub async fn providers(&self, location: Option<&LocationQuery>) -> Result<Vec<ProviderInfo>> {
        self.backend.providers(location).await
    }
    pub async fn provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
    ) -> Result<ProviderInfo> {
        self.backend.provider(location, provider).await
    }
    pub async fn create_provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
        body: &ProviderPatch,
    ) -> Result<ProviderInfo> {
        self.backend.create_provider(location, provider, body).await
    }
    pub async fn update_provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
        body: &ProviderPatch,
    ) -> Result<ProviderInfo> {
        self.backend.update_provider(location, provider, body).await
    }
    pub async fn delete_provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
    ) -> Result<()> {
        self.backend.delete_provider(location, provider).await
    }
    pub async fn connect_custom(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        base_url: &str,
        key: Option<&str>,
    ) -> Result<()> {
        self.backend
            .connect_custom(location, integration, base_url, key)
            .await
    }
    pub async fn connect_oauth(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        method: &str,
    ) -> Result<OAuthAttempt> {
        self.backend
            .connect_oauth(location, integration, method)
            .await
    }
    pub async fn oauth_status(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
    ) -> Result<AttemptStatus> {
        self.backend
            .oauth_status(location, integration, attempt)
            .await
    }
    pub async fn complete_oauth(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
        code: Option<&str>,
    ) -> Result<()> {
        self.backend
            .complete_oauth(location, integration, attempt, code)
            .await
    }
    pub async fn connect_command(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        method: &str,
    ) -> Result<CommandAttempt> {
        self.backend
            .connect_command(location, integration, method)
            .await
    }
    pub async fn command_status(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
    ) -> Result<AttemptStatus> {
        self.backend
            .command_status(location, integration, attempt)
            .await
    }
    pub async fn context_breakdown(&self, session_id: &str) -> Result<ContextBreakdown> {
        self.backend.context_breakdown(session_id).await
    }
    pub async fn session_tools(&self, session_id: &str) -> Result<ToolsInfo> {
        self.backend.session_tools(session_id).await
    }
    pub async fn session_diff(&self, session_id: &str) -> Result<Vec<FileDiff>> {
        self.backend.session_diff(session_id).await
    }
}

/// Optional filters for `sessions`.
#[derive(Debug, Clone, Default)]
pub struct SessionListQuery {
    pub limit: Option<u32>,
    pub order: Option<Order>,
    pub archived: bool,
    pub tree: bool,
}

/// Optional filters for `messages`.
#[derive(Debug, Clone, Default)]
pub struct MessageListQuery {
    pub limit: Option<u32>,
    pub order: Option<Order>,
    pub cursor: Option<String>,
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
}

impl Order {
    pub fn as_str(self) -> &'static str {
        match self {
            Order::Asc => "asc",
            Order::Desc => "desc",
        }
    }
}

/// The body of `create_session`. An agent or model left `None` takes the default.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<crate::types::LocationRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
}

/// The body of `prompt`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptRequest {
    pub text: String,
    /// Files referenced with `@path`, sent as `file://` attachments.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PromptFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<crate::InputIntent>,
}

/// One `PromptInput.FileAttachment`: a `file://` URI and the `@path` mention
/// that names it in the prompt text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptFile {
    pub uri: String,
    pub name: String,
    pub mention: PromptMention,
}

impl PromptFile {
    /// A local file attachment, or `None` for a path that is not absolute.
    pub fn local(absolute: &str, name: &str, start: usize, end: usize) -> Option<Self> {
        let uri = Url::from_file_path(absolute).ok()?;
        Some(Self {
            uri: uri.to_string(),
            name: name.to_string(),
            mention: PromptMention {
                start,
                end,
                text: format!("@{name}"),
            },
        })
    }
}

/// Where a mention sits in the prompt text, in characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptMention {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// The body of `command`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRequest {
    pub name: String,
    pub text: String,
}

/// The body of `update_session`. A field left `None` is not sent.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

/// The body of `synthetic`.
#[derive(Debug, Clone, Serialize)]
pub struct SyntheticRequest {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}
