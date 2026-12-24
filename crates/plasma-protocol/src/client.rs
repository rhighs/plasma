use crate::error::Result;
use crate::location::LocationQuery;
use crate::types::{
    AgentInfo, CommandInfo, CompactionSettings, ConfigEntry, FileDiff, FileEntry, FormAnswer,
    FormInfo, InboxUser, IntegrationInfo, InterruptResponse, LocationInfo, LocationList, McpConfig,
    McpDraft, McpLogin, McpSaved, McpServer, MessagePage, ModelInfo, ModelRef, ModelSelection,
    ModelSelectionUpdate, ResourceSettings, ResourceSettingsPatch, ResourceStatus, RetryResponse,
    SessionInfo, SessionPage, SkillInfo, SkillSettings, SkillSettingsPatch, TaskInfo, VcsInfo,
};
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use url::Url;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Backend: Send + Sync {
    fn model_selection(&self) -> BoxFuture<'_, Result<ModelSelection>>;
    fn select_model<'a>(
        &'a self,
        update: &'a ModelSelectionUpdate,
    ) -> BoxFuture<'a, Result<ModelSelection>>;
    fn config<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<ConfigEntry>>>;
    fn location<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<LocationInfo>>;
    fn vcs<'a>(&'a self, location: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<VcsInfo>>;
    fn sessions<'a>(&'a self, query: &'a SessionListQuery) -> BoxFuture<'a, Result<SessionPage>>;
    fn create_session<'a>(
        &'a self,
        request: &'a SessionCreateRequest,
    ) -> BoxFuture<'a, Result<SessionInfo>>;
    fn active_sessions(&self) -> BoxFuture<'_, Result<Vec<String>>>;
    fn session<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<SessionInfo>>;
    fn messages<'a>(
        &'a self,
        session_id: &'a str,
        query: &'a MessageListQuery,
    ) -> BoxFuture<'a, Result<MessagePage>>;
    fn prompt<'a>(
        &'a self,
        session_id: &'a str,
        request: &'a PromptRequest,
    ) -> BoxFuture<'a, Result<InboxUser>>;
    fn command<'a>(
        &'a self,
        session_id: &'a str,
        request: &'a CommandRequest,
    ) -> BoxFuture<'a, Result<()>>;
    fn shell<'a>(&'a self, session_id: &'a str, command: &'a str) -> BoxFuture<'a, Result<()>>;
    fn user_shell<'a>(
        &'a self,
        session_id: &'a str,
        command: &'a str,
        background: bool,
    ) -> BoxFuture<'a, Result<()>>;
    fn switch_model<'a>(
        &'a self,
        session_id: &'a str,
        model: &'a ModelRef,
    ) -> BoxFuture<'a, Result<()>>;
    fn input<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<crate::InputReceipt>>>;
    fn interrupt<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<InterruptResponse>>;
    fn forms<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<Vec<FormInfo>>>;
    fn reply_form<'a>(
        &'a self,
        session_id: &'a str,
        form_id: &'a str,
        answer: FormAnswer,
    ) -> BoxFuture<'a, Result<()>>;
    fn cancel_form<'a>(
        &'a self,
        session_id: &'a str,
        form_id: &'a str,
    ) -> BoxFuture<'a, Result<()>>;
    fn questions(&self) -> BoxFuture<'_, Result<Vec<FormInfo>>>;
    fn reply_question<'a>(
        &'a self,
        question_id: &'a str,
        answer: FormAnswer,
    ) -> BoxFuture<'a, Result<()>>;
    fn cancel_question<'a>(&'a self, question_id: &'a str) -> BoxFuture<'a, Result<()>>;
    fn commands<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<CommandInfo>>>;
    fn models<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<ModelInfo>>>;
    fn mcp_config<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpConfig>>;
    fn mcp_set<'a>(
        &'a self,
        name: &'a str,
        draft: &'a McpDraft,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpSaved>>;
    fn mcp_remove<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>>;
    fn mcp_login<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpLogin>>;
    fn mcp_logout<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>>;
    fn agents<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<AgentInfo>>>;
    fn tasks<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<Vec<TaskInfo>>>;
    fn task<'a>(&'a self, task_id: &'a str) -> BoxFuture<'a, Result<TaskInfo>>;
    fn cancel_task<'a>(&'a self, task_id: &'a str) -> BoxFuture<'a, Result<TaskInfo>>;
    fn restart_task<'a>(&'a self, task_id: &'a str) -> BoxFuture<'a, Result<TaskInfo>>;
    fn find_files<'a>(
        &'a self,
        query: &'a str,
        limit: u32,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<LocationList<FileEntry>>>;
    fn update_session<'a>(
        &'a self,
        session_id: &'a str,
        update: &'a SessionUpdate,
    ) -> BoxFuture<'a, Result<()>>;
    fn move_session<'a>(
        &'a self,
        session_id: &'a str,
        directory: &'a str,
    ) -> BoxFuture<'a, Result<()>>;
    fn compact<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<()>>;
    fn retry<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<RetryResponse>>;
    fn cancel_inbox<'a>(
        &'a self,
        session_id: &'a str,
        inbox_id: &'a str,
    ) -> BoxFuture<'a, Result<()>>;
    fn wait_idle<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<()>>;
    fn skills<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<SkillInfo>>>;
    fn skill_settings(&self) -> BoxFuture<'_, Result<SkillSettings>>;
    fn set_skill_settings<'a>(
        &'a self,
        patch: &'a SkillSettingsPatch,
    ) -> BoxFuture<'a, Result<SkillSettings>>;
    fn set_compaction_at(&self, at: u8) -> BoxFuture<'_, Result<CompactionSettings>>;
    fn resource_status(&self) -> BoxFuture<'_, Result<ResourceStatus>>;
    fn set_resource_settings<'a>(
        &'a self,
        patch: &'a ResourceSettingsPatch,
    ) -> BoxFuture<'a, Result<ResourceSettings>>;
    fn mcp_servers<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<McpServer>>>;
    fn mcp_connect<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        server: &'a str,
        connect: bool,
    ) -> BoxFuture<'a, Result<()>>;
    fn integrations<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<IntegrationInfo>>>;
    fn connect_key<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        integration: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<()>>;
    fn connect_custom<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        integration: &'a str,
        base_url: &'a str,
        key: Option<&'a str>,
        wire: Option<&'a str>,
    ) -> BoxFuture<'a, Result<()>>;
    fn session_diff<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Result<Vec<FileDiff>>>;
}

pub type Client = Arc<dyn Backend>;

#[derive(Debug, Clone, Default)]
pub struct SessionListQuery {
    pub usage_limit: Option<u32>,
    pub directory: Option<String>,
    pub limit: Option<u32>,
    pub order: Option<Order>,
    pub archived: bool,
    pub tree: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MessageListQuery {
    pub limit: Option<u32>,
    pub order: Option<Order>,
    pub cursor: Option<String>,
}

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptRequest {
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PromptFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<crate::InputIntent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptFile {
    pub uri: String,
    pub name: String,
    pub mention: PromptMention,
}

impl PromptFile {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptMention {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRequest {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}
