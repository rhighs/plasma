//! Typed operations for the in-process Plasma client.

use crate::error::{Error, Result};
use crate::location::{DIRECTORY_KEY, LocationQuery};
use crate::types::{
    AclpDraft, AclpInfo, AclpProbe, AgentInfo, AttemptStatus, CommandAttempt, CommandInfo,
    CompactionSettings, ConfigEntry, ContextBreakdown, DataEnvelope, FileDiff, FileEntry,
    FormAnswer, FormInfo, GenerateAnswer, InboxUser, IntegrationInfo, InterruptResponse,
    LocationInfo, LocationList, McpCandidate, McpConfig, McpDraft, McpImported, McpLogin, McpSaved,
    McpServer, MermaidDiagram, MermaidRequest, MessagePage, ModelInfo, ModelRef, ModelSelection,
    ModelSelectionUpdate, OAuthAttempt, PermissionReply, PermissionRequest, ProviderInfo,
    ProviderPatch, ReferenceInfo, RetryResponse, ServerInfo, SessionExport, SessionInfo,
    SessionPage, SkillInfo, SkillSettings, SkillSettingsPatch, TaskInfo, ToolsInfo, VcsFileStatus,
    VcsInfo, VcsResponse,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use url::Url;

/// How an operation is invoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    Delete,
}

impl Method {
    /// The uppercase HTTP method name.
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

/// The shape of a successful response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseKind {
    /// A bare JSON document.
    Json,
    /// `{ "data": ... }`.
    Envelope,
    /// A 204 with no body.
    Empty,
    /// `text/event-stream`.
    Sse,
}

/// Where a schema the client depends on lives in the OpenAPI document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaCheck {
    /// No schema is checked: the response is a union or a list of unions.
    None,
    /// The response schema is a `$ref` to this component.
    Ref(&'static str),
    /// `data` on the envelope is a `$ref` to this component.
    EnvelopeRef(&'static str),
    /// `data` on the envelope is an array whose items are a `$ref`.
    EnvelopeItems(&'static str),
    /// The named response property is a `$ref`.
    PropertyRef(&'static str, &'static str),
    /// The named response property is an array whose items are a `$ref`.
    PropertyItems(&'static str, &'static str),
    /// The response is an inline object; `required` names its required fields.
    Inline,
}

/// One committed client operation.
#[derive(Debug)]
pub struct OperationSpec {
    /// The OpenAPI `operationId`.
    pub id: &'static str,
    pub method: Method,
    /// The OpenAPI path, with `{parameter}` placeholders.
    pub path: &'static str,
    /// Encoded query keys the client may send.
    pub query: &'static [&'static str],
    /// Request-body fields the client always sends.
    pub body: &'static [&'static str],
    pub response: ResponseKind,
    /// The successful status code.
    pub success: u16,
    pub schema: SchemaCheck,
    /// Required fields of `schema` the client reads.
    pub required: &'static [&'static str],
}

pub const QUERY_LOCATION: &[&str] = &[crate::location::DIRECTORY_KEY];
pub const QUERY_NONE: &[&str] = &[];

macro_rules! operation {
    ($name:ident, $id:literal, $method:ident, $path:literal, $response:ident, $success:literal,
        $schema:expr, $required:expr, $query:expr, $body:expr) => {
        /// A committed client operation.
        pub const $name: OperationSpec = OperationSpec {
            id: $id,
            method: Method::$method,
            path: $path,
            query: $query,
            body: $body,
            response: ResponseKind::$response,
            success: $success,
            schema: $schema,
            required: $required,
        };
    };
}

const SERVER_INFO_REQUIRED: &[&str] = &["version", "pid", "urls", "paths"];
const LOCATION_REQUIRED: &[&str] = &["directory", "project"];
const SESSION_REQUIRED: &[&str] = &["id", "projectID", "cost", "tokens", "time", "location"];
const PROMPT_REQUIRED: &[&str] = &["id", "sessionID", "time", "type", "payload", "delivery"];
const INTERRUPT_REQUIRED: &[&str] = &["interrupted"];
const PERMISSION_REQUIRED: &[&str] = &["id", "sessionID", "action", "resources"];
const FORM_REQUIRED: &[&str] = &["id", "sessionID", "title", "fields"];
const TASK_REQUIRED: &[&str] = &[
    "id",
    "title",
    "parentID",
    "status",
    "dependencies",
    "background",
    "time",
];
const VCS_FILE_REQUIRED: &[&str] = &["file", "additions", "deletions", "status"];
const FS_ENTRY_REQUIRED: &[&str] = &["path", "type"];

operation!(
    SERVER_INFO,
    "server.info",
    Get,
    "/api/info",
    Json,
    200,
    SchemaCheck::Ref("ServerInfo"),
    SERVER_INFO_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    MODEL_SELECTION_GET,
    "model.selection.get",
    Get,
    "/api/model/selection",
    Json,
    200,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    MODEL_SELECTION_SET,
    "model.selection.set",
    Post,
    "/api/model/selection",
    Json,
    200,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    CONFIG_GET,
    "config.get",
    Get,
    "/api/config",
    Json,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    LOCATION_GET,
    "location.get",
    Get,
    "/api/location",
    Json,
    200,
    SchemaCheck::Ref("Location.PublicInfo"),
    LOCATION_REQUIRED,
    QUERY_LOCATION,
    &[]
);
operation!(
    VCS_GET,
    "vcs.get",
    Get,
    "/api/vcs",
    Json,
    200,
    SchemaCheck::PropertyRef("data", "Vcs.Info"),
    &["branch"],
    QUERY_LOCATION,
    &[]
);
operation!(
    LOCATION_RELOAD,
    "location.reload",
    Post,
    "/api/location/reload",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_LIST,
    "session.list",
    Get,
    "/api/session",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Session.Info"),
    SESSION_REQUIRED,
    &["limit", "order", "archived"],
    &[]
);
operation!(
    SESSION_CREATE,
    "session.create",
    Post,
    "/api/session",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Session.Info"),
    SESSION_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_ACTIVE,
    "session.active",
    Get,
    "/api/session/active",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_GET,
    "session.get",
    Get,
    "/api/session/{sessionID}",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Session.Info"),
    SESSION_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_MESSAGES,
    "session.message.list",
    Get,
    "/api/session/{sessionID}/message",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    &["limit", "order", "cursor"],
    &[]
);
operation!(
    SESSION_INPUT,
    "session.input.get",
    Get,
    "/api/session/{sessionID}/input/{requestID}",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Session.Input"),
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_PROMPT,
    "session.prompt",
    Post,
    "/api/session/{sessionID}/prompt",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Session.Inbox.User"),
    PROMPT_REQUIRED,
    QUERY_NONE,
    &["text"]
);
operation!(
    SESSION_COMMAND,
    "session.command",
    Post,
    "/api/session/{sessionID}/command",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["name", "text"]
);
operation!(
    SESSION_SHELL,
    "session.shell",
    Post,
    "/api/session/{sessionID}/shell",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_MODEL,
    "session.switchModel",
    Post,
    "/api/session/{sessionID}/model",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["model"]
);
operation!(
    SESSION_INTERRUPT,
    "session.interrupt",
    Post,
    "/api/session/{sessionID}/interrupt",
    Json,
    200,
    SchemaCheck::Ref("SessionInterruptResponse"),
    INTERRUPT_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_BACKGROUND,
    "session.background",
    Post,
    "/api/session/{sessionID}/background",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_PERMISSIONS,
    "session.permission.list",
    Get,
    "/api/session/{sessionID}/permission",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Permission.Request"),
    PERMISSION_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_PERMISSION_REPLY,
    "session.permission.reply",
    Post,
    "/api/session/{sessionID}/permission/{requestID}/reply",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["decision"]
);
operation!(
    SESSION_FORMS,
    "session.form.list",
    Get,
    "/api/session/{sessionID}/form",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Form.Info"),
    FORM_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_FORM_REPLY,
    "session.form.reply",
    Post,
    "/api/session/{sessionID}/form/{formID}/reply",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["answer"]
);
operation!(
    SESSION_FORM_CANCEL,
    "session.form.cancel",
    Delete,
    "/api/session/{sessionID}/form/{formID}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    QUESTION_LIST,
    "question.list",
    Get,
    "/api/question",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Form.Info"),
    FORM_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    QUESTION_REPLY,
    "question.reply",
    Post,
    "/api/question/{questionID}/reply",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["answer"]
);
operation!(
    QUESTION_CANCEL,
    "question.cancel",
    Delete,
    "/api/question/{questionID}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    PERMISSION_REQUESTS,
    "permission.request.list",
    Get,
    "/api/permission/request",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Permission.Request"),
    PERMISSION_REQUIRED,
    QUERY_LOCATION,
    &[]
);
operation!(
    COMMAND_LIST,
    "command.list",
    Get,
    "/api/command",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Command.Info"),
    &["name"],
    QUERY_LOCATION,
    &[]
);
operation!(
    REFERENCE_LIST,
    "reference.list",
    Get,
    "/api/reference",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Reference.Info"),
    &["name", "path"],
    QUERY_LOCATION,
    &[]
);
operation!(
    MODEL_LIST,
    "model.list",
    Get,
    "/api/model",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Model.Info"),
    &["id", "name"],
    QUERY_LOCATION,
    &[]
);
operation!(
    ACLP_LIST,
    "aclp.server.list",
    Get,
    "/api/aclp/server",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Aclp.Server"),
    &["name", "state"],
    QUERY_LOCATION,
    &[]
);
operation!(
    ACLP_SET,
    "aclp.server.set",
    Patch,
    "/api/aclp/server/{name}",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Aclp.Server"),
    &["name", "state"],
    QUERY_LOCATION,
    &["enabled"]
);
operation!(
    ACLP_ADD,
    "aclp.server.add",
    Post,
    "/api/aclp/server",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Aclp.Server"),
    &["name", "state"],
    QUERY_LOCATION,
    &["name"]
);
operation!(
    ACLP_REMOVE,
    "aclp.server.remove",
    Delete,
    "/api/aclp/server/{name}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    ACLP_TEST,
    "aclp.server.test",
    Post,
    "/api/aclp/server/{name}/test",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Aclp.ServerProbe"),
    &["ms"],
    QUERY_LOCATION,
    &[]
);
operation!(
    AGENT_LIST,
    "agent.list",
    Get,
    "/api/agent",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Agent.Info"),
    &["id", "name", "permissions"],
    QUERY_LOCATION,
    &[]
);
operation!(
    TASK_LIST,
    "task.list",
    Get,
    "/api/session/{sessionID}/task",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Task.Info"),
    TASK_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    TASK_GET,
    "task.get",
    Get,
    "/api/task/{taskID}",
    Json,
    200,
    SchemaCheck::Ref("Task.Info"),
    TASK_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    TASK_CANCEL,
    "task.cancel",
    Post,
    "/api/task/{taskID}/cancel",
    Json,
    200,
    SchemaCheck::Ref("Task.Info"),
    TASK_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    TASK_RESTART,
    "task.restart",
    Post,
    "/api/task/{taskID}/restart",
    Json,
    200,
    SchemaCheck::Ref("Task.Info"),
    TASK_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    VCS_STATUS,
    "vcs.status",
    Get,
    "/api/vcs/status",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Vcs.FileStatus"),
    VCS_FILE_REQUIRED,
    QUERY_LOCATION,
    &[]
);
operation!(
    FS_FIND,
    "fs.find",
    Get,
    "/api/fs/find",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "FileSystem.Entry"),
    FS_ENTRY_REQUIRED,
    &[crate::location::DIRECTORY_KEY, "query", "limit"],
    &[]
);
operation!(
    EVENT_SUBSCRIBE,
    "event.subscribe",
    Get,
    "/api/event",
    Sse,
    200,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);

operation!(
    SESSION_UPDATE,
    "session.update",
    Patch,
    "/api/session/{sessionID}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_MOVE,
    "session.move",
    Post,
    "/api/session/{sessionID}/move",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["directory"]
);
operation!(
    SESSION_SYNTHETIC,
    "session.synthetic",
    Post,
    "/api/session/{sessionID}/synthetic",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["text"]
);
operation!(
    SESSION_FORK,
    "session.fork",
    Post,
    "/api/session/{sessionID}/fork",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Session.Info"),
    SESSION_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_COMPACT,
    "session.compact",
    Post,
    "/api/session/{sessionID}/compact",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_GENERATE,
    "session.generate",
    Post,
    "/api/session/{sessionID}/generate",
    Json,
    200,
    SchemaCheck::Ref("SessionGenerateResponse"),
    &["data"],
    QUERY_NONE,
    &["prompt"]
);
operation!(
    SESSION_RETRY,
    "session.retry",
    Post,
    "/api/session/{sessionID}/retry",
    Json,
    200,
    SchemaCheck::Ref("SessionRetryResponse"),
    &["retried"],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_REVERT_STAGE,
    "session.revert.stage",
    Post,
    "/api/session/{sessionID}/revert/stage",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Session.Revert"),
    &["messageID"],
    QUERY_NONE,
    &["messageID"]
);
operation!(
    SESSION_REVERT_CLEAR,
    "session.revert.clear",
    Delete,
    "/api/session/{sessionID}/revert",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_INBOX_CANCEL,
    "session.inbox.cancel",
    Delete,
    "/api/session/{sessionID}/inbox/{inboxID}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_WAIT,
    "experimental.session.wait",
    Post,
    "/api/experimental/session/{sessionID}/wait",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_EXPORT,
    "experimental.session.export",
    Get,
    "/api/experimental/session/{sessionID}/export",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("SessionTransfer.Data"),
    &["info", "messages"],
    QUERY_NONE,
    &[]
);
operation!(
    SKILL_LIST,
    "skill.list",
    Get,
    "/api/skill",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Skill.ListEntry"),
    &["id", "name", "path"],
    QUERY_LOCATION,
    &[]
);
operation!(
    SKILL_SETTINGS_GET,
    "skill.settings.get",
    Get,
    "/api/skill/settings",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Skill.Settings"),
    &["enabled", "model"],
    QUERY_NONE,
    &[]
);
operation!(
    SKILL_SETTINGS_SET,
    "skill.settings.set",
    Post,
    "/api/skill/settings",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Skill.Settings"),
    &["enabled", "model"],
    QUERY_NONE,
    &[]
);
operation!(
    COMPACTION_SETTINGS_SET,
    "compaction.settings.set",
    Post,
    "/api/compaction/settings",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Compaction.Settings"),
    &["at"],
    QUERY_NONE,
    &[]
);
operation!(
    MCP_LIST,
    "mcp.list",
    Get,
    "/api/mcp",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Mcp.Server"),
    &["name", "status"],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_SERVER_GET,
    "mcp.server.get",
    Get,
    "/api/mcp/server/{name}",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_SERVER_SET,
    "mcp.server.set",
    Post,
    "/api/mcp/server/{name}",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_SERVER_REMOVE,
    "mcp.server.remove",
    Delete,
    "/api/mcp/server/{name}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_SERVER_LOGIN,
    "mcp.server.login",
    Post,
    "/api/mcp/server/{name}/login",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_SERVER_LOGOUT,
    "mcp.server.logout",
    Post,
    "/api/mcp/server/{name}/logout",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_IMPORT_LIST,
    "mcp.import.list",
    Get,
    "/api/mcp/import",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_IMPORT_RUN,
    "mcp.import.run",
    Post,
    "/api/mcp/import",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &["ids"]
);
operation!(
    MCP_CONNECT,
    "experimental.mcp.connect",
    Post,
    "/api/experimental/mcp/{server}/connect",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    MCP_DISCONNECT,
    "experimental.mcp.disconnect",
    Post,
    "/api/experimental/mcp/{server}/disconnect",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
const PROVIDER_REQUIRED: &[&str] = &[
    "name",
    "wire",
    "base_url",
    "source",
    "auth",
    "style",
    "discovery",
    "models",
    "has_credential",
];

operation!(
    PROVIDER_LIST,
    "provider.list",
    Get,
    "/api/provider",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Provider.Info"),
    PROVIDER_REQUIRED,
    QUERY_LOCATION,
    &[]
);
operation!(
    PROVIDER_GET,
    "provider.get",
    Get,
    "/api/provider/{providerID}",
    Json,
    200,
    SchemaCheck::PropertyRef("data", "Provider.Info"),
    PROVIDER_REQUIRED,
    QUERY_LOCATION,
    &[]
);
operation!(
    PROVIDER_CREATE,
    "provider.create",
    Post,
    "/api/provider/{providerID}",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Provider.Info"),
    PROVIDER_REQUIRED,
    QUERY_LOCATION,
    &[]
);
operation!(
    PROVIDER_UPDATE,
    "provider.update",
    Patch,
    "/api/provider/{providerID}",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("Provider.Info"),
    PROVIDER_REQUIRED,
    QUERY_LOCATION,
    &[]
);
operation!(
    PROVIDER_DELETE,
    "provider.delete",
    Delete,
    "/api/provider/{providerID}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    INTEGRATION_LIST,
    "integration.list",
    Get,
    "/api/integration",
    Json,
    200,
    SchemaCheck::PropertyItems("data", "Integration.Info"),
    &["id", "name", "methods", "connections"],
    QUERY_LOCATION,
    &[]
);
operation!(
    INTEGRATION_KEY,
    "integration.connect.key",
    Post,
    "/api/integration/{integrationID}/connect/key",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &["key"]
);
operation!(
    INTEGRATION_CUSTOM,
    "integration.custom.connect",
    Post,
    "/api/integration/{integrationID}/connect/custom",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &["baseURL"]
);
operation!(
    INTEGRATION_OAUTH,
    "integration.oauth.connect",
    Post,
    "/api/integration/{integrationID}/connect/oauth",
    Json,
    200,
    SchemaCheck::PropertyRef("data", "Integration.AttemptEncoded"),
    &["attemptID", "url", "instructions", "mode", "time"],
    QUERY_LOCATION,
    &["methodID"]
);
operation!(
    INTEGRATION_OAUTH_STATUS,
    "integration.oauth.status",
    Get,
    "/api/integration/{integrationID}/connect/oauth/{attemptID}",
    Json,
    200,
    SchemaCheck::PropertyRef("data", "Integration.AttemptStatus"),
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    INTEGRATION_OAUTH_COMPLETE,
    "integration.oauth.complete",
    Post,
    "/api/integration/{integrationID}/connect/oauth/{attemptID}/complete",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    INTEGRATION_COMMAND,
    "integration.command.connect",
    Post,
    "/api/integration/{integrationID}/connect/command",
    Json,
    200,
    SchemaCheck::PropertyRef("data", "Integration.CommandAttempt"),
    &["attemptID"],
    QUERY_LOCATION,
    &["methodID"]
);
operation!(
    INTEGRATION_COMMAND_STATUS,
    "integration.command.status",
    Get,
    "/api/integration/{integrationID}/connect/command/{attemptID}",
    Json,
    200,
    SchemaCheck::PropertyRef("data", "Integration.CommandAttemptStatus"),
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    SESSION_CONTEXT,
    "session.contextBreakdown",
    Get,
    "/api/session/{sessionID}/context/breakdown",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("SessionContextBreakdown.Info"),
    &["limit", "total", "estimated", "categories"],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_TOOLS,
    "session.tools",
    Get,
    "/api/session/{sessionID}/tools",
    Envelope,
    200,
    SchemaCheck::EnvelopeRef("SessionTools.Info"),
    &["tools"],
    QUERY_NONE,
    &[]
);
operation!(
    SESSION_DIFF,
    "session.diff",
    Get,
    "/api/session/{sessionID}/diff",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("FileDiff.Info"),
    &["file", "additions", "deletions", "status"],
    QUERY_NONE,
    &[]
);

operation!(
    MERMAID_RENDER,
    "mermaid.render",
    Post,
    "/api/mermaid",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_NONE,
    &["source", "width"]
);

/// Every operation the client may invoke. The contract test iterates this.
pub const OPERATIONS: &[&OperationSpec] = &[
    &MERMAID_RENDER,
    &SERVER_INFO,
    &MODEL_SELECTION_GET,
    &MODEL_SELECTION_SET,
    &CONFIG_GET,
    &LOCATION_GET,
    &VCS_GET,
    &LOCATION_RELOAD,
    &SESSION_LIST,
    &SESSION_CREATE,
    &SESSION_ACTIVE,
    &SESSION_GET,
    &SESSION_MESSAGES,
    &SESSION_PROMPT,
    &SESSION_INPUT,
    &SESSION_COMMAND,
    &SESSION_SHELL,
    &SESSION_MODEL,
    &SESSION_INTERRUPT,
    &SESSION_BACKGROUND,
    &SESSION_PERMISSIONS,
    &SESSION_PERMISSION_REPLY,
    &SESSION_FORMS,
    &SESSION_FORM_REPLY,
    &SESSION_FORM_CANCEL,
    &QUESTION_LIST,
    &QUESTION_REPLY,
    &QUESTION_CANCEL,
    &PERMISSION_REQUESTS,
    &COMMAND_LIST,
    &REFERENCE_LIST,
    &MODEL_LIST,
    &ACLP_LIST,
    &ACLP_SET,
    &ACLP_TEST,
    &ACLP_ADD,
    &ACLP_REMOVE,
    &AGENT_LIST,
    &TASK_LIST,
    &TASK_GET,
    &TASK_CANCEL,
    &TASK_RESTART,
    &VCS_STATUS,
    &FS_FIND,
    &SESSION_UPDATE,
    &SESSION_MOVE,
    &SESSION_SYNTHETIC,
    &SESSION_FORK,
    &SESSION_COMPACT,
    &SESSION_GENERATE,
    &SESSION_RETRY,
    &SESSION_REVERT_STAGE,
    &SESSION_REVERT_CLEAR,
    &SESSION_INBOX_CANCEL,
    &SESSION_WAIT,
    &SESSION_EXPORT,
    &SKILL_LIST,
    &SKILL_SETTINGS_GET,
    &SKILL_SETTINGS_SET,
    &COMPACTION_SETTINGS_SET,
    &MCP_LIST,
    &MCP_SERVER_GET,
    &MCP_SERVER_SET,
    &MCP_SERVER_REMOVE,
    &MCP_SERVER_LOGIN,
    &MCP_SERVER_LOGOUT,
    &MCP_IMPORT_LIST,
    &MCP_IMPORT_RUN,
    &MCP_CONNECT,
    &MCP_DISCONNECT,
    &PROVIDER_LIST,
    &PROVIDER_GET,
    &PROVIDER_CREATE,
    &PROVIDER_UPDATE,
    &PROVIDER_DELETE,
    &INTEGRATION_LIST,
    &INTEGRATION_KEY,
    &INTEGRATION_CUSTOM,
    &INTEGRATION_OAUTH,
    &INTEGRATION_OAUTH_STATUS,
    &INTEGRATION_OAUTH_COMPLETE,
    &INTEGRATION_COMMAND,
    &INTEGRATION_COMMAND_STATUS,
    &SESSION_CONTEXT,
    &SESSION_TOOLS,
    &SESSION_DIFF,
    &EVENT_SUBSCRIBE,
];

/// Operations this build does not implement. The TUI hides actions that
/// depend on them.
pub const UNSUPPORTED: &[&str] = &[
    "session.fork",
    "session.generate",
    "session.revert.stage",
    "session.revert.clear",
    "experimental.session.export",
    "integration.command.connect",
    "integration.command.status",
];

/// Whether the server answers an operation.
pub fn supported(id: &str) -> bool {
    !UNSUPPORTED.contains(&id)
}

fn parameter(key: &'static str, value: Option<&str>) -> Option<(&'static str, String)> {
    value.map(|value| (key, value.to_owned()))
}

fn build_query<const N: usize>(parts: [Option<(&'static str, String)>; N]) -> Query {
    parts.into_iter().flatten().collect()
}

type Query = Vec<(&'static str, String)>;

/// The local implementation of a protocol operation. Arguments are passed as
/// values, not encoded as a URL or written to a socket.
pub trait Backend: Send + Sync {
    fn call<'a>(
        &'a self,
        operation: &'static str,
        params: &'a [&str],
        query: &'a [(&str, String)],
        body: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;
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

    /// `GET /api/info`.
    pub async fn server_info(&self) -> Result<ServerInfo> {
        self.get(&SERVER_INFO, &[], vec![]).await
    }

    /// `GET /api/config`.
    pub async fn model_selection(&self) -> Result<ModelSelection> {
        self.get(&MODEL_SELECTION_GET, &[], vec![]).await
    }

    pub async fn select_model(&self, update: &ModelSelectionUpdate) -> Result<ModelSelection> {
        self.post(&MODEL_SELECTION_SET, &[], update).await
    }

    pub async fn config(&self, location: Option<&LocationQuery>) -> Result<Vec<ConfigEntry>> {
        self.get(&CONFIG_GET, &[], location_query(location)).await
    }

    /// `GET /api/location`.
    pub async fn location(&self, location: Option<&LocationQuery>) -> Result<LocationInfo> {
        self.get(&LOCATION_GET, &[], location_query(location)).await
    }

    /// `GET /api/vcs`: the location's branch.
    pub async fn vcs(&self, location: Option<&LocationQuery>) -> Result<VcsInfo> {
        self.get::<VcsResponse>(&VCS_GET, &[], location_query(location))
            .await
            .map(|response| response.data)
    }

    /// `POST /api/location/reload`.
    pub async fn reload_location(&self) -> Result<()> {
        self.post_no_body_empty(&LOCATION_RELOAD, &[]).await
    }

    /// `GET /api/session`.
    pub async fn sessions(&self, query: &SessionListQuery) -> Result<SessionPage> {
        let limit = query.limit.map(|limit| limit.to_string());
        let query = build_query([
            parameter("limit", limit.as_deref()),
            parameter("order", query.order.map(Order::as_str)),
            parameter("archived", query.archived.then_some("true")),
            parameter("tree", query.tree.then_some("true")),
        ]);
        self.get(&SESSION_LIST, &[], query).await
    }

    /// `POST /api/session`.
    pub async fn create_session(&self, request: &SessionCreateRequest) -> Result<SessionInfo> {
        self.post::<SessionCreateRequest, DataEnvelope<SessionInfo>>(&SESSION_CREATE, &[], request)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/active`: the sessions with execution in flight on
    /// this server. A session absent from the result is idle.
    pub async fn active_sessions(&self) -> Result<Vec<String>> {
        self.get::<DataEnvelope<std::collections::BTreeMap<String, Value>>>(
            &SESSION_ACTIVE,
            &[],
            vec![],
        )
        .await
        .map(|envelope| envelope.data.into_keys().collect())
    }

    /// `GET /api/session/:sessionID`.
    pub async fn session(&self, session_id: &str) -> Result<SessionInfo> {
        let params = [session_id];
        self.get::<DataEnvelope<SessionInfo>>(&SESSION_GET, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/message`.
    pub async fn messages(
        &self,
        session_id: &str,
        query: &MessageListQuery,
    ) -> Result<MessagePage> {
        let params = [session_id];
        let limit = query.limit.map(|limit| limit.to_string());
        let query = build_query([
            parameter("limit", limit.as_deref()),
            parameter("order", query.order.map(Order::as_str)),
            parameter("cursor", query.cursor.as_deref()),
        ]);
        self.get(&SESSION_MESSAGES, &params, query).await
    }

    /// `POST /api/session/:sessionID/prompt`.
    pub async fn prompt(&self, session_id: &str, request: &PromptRequest) -> Result<InboxUser> {
        let params = [session_id];
        self.post::<PromptRequest, DataEnvelope<InboxUser>>(&SESSION_PROMPT, &params, request)
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/command`.
    pub async fn command(&self, session_id: &str, request: &CommandRequest) -> Result<()> {
        let params = [session_id];
        self.post_empty(&SESSION_COMMAND, &params, request).await
    }

    /// `POST /api/session/:sessionID/shell`.
    ///
    /// The server holds the request until the command exits or detaches.
    pub async fn shell(&self, session_id: &str, command: &str) -> Result<()> {
        self.user_shell(session_id, command, false).await
    }

    pub async fn user_shell(
        &self,
        session_id: &str,
        command: &str,
        background: bool,
    ) -> Result<()> {
        let params = [session_id];
        let request = if background {
            ShellRequest::Background {
                background_command: command,
            }
        } else {
            ShellRequest::Foreground { command }
        };
        self.post_empty(&SESSION_SHELL, &params, &request).await
    }

    /// `POST /api/session/:sessionID/model`.
    pub async fn switch_model(&self, session_id: &str, model: &ModelRef) -> Result<()> {
        let params = [session_id];
        self.post_empty(&SESSION_MODEL, &params, &ModelBody { model })
            .await
    }

    /// `POST /api/mermaid`: `None` when the source is no diagram the server
    /// can lay out yet.
    pub async fn render_mermaid(&self, source: &str, width: u16) -> Result<Option<MermaidDiagram>> {
        self.render_mermaid_with_glyphs(source, width, false).await
    }

    pub async fn render_mermaid_with_glyphs(
        &self,
        source: &str,
        width: u16,
        ascii: bool,
    ) -> Result<Option<MermaidDiagram>> {
        self.post::<MermaidRequest<'_>, DataEnvelope<Option<MermaidDiagram>>>(
            &MERMAID_RENDER,
            &[],
            &MermaidRequest {
                source,
                width,
                ascii,
            },
        )
        .await
        .map(|envelope| envelope.data)
    }

    pub async fn input(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<crate::InputReceipt>> {
        let params = [session_id, request_id];
        self.get::<DataEnvelope<Option<crate::InputReceipt>>>(&SESSION_INPUT, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/interrupt`.
    pub async fn interrupt(&self, session_id: &str) -> Result<InterruptResponse> {
        let params = [session_id];
        self.post_no_body(&SESSION_INTERRUPT, &params).await
    }

    /// `POST /api/session/:sessionID/background`: move the session's running
    /// foreground tools into background observation. Idle is a no-op.
    pub async fn background(&self, session_id: &str) -> Result<()> {
        let params = [session_id];
        self.post_no_body_empty(&SESSION_BACKGROUND, &params).await
    }

    /// `GET /api/session/:sessionID/permission`.
    pub async fn permissions(&self, session_id: &str) -> Result<Vec<PermissionRequest>> {
        let params = [session_id];
        self.get::<DataEnvelope<Vec<PermissionRequest>>>(&SESSION_PERMISSIONS, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/permission/:requestID/reply`.
    pub async fn reply_permission(
        &self,
        session_id: &str,
        request_id: &str,
        reply: PermissionReply,
        message: Option<&str>,
    ) -> Result<()> {
        let params = [session_id, request_id];
        let body = PermissionReplyBody {
            decision: reply,
            message,
        };
        self.post_empty(&SESSION_PERMISSION_REPLY, &params, &body)
            .await
    }

    /// `GET /api/session/:sessionID/form`.
    pub async fn forms(&self, session_id: &str) -> Result<Vec<FormInfo>> {
        let params = [session_id];
        self.get::<DataEnvelope<Vec<FormInfo>>>(&SESSION_FORMS, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/form/:formID/reply`.
    pub async fn reply_form(
        &self,
        session_id: &str,
        form_id: &str,
        answer: FormAnswer,
    ) -> Result<()> {
        let params = [session_id, form_id];
        self.post_empty(&SESSION_FORM_REPLY, &params, &FormAnswerBody { answer })
            .await
    }

    /// `DELETE /api/session/:sessionID/form/:formID`.
    pub async fn cancel_form(&self, session_id: &str, form_id: &str) -> Result<()> {
        let params = [session_id, form_id];
        self.delete_empty(&SESSION_FORM_CANCEL, &params).await
    }

    pub async fn questions(&self) -> Result<Vec<FormInfo>> {
        self.get::<DataEnvelope<Vec<FormInfo>>>(&QUESTION_LIST, &[], vec![])
            .await
            .map(|envelope| envelope.data)
    }

    pub async fn reply_question(&self, question_id: &str, answer: FormAnswer) -> Result<()> {
        let params = [question_id];
        self.post_empty(&QUESTION_REPLY, &params, &FormAnswerBody { answer })
            .await
    }

    pub async fn cancel_question(&self, question_id: &str) -> Result<()> {
        let params = [question_id];
        self.delete_empty(&QUESTION_CANCEL, &params).await
    }

    /// `GET /api/command`.
    pub async fn commands(&self, location: Option<&LocationQuery>) -> Result<Vec<CommandInfo>> {
        self.get::<LocationList<CommandInfo>>(&COMMAND_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/reference`.
    pub async fn references(&self, location: Option<&LocationQuery>) -> Result<Vec<ReferenceInfo>> {
        self.get::<LocationList<ReferenceInfo>>(&REFERENCE_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/model`.
    pub async fn models(&self, location: Option<&LocationQuery>) -> Result<Vec<ModelInfo>> {
        self.get::<LocationList<ModelInfo>>(&MODEL_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/aclp/server`.
    pub async fn aclp(&self, location: Option<&LocationQuery>) -> Result<Vec<AclpInfo>> {
        self.get::<DataEnvelope<Vec<AclpInfo>>>(&ACLP_LIST, &[], location_query(location))
            .await
            .map(|e| e.data)
    }

    /// `PATCH /api/aclp/server/:name`: enable or disable one server.
    pub async fn aclp_set(
        &self,
        name: &str,
        enabled: bool,
        location: Option<&LocationQuery>,
    ) -> Result<AclpInfo> {
        let params = [name];
        let query = location_query(location);
        let response = self
            .send(
                &ACLP_SET,
                &params,
                query,
                Some(&serde_json::json!({ "enabled": enabled })),
            )
            .await?;
        decode_json::<DataEnvelope<AclpInfo>>(response).map(|e| e.data)
    }

    /// `POST /api/aclp/server/:name/test`.
    pub async fn aclp_test(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<AclpProbe> {
        let params = [name];
        let response = self
            .send::<Value>(&ACLP_TEST, &params, location_query(location), None)
            .await?;
        decode_json::<DataEnvelope<AclpProbe>>(response).map(|e| e.data)
    }

    /// `POST /api/aclp/server`: add a server and run it now.
    pub async fn aclp_add(
        &self,
        draft: &AclpDraft,
        location: Option<&LocationQuery>,
    ) -> Result<AclpInfo> {
        let response = self
            .send(&ACLP_ADD, &[], location_query(location), Some(draft))
            .await?;
        decode_json::<DataEnvelope<AclpInfo>>(response).map(|e| e.data)
    }

    /// `DELETE /api/aclp/server/:name`.
    pub async fn aclp_remove(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        let params = [name];
        let response = self
            .send::<Value>(&ACLP_REMOVE, &params, location_query(location), None)
            .await?;
        drop(response);
        Ok(())
    }

    /// `GET /api/mcp/server/:name`: how a server is configured, secrets as references.
    pub async fn mcp_config(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<McpConfig> {
        let params = [name];
        self.get::<DataEnvelope<McpConfig>>(&MCP_SERVER_GET, &params, location_query(location))
            .await
            .map(|e| e.data)
    }

    /// `POST /api/mcp/server/:name`: write the server to config and run it now.
    pub async fn mcp_set(
        &self,
        name: &str,
        draft: &McpDraft,
        location: Option<&LocationQuery>,
    ) -> Result<McpSaved> {
        let params = [name];
        let response = self
            .send(
                &MCP_SERVER_SET,
                &params,
                location_query(location),
                Some(draft),
            )
            .await?;
        decode_json::<DataEnvelope<McpSaved>>(response).map(|e| e.data)
    }

    /// `DELETE /api/mcp/server/:name`.
    pub async fn mcp_remove(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        let params = [name];
        let response = self
            .send::<Value>(&MCP_SERVER_REMOVE, &params, location_query(location), None)
            .await?;
        drop(response);
        Ok(())
    }

    /// `POST /api/mcp/server/:name/login`: the URL to open to log in.
    pub async fn mcp_login(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<McpLogin> {
        let params = [name];
        let response = self
            .send::<Value>(&MCP_SERVER_LOGIN, &params, location_query(location), None)
            .await?;
        decode_json::<DataEnvelope<McpLogin>>(response).map(|e| e.data)
    }

    /// `POST /api/mcp/server/:name/logout`.
    pub async fn mcp_logout(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        let params = [name];
        let response = self
            .send::<Value>(&MCP_SERVER_LOGOUT, &params, location_query(location), None)
            .await?;
        drop(response);
        Ok(())
    }

    /// `GET /api/mcp/import`: servers other harnesses configure.
    pub async fn mcp_candidates(
        &self,
        location: Option<&LocationQuery>,
    ) -> Result<Vec<McpCandidate>> {
        self.get::<DataEnvelope<Vec<McpCandidate>>>(&MCP_IMPORT_LIST, &[], location_query(location))
            .await
            .map(|e| e.data)
    }

    /// `POST /api/mcp/import`: import the named candidates.
    pub async fn mcp_import(
        &self,
        ids: &[String],
        location: Option<&LocationQuery>,
    ) -> Result<Vec<McpImported>> {
        let body = serde_json::json!({ "ids": ids });
        let response = self
            .send(&MCP_IMPORT_RUN, &[], location_query(location), Some(&body))
            .await?;
        decode_json::<DataEnvelope<Vec<McpImported>>>(response).map(|e| e.data)
    }

    /// `GET /api/agent`.
    pub async fn agents(&self, location: Option<&LocationQuery>) -> Result<Vec<AgentInfo>> {
        self.get::<LocationList<AgentInfo>>(&AGENT_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/session/:sessionID/task`.
    pub async fn tasks(&self, session_id: &str) -> Result<Vec<TaskInfo>> {
        let params = [session_id];
        self.get::<DataEnvelope<Vec<TaskInfo>>>(&TASK_LIST, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/task/:taskID`.
    pub async fn task(&self, task_id: &str) -> Result<TaskInfo> {
        let params = [task_id];
        self.get(&TASK_GET, &params, vec![]).await
    }

    /// `POST /api/task/:taskID/cancel`.
    pub async fn cancel_task(&self, task_id: &str) -> Result<TaskInfo> {
        let params = [task_id];
        self.post_no_body(&TASK_CANCEL, &params).await
    }

    /// `POST /api/task/:taskID/restart`.
    pub async fn restart_task(&self, task_id: &str) -> Result<TaskInfo> {
        let params = [task_id];
        self.post_no_body(&TASK_RESTART, &params).await
    }

    /// `GET /api/fs/find`: ranked paths under the location matching `query`,
    /// with the directory they are relative to.
    pub async fn find_files(
        &self,
        query: &str,
        limit: u32,
        location: Option<&LocationQuery>,
    ) -> Result<LocationList<FileEntry>> {
        let limit = limit.to_string();
        let query = build_query([
            location_parameter(location),
            parameter("query", Some(query)),
            parameter("limit", Some(&limit)),
        ]);
        self.get(&FS_FIND, &[], query).await
    }

    /// `GET /api/vcs/status`.
    pub async fn vcs_status(&self, location: Option<&LocationQuery>) -> Result<Vec<VcsFileStatus>> {
        self.get::<LocationList<VcsFileStatus>>(&VCS_STATUS, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `PATCH /api/session/:sessionID`: set the title, the metadata, or both.
    /// An empty title asks the server to generate one.
    pub async fn update_session(&self, session_id: &str, update: &SessionUpdate) -> Result<()> {
        let params = [session_id];
        let response = self
            .send(&SESSION_UPDATE, &params, vec![], Some(update))
            .await?;
        drop(response);
        Ok(())
    }

    /// `POST /api/session/:sessionID/move`: move the session to `directory`,
    /// which the server resolves against the session's directory.
    pub async fn move_session(&self, session_id: &str, directory: &str) -> Result<()> {
        let params = [session_id];
        self.post_empty(&SESSION_MOVE, &params, &MoveBody { directory })
            .await
    }

    /// `POST /api/session/:sessionID/synthetic`: admit a synthetic message.
    pub async fn synthetic(&self, session_id: &str, request: &SyntheticRequest) -> Result<()> {
        let params = [session_id];
        self.post::<SyntheticRequest, Value>(&SESSION_SYNTHETIC, &params, request)
            .await
            .map(|_| ())
    }

    /// `POST /api/session/:sessionID/fork`: copy the whole history into a new
    /// session.
    pub async fn fork_session(&self, session_id: &str) -> Result<SessionInfo> {
        let params = [session_id];
        self.post::<Value, DataEnvelope<SessionInfo>>(
            &SESSION_FORK,
            &params,
            &serde_json::json!({}),
        )
        .await
        .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/compact`.
    pub async fn compact(&self, session_id: &str) -> Result<()> {
        let params = [session_id];
        self.post::<Value, Value>(&SESSION_COMPACT, &params, &serde_json::json!({}))
            .await
            .map(|_| ())
    }

    /// `POST /api/session/:sessionID/generate`: answer from the session's
    /// context without adding to it.
    pub async fn generate(&self, session_id: &str, prompt: &str) -> Result<GenerateAnswer> {
        let params = [session_id];
        self.post::<GenerateBody<'_>, DataEnvelope<GenerateAnswer>>(
            &SESSION_GENERATE,
            &params,
            &GenerateBody { prompt },
        )
        .await
        .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/retry`.
    pub async fn retry(&self, session_id: &str) -> Result<RetryResponse> {
        let params = [session_id];
        self.post_no_body(&SESSION_RETRY, &params).await
    }

    /// `POST /api/session/:sessionID/revert/stage`.
    pub async fn revert_stage(&self, session_id: &str, message_id: &str) -> Result<()> {
        let params = [session_id];
        self.post::<RevertBody<'_>, Value>(
            &SESSION_REVERT_STAGE,
            &params,
            &RevertBody { message_id },
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /api/session/:sessionID/revert`.
    pub async fn revert_clear(&self, session_id: &str) -> Result<()> {
        let params = [session_id];
        self.delete_empty(&SESSION_REVERT_CLEAR, &params).await
    }

    /// `DELETE /api/session/:sessionID/inbox/:inboxID`.
    pub async fn cancel_inbox(&self, session_id: &str, inbox_id: &str) -> Result<()> {
        let params = [session_id, inbox_id];
        self.delete_empty(&SESSION_INBOX_CANCEL, &params).await
    }

    /// `POST /api/experimental/session/:sessionID/wait`: return once the
    /// session is idle.
    pub async fn wait_idle(&self, session_id: &str) -> Result<()> {
        let params = [session_id];
        self.post_no_body_empty(&SESSION_WAIT, &params).await
    }

    /// `GET /api/experimental/session/:sessionID/export`.
    pub async fn export_session(&self, session_id: &str) -> Result<SessionExport> {
        let params = [session_id];
        self.get::<DataEnvelope<SessionExport>>(&SESSION_EXPORT, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/skill`.
    pub async fn skills(&self, location: Option<&LocationQuery>) -> Result<Vec<SkillInfo>> {
        self.get::<LocationList<SkillInfo>>(&SKILL_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/skill/settings`.
    pub async fn skill_settings(&self) -> Result<SkillSettings> {
        self.get::<DataEnvelope<SkillSettings>>(&SKILL_SETTINGS_GET, &[], vec![])
            .await
            .map(|e| e.data)
    }

    /// `POST /api/skill/settings`: written to `~/.plasma/config.toml` and
    /// applied at once.
    pub async fn set_skill_settings(&self, patch: &SkillSettingsPatch) -> Result<SkillSettings> {
        let response = self
            .send(&SKILL_SETTINGS_SET, &[], vec![], Some(patch))
            .await?;
        decode_json::<DataEnvelope<SkillSettings>>(response).map(|e| e.data)
    }

    /// `POST /api/compaction/settings`: `[compaction] at` is written to
    /// `~/.plasma/config.toml` and applies from the next step.
    pub async fn set_compaction_at(&self, at: u8) -> Result<CompactionSettings> {
        let response = self
            .send(
                &COMPACTION_SETTINGS_SET,
                &[],
                vec![],
                Some(&serde_json::json!({ "at": at })),
            )
            .await?;
        decode_json::<DataEnvelope<CompactionSettings>>(response).map(|e| e.data)
    }

    /// `GET /api/mcp`.
    pub async fn mcp_servers(&self, location: Option<&LocationQuery>) -> Result<Vec<McpServer>> {
        self.get::<LocationList<McpServer>>(&MCP_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `POST /api/experimental/mcp/:server/connect` or `.../disconnect`.
    pub async fn mcp_connect(
        &self,
        location: Option<&LocationQuery>,
        server: &str,
        connect: bool,
    ) -> Result<()> {
        let spec = if connect {
            &MCP_CONNECT
        } else {
            &MCP_DISCONNECT
        };
        let params = [server];
        let response = self
            .send::<Value>(spec, &params, location_query(location), None)
            .await?;
        drop(response);
        Ok(())
    }

    /// `GET /api/integration`.
    pub async fn integrations(
        &self,
        location: Option<&LocationQuery>,
    ) -> Result<Vec<IntegrationInfo>> {
        self.get::<LocationList<IntegrationInfo>>(&INTEGRATION_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `POST /api/integration/:integrationID/connect/key`.
    pub async fn connect_key(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        key: &str,
    ) -> Result<()> {
        let params = [integration];
        let response = self
            .send(
                &INTEGRATION_KEY,
                &params,
                location_query(location),
                Some(&KeyBody { key }),
            )
            .await?;
        drop(response);
        Ok(())
    }

    /// `GET /api/provider`: configured and built-in providers.
    pub async fn providers(&self, location: Option<&LocationQuery>) -> Result<Vec<ProviderInfo>> {
        self.get::<LocationList<ProviderInfo>>(&PROVIDER_LIST, &[], location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/provider/:providerID`.
    pub async fn provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
    ) -> Result<ProviderInfo> {
        let params = [provider];
        self.get::<DataEnvelope<ProviderInfo>>(&PROVIDER_GET, &params, location_query(location))
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/provider/:providerID`: create a provider in user `config.toml` and hot-add it.
    pub async fn create_provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
        body: &ProviderPatch,
    ) -> Result<ProviderInfo> {
        let params = [provider];
        let response = self
            .send(
                &PROVIDER_CREATE,
                &params,
                location_query(location),
                Some(body),
            )
            .await?;
        decode_json::<DataEnvelope<ProviderInfo>>(response).map(|envelope| envelope.data)
    }

    /// `PATCH /api/provider/:providerID`: update a provider (or override a built-in preset).
    pub async fn update_provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
        body: &ProviderPatch,
    ) -> Result<ProviderInfo> {
        let params = [provider];
        let response = self
            .send(
                &PROVIDER_UPDATE,
                &params,
                location_query(location),
                Some(body),
            )
            .await?;
        decode_json::<DataEnvelope<ProviderInfo>>(response).map(|envelope| envelope.data)
    }

    /// `DELETE /api/provider/:providerID`: remove a provider or a built-in preset override.
    pub async fn delete_provider(
        &self,
        location: Option<&LocationQuery>,
        provider: &str,
    ) -> Result<()> {
        let params = [provider];
        let response = self
            .send(
                &PROVIDER_DELETE,
                &params,
                location_query(location),
                Option::<&()>::None,
            )
            .await?;
        drop(response);
        Ok(())
    }

    /// `POST /api/integration/:integrationID/connect/custom`: install an
    /// OpenAI-compatible provider named `integration`.
    pub async fn connect_custom(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        base_url: &str,
        key: Option<&str>,
    ) -> Result<()> {
        let params = [integration];
        let response = self
            .send(
                &INTEGRATION_CUSTOM,
                &params,
                location_query(location),
                Some(&CustomBody { base_url, key }),
            )
            .await?;
        drop(response);
        Ok(())
    }

    /// `POST /api/integration/:integrationID/connect/oauth`.
    pub async fn connect_oauth(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        method: &str,
    ) -> Result<OAuthAttempt> {
        let params = [integration];
        let response = self
            .send(
                &INTEGRATION_OAUTH,
                &params,
                location_query(location),
                Some(&MethodBody { method_id: method }),
            )
            .await?;
        decode_json::<DataEnvelope<OAuthAttempt>>(response).map(|envelope| envelope.data)
    }

    /// `GET /api/integration/:integrationID/connect/oauth/:attemptID`.
    pub async fn oauth_status(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
    ) -> Result<AttemptStatus> {
        let params = [integration, attempt];
        self.get::<DataEnvelope<AttemptStatus>>(
            &INTEGRATION_OAUTH_STATUS,
            &params,
            location_query(location),
        )
        .await
        .map(|envelope| envelope.data)
    }

    /// `POST /api/integration/:integrationID/connect/oauth/:attemptID/complete`.
    pub async fn complete_oauth(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
        code: Option<&str>,
    ) -> Result<()> {
        let params = [integration, attempt];
        let response = self
            .send(
                &INTEGRATION_OAUTH_COMPLETE,
                &params,
                location_query(location),
                Some(&CodeBody { code }),
            )
            .await?;
        drop(response);
        Ok(())
    }

    /// `POST /api/integration/:integrationID/connect/command`.
    pub async fn connect_command(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        method: &str,
    ) -> Result<CommandAttempt> {
        let params = [integration];
        let response = self
            .send(
                &INTEGRATION_COMMAND,
                &params,
                location_query(location),
                Some(&MethodBody { method_id: method }),
            )
            .await?;
        decode_json::<DataEnvelope<CommandAttempt>>(response).map(|envelope| envelope.data)
    }

    /// `GET /api/integration/:integrationID/connect/command/:attemptID`.
    pub async fn command_status(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
    ) -> Result<AttemptStatus> {
        let params = [integration, attempt];
        self.get::<DataEnvelope<AttemptStatus>>(
            &INTEGRATION_COMMAND_STATUS,
            &params,
            location_query(location),
        )
        .await
        .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/context/breakdown`.
    pub async fn context_breakdown(&self, session_id: &str) -> Result<ContextBreakdown> {
        let params = [session_id];
        self.get::<DataEnvelope<ContextBreakdown>>(&SESSION_CONTEXT, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/tools`.
    pub async fn session_tools(&self, session_id: &str) -> Result<ToolsInfo> {
        let params = [session_id];
        self.get::<DataEnvelope<ToolsInfo>>(&SESSION_TOOLS, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/diff`.
    pub async fn session_diff(&self, session_id: &str) -> Result<Vec<FileDiff>> {
        let params = [session_id];
        self.get::<DataEnvelope<Vec<FileDiff>>>(&SESSION_DIFF, &params, vec![])
            .await
            .map(|envelope| envelope.data)
    }

    async fn get<T: DeserializeOwned>(
        &self,
        spec: &OperationSpec,
        params: &[&str],
        query: Query,
    ) -> Result<T> {
        decode_json(self.send::<Value>(spec, params, query, None).await?)
    }

    async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        spec: &OperationSpec,
        params: &[&str],
        body: &B,
    ) -> Result<T> {
        decode_json(self.send(spec, params, vec![], Some(body)).await?)
    }

    async fn post_empty<B: Serialize>(
        &self,
        spec: &OperationSpec,
        params: &[&str],
        body: &B,
    ) -> Result<()> {
        self.send(spec, params, vec![], Some(body)).await.map(drop)
    }

    async fn post_no_body<T: DeserializeOwned>(
        &self,
        spec: &OperationSpec,
        params: &[&str],
    ) -> Result<T> {
        self.get(spec, params, vec![]).await
    }

    async fn post_no_body_empty(&self, spec: &OperationSpec, params: &[&str]) -> Result<()> {
        self.send::<Value>(spec, params, vec![], None)
            .await
            .map(drop)
    }

    async fn delete_empty(&self, spec: &OperationSpec, params: &[&str]) -> Result<()> {
        self.post_no_body_empty(spec, params).await
    }

    async fn send<B: Serialize>(
        &self,
        spec: &OperationSpec,
        params: &[&str],
        query: Query,
        body: Option<&B>,
    ) -> Result<Value> {
        let body = body
            .map_or(Ok(Value::Null), serde_json::to_value)
            .map_err(|error| Error::Malformed(format!("{} request: {error}", spec.id)))?;
        self.backend.call(spec.id, params, &query, body).await
    }
}

/// Optional filters for `session.list`.
#[derive(Debug, Clone, Default)]
pub struct SessionListQuery {
    pub limit: Option<u32>,
    pub order: Option<Order>,
    pub archived: bool,
    pub tree: bool,
}

/// Optional filters for `session.message.list`.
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

/// The body of `session.create`. An agent or model left `None` takes the
/// server default.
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

/// The body of `session.prompt`.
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

/// The body of `session.command`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRequest {
    pub name: String,
    pub text: String,
}

#[derive(Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum ShellRequest<'a> {
    Foreground { command: &'a str },
    Background { background_command: &'a str },
}

/// The body of `session.update`. A field left `None` is not sent.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

/// The body of `session.synthetic`.
#[derive(Debug, Clone, Serialize)]
pub struct SyntheticRequest {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Serialize)]
struct MoveBody<'a> {
    directory: &'a str,
}

#[derive(Serialize)]
struct GenerateBody<'a> {
    prompt: &'a str,
}

#[derive(Serialize)]
struct RevertBody<'a> {
    #[serde(rename = "messageID")]
    message_id: &'a str,
}

#[derive(Serialize)]
struct KeyBody<'a> {
    key: &'a str,
}

#[derive(Serialize)]
struct CustomBody<'a> {
    #[serde(rename = "baseURL")]
    base_url: &'a str,
    key: Option<&'a str>,
}

#[derive(Serialize)]
struct MethodBody<'a> {
    #[serde(rename = "methodID")]
    method_id: &'a str,
}

#[derive(Serialize)]
struct CodeBody<'a> {
    code: Option<&'a str>,
}

#[derive(Serialize)]
struct ModelBody<'a> {
    model: &'a ModelRef,
}

#[derive(Serialize)]
struct PermissionReplyBody<'a> {
    decision: PermissionReply,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a str>,
}

#[derive(Serialize)]
struct FormAnswerBody {
    answer: FormAnswer,
}

fn location_query(location: Option<&LocationQuery>) -> Query {
    build_query([location_parameter(location)])
}

fn location_parameter(location: Option<&LocationQuery>) -> Option<(&'static str, String)> {
    parameter(DIRECTORY_KEY, location.and_then(LocationQuery::get))
}

fn decode_json<T: DeserializeOwned>(response: Value) -> Result<T> {
    serde_json::from_value(response)
        .map_err(|error| Error::Malformed(format!("invalid operation result: {error}")))
}
