//! HTTP transport, endpoint policy, credentials and the committed operation
//! table.
//!
//! The table is the contract surface: every request the client makes names one
//! entry here, and `tests/contract.rs` checks each entry against
//! `crates/plasma-protocol/openapi.json`.

use crate::error::{Error, Result};
use crate::location::{LocationQuery, encode_component};
use crate::types::{
    AclpDraft, AclpInfo, AclpProbe, AgentInfo, AttemptStatus, CommandAttempt, CommandInfo,
    CompactionSettings, ConfigEntry, ContextBreakdown, DataEnvelope, FileDiff, FileEntry,
    FormAnswer, FormInfo, GenerateAnswer, InboxUser, IntegrationInfo, InterruptResponse,
    LocationInfo, LocationList, McpCandidate, McpConfig, McpDraft, McpImported, McpLogin, McpSaved,
    McpServer, MermaidDiagram, MermaidRequest, MessagePage, ModelInfo, ModelRef, ModelSelection,
    ModelSelectionUpdate, OAuthAttempt, PermissionReply, PermissionRequest, ReferenceInfo,
    RetryResponse, ServerInfo, SessionExport, SessionInfo, SessionPage, SkillInfo, SkillSettings,
    SkillSettingsPatch, StemInfo, StemPatch, StemRun, StemStarted, TaskInfo, ToolsInfo,
    VcsFileStatus, VcsInfo, VcsResponse, WorkflowDefinition, WorkflowDetail, WorkflowRun,
    WorkflowScript, WorkflowStep,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::Duration;
use url::{Host, Url};

/// The deadline for one non-streaming request, from connect to the end of the
/// body. A half-open connection then fails instead of hanging an effect.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// The literal Basic-auth username. The server compares it byte for byte.
pub const USERNAME: &str = "plasma";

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
const WORKFLOW_REQUIRED: &[&str] = &["id", "sessionID", "workflow", "source", "status", "time"];
const WORKFLOW_STEP_REQUIRED: &[&str] =
    &["runID", "id", "kind", "title", "state", "attempt", "time"];
const WORKFLOW_DETAIL_REQUIRED: &[&str] = &["run", "steps"];
const WORKFLOW_DEFINITION_REQUIRED: &[&str] = &["name", "source"];
const WORKFLOW_SOURCE_REQUIRED: &[&str] = &["script", "digest"];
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
    WORKFLOW_LIST,
    "workflow.list",
    Get,
    "/api/session/{sessionID}/workflow",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Workflow.Run"),
    WORKFLOW_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_RECENT,
    "workflow.recent",
    Get,
    "/api/workflow",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Workflow.Run"),
    WORKFLOW_REQUIRED,
    &["sessionID", "limit"],
    &[]
);
operation!(
    WORKFLOW_DEFINITIONS,
    "workflow.definition.list",
    Get,
    "/api/session/{sessionID}/workflow/definition",
    Envelope,
    200,
    SchemaCheck::EnvelopeItems("Workflow.Definition"),
    WORKFLOW_DEFINITION_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_SOURCE,
    "workflow.definition.source",
    Get,
    "/api/session/{sessionID}/workflow/definition/{workflow}/source",
    Json,
    200,
    SchemaCheck::Inline,
    WORKFLOW_SOURCE_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_START,
    "workflow.start",
    Post,
    "/api/session/{sessionID}/workflow",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Run"),
    WORKFLOW_REQUIRED,
    QUERY_NONE,
    &["workflow"]
);
operation!(
    WORKFLOW_SAVE,
    "workflow.save",
    Post,
    "/api/workflow/{runID}/save",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Definition"),
    WORKFLOW_DEFINITION_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_GET,
    "workflow.get",
    Get,
    "/api/workflow/{runID}",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Detail"),
    WORKFLOW_DETAIL_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_PAUSE,
    "workflow.pause",
    Post,
    "/api/workflow/{runID}/pause",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Run"),
    WORKFLOW_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_RESUME,
    "workflow.resume",
    Post,
    "/api/workflow/{runID}/resume",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Run"),
    WORKFLOW_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_RETRY,
    "workflow.retry",
    Post,
    "/api/workflow/{runID}/retry",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Run"),
    WORKFLOW_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_CANCEL,
    "workflow.cancel",
    Post,
    "/api/workflow/{runID}/cancel",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Run"),
    WORKFLOW_REQUIRED,
    QUERY_NONE,
    &[]
);
operation!(
    WORKFLOW_SKIP,
    "workflow.skip",
    Post,
    "/api/workflow/{runID}/step/{stepID}/skip",
    Json,
    200,
    SchemaCheck::Ref("Workflow.Step"),
    WORKFLOW_STEP_REQUIRED,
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
    STEM_LIST,
    "stem.list",
    Get,
    "/api/stem",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    STEM_SET,
    "stem.set",
    Post,
    "/api/stem/{name}",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    STEM_REMOVE,
    "stem.remove",
    Delete,
    "/api/stem/{name}",
    Empty,
    204,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    STEM_RUN,
    "stem.run",
    Post,
    "/api/stem/{name}/run",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
);
operation!(
    STEM_RUN_LIST,
    "stem.run.list",
    Get,
    "/api/stem/{name}/run",
    Envelope,
    200,
    SchemaCheck::None,
    &[],
    QUERY_LOCATION,
    &[]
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
    &WORKFLOW_LIST,
    &WORKFLOW_RECENT,
    &WORKFLOW_DEFINITIONS,
    &WORKFLOW_SOURCE,
    &WORKFLOW_START,
    &WORKFLOW_SAVE,
    &WORKFLOW_GET,
    &WORKFLOW_PAUSE,
    &WORKFLOW_RESUME,
    &WORKFLOW_RETRY,
    &WORKFLOW_CANCEL,
    &WORKFLOW_SKIP,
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
    &STEM_LIST,
    &STEM_SET,
    &STEM_REMOVE,
    &STEM_RUN,
    &STEM_RUN_LIST,
    &MCP_CONNECT,
    &MCP_DISCONNECT,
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

/// The operations plasma-server answers with 404. The TUI hides or refuses
/// what only calls these; `tests/unsupported.rs` keeps the list equal to the
/// server's.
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

/// The contents of the local registration file.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Registration {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    pub url: String,
    pub pid: u32,
    #[serde(default)]
    pub password: Option<String>,
}

impl Registration {
    /// Read and decode one registration file.
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| Error::Registration(format!("{}: {error}", path.display())))?;
        toml::from_str(&text)
            .map_err(|error| Error::Registration(format!("{}: {error}", path.display())))
    }

    /// Build an endpoint from the registration, validating its transport policy.
    pub fn endpoint(&self, allow_plaintext: bool) -> Result<Endpoint> {
        let mut endpoint = Endpoint::parse_with(&self.url, allow_plaintext)?;
        if let Some(password) = &self.password {
            endpoint = endpoint.with_password(password.clone());
        }
        Ok(endpoint)
    }
}

/// A server endpoint plus its in-memory credential.
#[derive(Clone)]
pub struct Endpoint {
    url: Url,
    password: Option<String>,
    allow_plaintext: bool,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Endpoint")
            .field("url", &self.url.as_str())
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("allow_plaintext", &self.allow_plaintext)
            .finish()
    }
}

impl Endpoint {
    /// Parse a URL and enforce the transport policy.
    pub fn parse(input: &str) -> Result<Self> {
        Self::parse_with(input, false)
    }

    /// Parse a URL, optionally allowing plaintext outside loopback.
    pub fn parse_with(input: &str, allow_plaintext: bool) -> Result<Self> {
        let url =
            Url::parse(input).map_err(|error| Error::Endpoint(format!("{input}: {error}")))?;
        validate_transport(&url, allow_plaintext)?;
        Ok(Self {
            url: normalize_base(url),
            password: None,
            allow_plaintext,
        })
    }

    /// Attach the password received over the stdin handshake.
    pub fn with_password(mut self, password: impl Into<String>) -> Self {
        self.password = Some(password.into());
        self
    }

    /// The endpoint URL, always with a trailing slash on the base path.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The `Authorization` header value, or `None` when the server has no password.
    pub fn authorization(&self) -> Option<String> {
        self.password
            .as_ref()
            .map(|password| basic_authorization(USERNAME, password))
    }
}

/// Encode Basic credentials for the `Authorization` header.
pub fn basic_authorization(username: &str, password: &str) -> String {
    format!(
        "Basic {}",
        STANDARD.encode(format!("{username}:{password}"))
    )
}

fn validate_transport(url: &Url, allow_plaintext: bool) -> Result<()> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if allow_plaintext || is_loopback(url) => Ok(()),
        "http" => Err(Error::Endpoint(format!(
            "{} is plaintext outside loopback; use https or --allow-plaintext",
            url.as_str()
        ))),
        scheme => Err(Error::Endpoint(format!(
            "{} uses unsupported scheme {scheme}",
            url.as_str()
        ))),
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name.eq_ignore_ascii_case("localhost")
                || name.to_ascii_lowercase().ends_with(".localhost")
        }
        None => false,
    }
}

fn normalize_base(mut url: Url) -> Url {
    if !url.path().ends_with('/') {
        let mut path = url.path().to_string();
        path.push('/');
        url.set_path(&path);
    }
    url
}

/// Join an operation path onto an endpoint, keeping any base path prefix.
pub(crate) fn join(base: &Url, path: &str) -> Result<Url> {
    base.join(path.trim_start_matches('/'))
        .map_err(|error| Error::Endpoint(format!("{}: {error}", base.as_str())))
}

/// Percent-encode one path segment.
fn encode_segment(value: &str) -> String {
    encode_component(value)
}

/// Fill `{parameter}` placeholders in order.
pub(crate) fn render_path(template: &str, values: &[&str]) -> String {
    values.iter().fold(template.to_string(), |path, value| {
        let Some(start) = path.find('{') else {
            return path;
        };
        let Some(offset) = path[start..].find('}') else {
            return path;
        };
        format!(
            "{}{}{}",
            &path[..start],
            encode_segment(value),
            &path[start + offset + 1..]
        )
    })
}

fn build_query(parts: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let encoded: Vec<String> = parts.into_iter().flatten().collect();
    if encoded.is_empty() {
        return None;
    }
    Some(encoded.join("&"))
}

fn parameter(key: &str, value: Option<&str>) -> Option<String> {
    value.map(|value| format!("{key}={}", encode_component(value)))
}

/// The TUI's HTTP client for one server endpoint.
pub struct Client {
    http: reqwest::Client,
    endpoint: RwLock<Endpoint>,
    registration: Option<(PathBuf, bool)>,
    timeout: Duration,
}

impl Client {
    /// Build a client. Transport policy is validated before the HTTP stack is
    /// constructed, so a bad endpoint fails without opening a connection.
    pub fn new(endpoint: Endpoint) -> Result<Self> {
        Ok(Self {
            http: http_client()?,
            endpoint: RwLock::new(endpoint),
            registration: None,
            timeout: REQUEST_TIMEOUT,
        })
    }

    /// Follow the background server's registration file, as the event client
    /// does. A request that cannot reach the server or is refused its
    /// credential re-reads the file and is sent once more when the server moved.
    pub fn with_registration(mut self, path: impl Into<PathBuf>, allow_plaintext: bool) -> Self {
        self.registration = Some((path.into(), allow_plaintext));
        self
    }

    /// Override the per-request deadline, for tests.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The endpoint this client currently talks to.
    pub fn endpoint(&self) -> Endpoint {
        match self.endpoint.read() {
            Ok(endpoint) => endpoint.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// `GET /api/info`.
    pub async fn server_info(&self) -> Result<ServerInfo> {
        self.get(&SERVER_INFO, SERVER_INFO.path, None).await
    }

    /// `GET /api/config`.
    pub async fn model_selection(&self) -> Result<ModelSelection> {
        self.get(&MODEL_SELECTION_GET, MODEL_SELECTION_GET.path, None)
            .await
    }

    pub async fn select_model(&self, update: &ModelSelectionUpdate) -> Result<ModelSelection> {
        self.post(&MODEL_SELECTION_SET, MODEL_SELECTION_SET.path, update)
            .await
    }

    pub async fn config(&self, location: Option<&LocationQuery>) -> Result<Vec<ConfigEntry>> {
        self.get(&CONFIG_GET, CONFIG_GET.path, location_query(location))
            .await
    }

    /// `GET /api/location`.
    pub async fn location(&self, location: Option<&LocationQuery>) -> Result<LocationInfo> {
        self.get(&LOCATION_GET, LOCATION_GET.path, location_query(location))
            .await
    }

    /// `GET /api/vcs`: the location's branch.
    pub async fn vcs(&self, location: Option<&LocationQuery>) -> Result<VcsInfo> {
        self.get::<VcsResponse>(&VCS_GET, VCS_GET.path, location_query(location))
            .await
            .map(|response| response.data)
    }

    /// `POST /api/location/reload`.
    pub async fn reload_location(&self) -> Result<()> {
        self.post_no_body_empty(&LOCATION_RELOAD, LOCATION_RELOAD.path)
            .await
    }

    /// `GET /api/session`.
    pub async fn sessions(&self, query: &SessionListQuery) -> Result<SessionPage> {
        let limit = query.limit.map(|limit| limit.to_string());
        let encoded = build_query([
            parameter("limit", limit.as_deref()),
            parameter("order", query.order.map(Order::as_str)),
            parameter("archived", query.archived.then_some("true")),
            parameter("tree", query.tree.then_some("true")),
        ]);
        self.get(&SESSION_LIST, SESSION_LIST.path, encoded).await
    }

    /// `POST /api/session`.
    pub async fn create_session(&self, request: &SessionCreateRequest) -> Result<SessionInfo> {
        self.post::<SessionCreateRequest, DataEnvelope<SessionInfo>>(
            &SESSION_CREATE,
            SESSION_CREATE.path,
            request,
        )
        .await
        .map(|envelope| envelope.data)
    }

    /// `GET /api/session/active`: the sessions with execution in flight on
    /// this server. A session absent from the result is idle.
    pub async fn active_sessions(&self) -> Result<Vec<String>> {
        self.get::<DataEnvelope<std::collections::BTreeMap<String, Value>>>(
            &SESSION_ACTIVE,
            SESSION_ACTIVE.path,
            None,
        )
        .await
        .map(|envelope| envelope.data.into_keys().collect())
    }

    /// `GET /api/session/:sessionID`.
    pub async fn session(&self, session_id: &str) -> Result<SessionInfo> {
        let path = render_path(SESSION_GET.path, &[session_id]);
        self.get::<DataEnvelope<SessionInfo>>(&SESSION_GET, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/message`.
    pub async fn messages(
        &self,
        session_id: &str,
        query: &MessageListQuery,
    ) -> Result<MessagePage> {
        let path = render_path(SESSION_MESSAGES.path, &[session_id]);
        let limit = query.limit.map(|limit| limit.to_string());
        let encoded = build_query([
            parameter("limit", limit.as_deref()),
            parameter("order", query.order.map(Order::as_str)),
            parameter("cursor", query.cursor.as_deref()),
        ]);
        self.get(&SESSION_MESSAGES, &path, encoded).await
    }

    /// `POST /api/session/:sessionID/prompt`.
    pub async fn prompt(&self, session_id: &str, request: &PromptRequest) -> Result<InboxUser> {
        let path = render_path(SESSION_PROMPT.path, &[session_id]);
        self.post::<PromptRequest, DataEnvelope<InboxUser>>(&SESSION_PROMPT, &path, request)
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/command`.
    pub async fn command(&self, session_id: &str, request: &CommandRequest) -> Result<()> {
        let path = render_path(SESSION_COMMAND.path, &[session_id]);
        self.post_empty(&SESSION_COMMAND, &path, request).await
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
        let path = render_path(SESSION_SHELL.path, &[session_id]);
        let response = self
            .send_within(
                &SESSION_SHELL,
                &path,
                None,
                Some(&if background {
                    ShellRequest::Background {
                        background_command: command,
                    }
                } else {
                    ShellRequest::Foreground { command }
                }),
                None,
            )
            .await?;
        decode_empty(response).await
    }

    /// `POST /api/session/:sessionID/model`.
    pub async fn switch_model(&self, session_id: &str, model: &ModelRef) -> Result<()> {
        let path = render_path(SESSION_MODEL.path, &[session_id]);
        self.post_empty(&SESSION_MODEL, &path, &ModelBody { model })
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
            MERMAID_RENDER.path,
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
        let path = render_path(SESSION_INPUT.path, &[session_id, request_id]);
        self.get::<DataEnvelope<Option<crate::InputReceipt>>>(&SESSION_INPUT, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/interrupt`.
    pub async fn interrupt(&self, session_id: &str) -> Result<InterruptResponse> {
        let path = render_path(SESSION_INTERRUPT.path, &[session_id]);
        self.post_no_body(&SESSION_INTERRUPT, &path).await
    }

    /// `POST /api/session/:sessionID/background`: move the session's running
    /// foreground tools into background observation. Idle is a no-op.
    pub async fn background(&self, session_id: &str) -> Result<()> {
        let path = render_path(SESSION_BACKGROUND.path, &[session_id]);
        self.post_no_body_empty(&SESSION_BACKGROUND, &path).await
    }

    /// `GET /api/session/:sessionID/permission`.
    pub async fn permissions(&self, session_id: &str) -> Result<Vec<PermissionRequest>> {
        let path = render_path(SESSION_PERMISSIONS.path, &[session_id]);
        self.get::<DataEnvelope<Vec<PermissionRequest>>>(&SESSION_PERMISSIONS, &path, None)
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
        let path = render_path(SESSION_PERMISSION_REPLY.path, &[session_id, request_id]);
        let body = PermissionReplyBody {
            decision: reply,
            message,
        };
        self.post_empty(&SESSION_PERMISSION_REPLY, &path, &body)
            .await
    }

    /// `GET /api/session/:sessionID/form`.
    pub async fn forms(&self, session_id: &str) -> Result<Vec<FormInfo>> {
        let path = render_path(SESSION_FORMS.path, &[session_id]);
        self.get::<DataEnvelope<Vec<FormInfo>>>(&SESSION_FORMS, &path, None)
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
        let path = render_path(SESSION_FORM_REPLY.path, &[session_id, form_id]);
        self.post_empty(&SESSION_FORM_REPLY, &path, &FormAnswerBody { answer })
            .await
    }

    /// `DELETE /api/session/:sessionID/form/:formID`.
    pub async fn cancel_form(&self, session_id: &str, form_id: &str) -> Result<()> {
        let path = render_path(SESSION_FORM_CANCEL.path, &[session_id, form_id]);
        self.delete_empty(&SESSION_FORM_CANCEL, &path).await
    }

    pub async fn questions(&self) -> Result<Vec<FormInfo>> {
        self.get::<DataEnvelope<Vec<FormInfo>>>(&QUESTION_LIST, QUESTION_LIST.path, None)
            .await
            .map(|envelope| envelope.data)
    }

    pub async fn reply_question(&self, question_id: &str, answer: FormAnswer) -> Result<()> {
        let path = render_path(QUESTION_REPLY.path, &[question_id]);
        self.post_empty(&QUESTION_REPLY, &path, &FormAnswerBody { answer })
            .await
    }

    pub async fn cancel_question(&self, question_id: &str) -> Result<()> {
        let path = render_path(QUESTION_CANCEL.path, &[question_id]);
        self.delete_empty(&QUESTION_CANCEL, &path).await
    }

    /// `GET /api/command`.
    pub async fn commands(&self, location: Option<&LocationQuery>) -> Result<Vec<CommandInfo>> {
        self.get::<LocationList<CommandInfo>>(
            &COMMAND_LIST,
            COMMAND_LIST.path,
            location_query(location),
        )
        .await
        .map(|list| list.data)
    }

    /// `GET /api/reference`.
    pub async fn references(&self, location: Option<&LocationQuery>) -> Result<Vec<ReferenceInfo>> {
        self.get::<LocationList<ReferenceInfo>>(
            &REFERENCE_LIST,
            REFERENCE_LIST.path,
            location_query(location),
        )
        .await
        .map(|list| list.data)
    }

    /// `GET /api/model`.
    pub async fn models(&self, location: Option<&LocationQuery>) -> Result<Vec<ModelInfo>> {
        self.get::<LocationList<ModelInfo>>(&MODEL_LIST, MODEL_LIST.path, location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/aclp/server`.
    pub async fn aclp(&self, location: Option<&LocationQuery>) -> Result<Vec<AclpInfo>> {
        self.get::<DataEnvelope<Vec<AclpInfo>>>(
            &ACLP_LIST,
            ACLP_LIST.path,
            location_query(location),
        )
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
        let path = render_path(ACLP_SET.path, &[name]);
        let query = location_query(location);
        let response = self
            .send(
                &ACLP_SET,
                &path,
                query,
                Some(&serde_json::json!({ "enabled": enabled })),
            )
            .await?;
        decode_json::<DataEnvelope<AclpInfo>>(response)
            .await
            .map(|e| e.data)
    }

    /// `POST /api/aclp/server/:name/test`.
    pub async fn aclp_test(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<AclpProbe> {
        let path = render_path(ACLP_TEST.path, &[name]);
        let response = self
            .send::<Value>(&ACLP_TEST, &path, location_query(location), None)
            .await?;
        decode_json::<DataEnvelope<AclpProbe>>(response)
            .await
            .map(|e| e.data)
    }

    /// `POST /api/aclp/server`: add a server and run it now.
    pub async fn aclp_add(
        &self,
        draft: &AclpDraft,
        location: Option<&LocationQuery>,
    ) -> Result<AclpInfo> {
        let response = self
            .send(
                &ACLP_ADD,
                ACLP_ADD.path,
                location_query(location),
                Some(draft),
            )
            .await?;
        decode_json::<DataEnvelope<AclpInfo>>(response)
            .await
            .map(|e| e.data)
    }

    /// `DELETE /api/aclp/server/:name`.
    pub async fn aclp_remove(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        let path = render_path(ACLP_REMOVE.path, &[name]);
        let response = self
            .send::<Value>(&ACLP_REMOVE, &path, location_query(location), None)
            .await?;
        decode_empty(response).await
    }

    /// `GET /api/mcp/server/:name`: how a server is configured, secrets as references.
    pub async fn mcp_config(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<McpConfig> {
        let path = render_path(MCP_SERVER_GET.path, &[name]);
        self.get::<DataEnvelope<McpConfig>>(&MCP_SERVER_GET, &path, location_query(location))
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
        let path = render_path(MCP_SERVER_SET.path, &[name]);
        let response = self
            .send(
                &MCP_SERVER_SET,
                &path,
                location_query(location),
                Some(draft),
            )
            .await?;
        decode_json::<DataEnvelope<McpSaved>>(response)
            .await
            .map(|e| e.data)
    }

    /// `DELETE /api/mcp/server/:name`.
    pub async fn mcp_remove(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        let path = render_path(MCP_SERVER_REMOVE.path, &[name]);
        let response = self
            .send::<Value>(&MCP_SERVER_REMOVE, &path, location_query(location), None)
            .await?;
        decode_empty(response).await
    }

    /// `POST /api/mcp/server/:name/login`: the URL to open to log in.
    pub async fn mcp_login(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<McpLogin> {
        let path = render_path(MCP_SERVER_LOGIN.path, &[name]);
        let response = self
            .send::<Value>(&MCP_SERVER_LOGIN, &path, location_query(location), None)
            .await?;
        decode_json::<DataEnvelope<McpLogin>>(response)
            .await
            .map(|e| e.data)
    }

    /// `POST /api/mcp/server/:name/logout`.
    pub async fn mcp_logout(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        let path = render_path(MCP_SERVER_LOGOUT.path, &[name]);
        let response = self
            .send::<Value>(&MCP_SERVER_LOGOUT, &path, location_query(location), None)
            .await?;
        decode_empty(response).await
    }

    /// `GET /api/stem`.
    pub async fn stems(&self, location: Option<&LocationQuery>) -> Result<Vec<StemInfo>> {
        self.get::<DataEnvelope<Vec<StemInfo>>>(
            &STEM_LIST,
            STEM_LIST.path,
            location_query(location),
        )
        .await
        .map(|e| e.data)
    }

    /// `POST /api/stem/:name`: pause or resume by writing `enabled` to its file.
    pub async fn stem_set(
        &self,
        name: &str,
        patch: &StemPatch,
        location: Option<&LocationQuery>,
    ) -> Result<StemInfo> {
        let path = render_path(STEM_SET.path, &[name]);
        let response = self
            .send(&STEM_SET, &path, location_query(location), Some(patch))
            .await?;
        decode_json::<DataEnvelope<StemInfo>>(response)
            .await
            .map(|e| e.data)
    }

    /// `DELETE /api/stem/:name`: removes its file and memory.
    pub async fn stem_remove(&self, name: &str, location: Option<&LocationQuery>) -> Result<()> {
        let path = render_path(STEM_REMOVE.path, &[name]);
        let response = self
            .send::<Value>(&STEM_REMOVE, &path, location_query(location), None)
            .await?;
        decode_empty(response).await
    }

    /// `POST /api/stem/:name/run`: one manual run, as a session.
    pub async fn stem_run(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<StemStarted> {
        let path = render_path(STEM_RUN.path, &[name]);
        let response = self
            .send::<Value>(&STEM_RUN, &path, location_query(location), None)
            .await?;
        decode_json::<DataEnvelope<StemStarted>>(response)
            .await
            .map(|e| e.data)
    }

    /// `GET /api/stem/:name/run`: its latest runs, newest first.
    pub async fn stem_runs(
        &self,
        name: &str,
        location: Option<&LocationQuery>,
    ) -> Result<Vec<StemRun>> {
        let path = render_path(STEM_RUN_LIST.path, &[name]);
        self.get::<DataEnvelope<Vec<StemRun>>>(&STEM_RUN_LIST, &path, location_query(location))
            .await
            .map(|e| e.data)
    }

    /// `GET /api/mcp/import`: servers other harnesses configure.
    pub async fn mcp_candidates(
        &self,
        location: Option<&LocationQuery>,
    ) -> Result<Vec<McpCandidate>> {
        self.get::<DataEnvelope<Vec<McpCandidate>>>(
            &MCP_IMPORT_LIST,
            MCP_IMPORT_LIST.path,
            location_query(location),
        )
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
            .send(
                &MCP_IMPORT_RUN,
                MCP_IMPORT_RUN.path,
                location_query(location),
                Some(&body),
            )
            .await?;
        decode_json::<DataEnvelope<Vec<McpImported>>>(response)
            .await
            .map(|e| e.data)
    }

    /// `GET /api/agent`.
    pub async fn agents(&self, location: Option<&LocationQuery>) -> Result<Vec<AgentInfo>> {
        self.get::<LocationList<AgentInfo>>(&AGENT_LIST, AGENT_LIST.path, location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/session/:sessionID/task`.
    pub async fn tasks(&self, session_id: &str) -> Result<Vec<TaskInfo>> {
        let path = render_path(TASK_LIST.path, &[session_id]);
        self.get::<DataEnvelope<Vec<TaskInfo>>>(&TASK_LIST, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/task/:taskID`.
    pub async fn task(&self, task_id: &str) -> Result<TaskInfo> {
        let path = render_path(TASK_GET.path, &[task_id]);
        self.get(&TASK_GET, &path, None).await
    }

    /// `POST /api/task/:taskID/cancel`.
    pub async fn cancel_task(&self, task_id: &str) -> Result<TaskInfo> {
        let path = render_path(TASK_CANCEL.path, &[task_id]);
        self.post_no_body(&TASK_CANCEL, &path).await
    }

    /// `POST /api/task/:taskID/restart`.
    pub async fn restart_task(&self, task_id: &str) -> Result<TaskInfo> {
        let path = render_path(TASK_RESTART.path, &[task_id]);
        self.post_no_body(&TASK_RESTART, &path).await
    }

    /// `GET /api/session/:sessionID/workflow`.
    pub async fn workflows(&self, session_id: &str) -> Result<Vec<WorkflowRun>> {
        let path = render_path(WORKFLOW_LIST.path, &[session_id]);
        self.get::<DataEnvelope<Vec<WorkflowRun>>>(&WORKFLOW_LIST, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/workflow`, optionally limited to one session.
    pub async fn recent_workflows(&self, query: &WorkflowRecentQuery) -> Result<Vec<WorkflowRun>> {
        let limit = query.limit.map(|limit| limit.to_string());
        let encoded = build_query([
            parameter("sessionID", query.session_id.as_deref()),
            parameter("limit", limit.as_deref()),
        ]);
        self.get::<DataEnvelope<Vec<WorkflowRun>>>(&WORKFLOW_RECENT, WORKFLOW_RECENT.path, encoded)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/workflow/definition`.
    pub async fn workflow_definitions(&self, session_id: &str) -> Result<Vec<WorkflowDefinition>> {
        let path = render_path(WORKFLOW_DEFINITIONS.path, &[session_id]);
        self.get::<DataEnvelope<Vec<WorkflowDefinition>>>(&WORKFLOW_DEFINITIONS, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/workflow/definition/:workflow/source`: the
    /// script the server would run for a named workflow, read by the server.
    pub async fn workflow_script(
        &self,
        session_id: &str,
        workflow: &str,
    ) -> Result<WorkflowScript> {
        let path = render_path(WORKFLOW_SOURCE.path, &[session_id, workflow]);
        self.get(&WORKFLOW_SOURCE, &path, None).await
    }

    /// `POST /api/session/:sessionID/workflow`.
    pub async fn start_workflow(
        &self,
        session_id: &str,
        request: &WorkflowStartRequest,
    ) -> Result<WorkflowRun> {
        let path = render_path(WORKFLOW_START.path, &[session_id]);
        self.post(&WORKFLOW_START, &path, request).await
    }

    /// `POST /api/workflow/:runID/save`.
    pub async fn save_workflow(
        &self,
        run_id: &str,
        request: &WorkflowSaveRequest,
    ) -> Result<WorkflowDefinition> {
        let path = render_path(WORKFLOW_SAVE.path, &[run_id]);
        self.post(&WORKFLOW_SAVE, &path, request).await
    }

    /// `GET /api/workflow/:runID`.
    pub async fn workflow(&self, run_id: &str) -> Result<WorkflowDetail> {
        let path = render_path(WORKFLOW_GET.path, &[run_id]);
        self.get(&WORKFLOW_GET, &path, None).await
    }

    /// `POST /api/workflow/:runID/pause`.
    pub async fn pause_workflow(&self, run_id: &str) -> Result<WorkflowRun> {
        let path = render_path(WORKFLOW_PAUSE.path, &[run_id]);
        self.post_no_body(&WORKFLOW_PAUSE, &path).await
    }

    /// `POST /api/workflow/:runID/resume`.
    pub async fn resume_workflow(&self, run_id: &str) -> Result<WorkflowRun> {
        let path = render_path(WORKFLOW_RESUME.path, &[run_id]);
        self.post_no_body(&WORKFLOW_RESUME, &path).await
    }

    /// `POST /api/workflow/:runID/retry`.
    pub async fn retry_workflow(&self, run_id: &str) -> Result<WorkflowRun> {
        let path = render_path(WORKFLOW_RETRY.path, &[run_id]);
        self.post_no_body(&WORKFLOW_RETRY, &path).await
    }

    /// `POST /api/workflow/:runID/cancel`.
    pub async fn cancel_workflow(&self, run_id: &str) -> Result<WorkflowRun> {
        let path = render_path(WORKFLOW_CANCEL.path, &[run_id]);
        self.post_no_body(&WORKFLOW_CANCEL, &path).await
    }

    /// `POST /api/workflow/:runID/step/:stepID/skip`: stop one agent; its
    /// `agent()` call resolves to null.
    pub async fn skip_workflow_step(&self, run_id: &str, step_id: &str) -> Result<WorkflowStep> {
        let path = render_path(WORKFLOW_SKIP.path, &[run_id, step_id]);
        self.post_no_body(&WORKFLOW_SKIP, &path).await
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
        let encoded = build_query([
            location_query(location),
            parameter("query", Some(query)),
            parameter("limit", Some(&limit)),
        ]);
        self.get(&FS_FIND, FS_FIND.path, encoded).await
    }

    /// `GET /api/vcs/status`.
    pub async fn vcs_status(&self, location: Option<&LocationQuery>) -> Result<Vec<VcsFileStatus>> {
        self.get::<LocationList<VcsFileStatus>>(
            &VCS_STATUS,
            VCS_STATUS.path,
            location_query(location),
        )
        .await
        .map(|list| list.data)
    }

    /// `PATCH /api/session/:sessionID`: set the title, the metadata, or both.
    /// An empty title asks the server to generate one.
    pub async fn update_session(&self, session_id: &str, update: &SessionUpdate) -> Result<()> {
        let path = render_path(SESSION_UPDATE.path, &[session_id]);
        let response = self
            .send(&SESSION_UPDATE, &path, None, Some(update))
            .await?;
        decode_empty(response).await
    }

    /// `POST /api/session/:sessionID/move`: move the session to `directory`,
    /// which the server resolves against the session's directory.
    pub async fn move_session(&self, session_id: &str, directory: &str) -> Result<()> {
        let path = render_path(SESSION_MOVE.path, &[session_id]);
        self.post_empty(&SESSION_MOVE, &path, &MoveBody { directory })
            .await
    }

    /// `POST /api/session/:sessionID/synthetic`: admit a synthetic message.
    pub async fn synthetic(&self, session_id: &str, request: &SyntheticRequest) -> Result<()> {
        let path = render_path(SESSION_SYNTHETIC.path, &[session_id]);
        self.post::<SyntheticRequest, Value>(&SESSION_SYNTHETIC, &path, request)
            .await
            .map(|_| ())
    }

    /// `POST /api/session/:sessionID/fork`: copy the whole history into a new
    /// session.
    pub async fn fork_session(&self, session_id: &str) -> Result<SessionInfo> {
        let path = render_path(SESSION_FORK.path, &[session_id]);
        self.post::<Value, DataEnvelope<SessionInfo>>(&SESSION_FORK, &path, &serde_json::json!({}))
            .await
            .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/compact`.
    pub async fn compact(&self, session_id: &str) -> Result<()> {
        let path = render_path(SESSION_COMPACT.path, &[session_id]);
        self.post::<Value, Value>(&SESSION_COMPACT, &path, &serde_json::json!({}))
            .await
            .map(|_| ())
    }

    /// `POST /api/session/:sessionID/generate`: answer from the session's
    /// context without adding to it.
    pub async fn generate(&self, session_id: &str, prompt: &str) -> Result<GenerateAnswer> {
        let path = render_path(SESSION_GENERATE.path, &[session_id]);
        self.post::<GenerateBody<'_>, DataEnvelope<GenerateAnswer>>(
            &SESSION_GENERATE,
            &path,
            &GenerateBody { prompt },
        )
        .await
        .map(|envelope| envelope.data)
    }

    /// `POST /api/session/:sessionID/retry`.
    pub async fn retry(&self, session_id: &str) -> Result<RetryResponse> {
        let path = render_path(SESSION_RETRY.path, &[session_id]);
        self.post_no_body(&SESSION_RETRY, &path).await
    }

    /// `POST /api/session/:sessionID/revert/stage`.
    pub async fn revert_stage(&self, session_id: &str, message_id: &str) -> Result<()> {
        let path = render_path(SESSION_REVERT_STAGE.path, &[session_id]);
        self.post::<RevertBody<'_>, Value>(&SESSION_REVERT_STAGE, &path, &RevertBody { message_id })
            .await
            .map(|_| ())
    }

    /// `DELETE /api/session/:sessionID/revert`.
    pub async fn revert_clear(&self, session_id: &str) -> Result<()> {
        let path = render_path(SESSION_REVERT_CLEAR.path, &[session_id]);
        self.delete_empty(&SESSION_REVERT_CLEAR, &path).await
    }

    /// `DELETE /api/session/:sessionID/inbox/:inboxID`.
    pub async fn cancel_inbox(&self, session_id: &str, inbox_id: &str) -> Result<()> {
        let path = render_path(SESSION_INBOX_CANCEL.path, &[session_id, inbox_id]);
        self.delete_empty(&SESSION_INBOX_CANCEL, &path).await
    }

    /// `POST /api/experimental/session/:sessionID/wait`: return once the
    /// session is idle.
    pub async fn wait_idle(&self, session_id: &str) -> Result<()> {
        let path = render_path(SESSION_WAIT.path, &[session_id]);
        self.post_no_body_empty(&SESSION_WAIT, &path).await
    }

    /// `GET /api/experimental/session/:sessionID/export`.
    pub async fn export_session(&self, session_id: &str) -> Result<SessionExport> {
        let path = render_path(SESSION_EXPORT.path, &[session_id]);
        self.get::<DataEnvelope<SessionExport>>(&SESSION_EXPORT, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/skill`.
    pub async fn skills(&self, location: Option<&LocationQuery>) -> Result<Vec<SkillInfo>> {
        self.get::<LocationList<SkillInfo>>(&SKILL_LIST, SKILL_LIST.path, location_query(location))
            .await
            .map(|list| list.data)
    }

    /// `GET /api/skill/settings`.
    pub async fn skill_settings(&self) -> Result<SkillSettings> {
        self.get::<DataEnvelope<SkillSettings>>(&SKILL_SETTINGS_GET, SKILL_SETTINGS_GET.path, None)
            .await
            .map(|e| e.data)
    }

    /// `POST /api/skill/settings`: written to `~/.plasma/config.toml` and
    /// applied at once.
    pub async fn set_skill_settings(&self, patch: &SkillSettingsPatch) -> Result<SkillSettings> {
        let response = self
            .send(
                &SKILL_SETTINGS_SET,
                SKILL_SETTINGS_SET.path,
                None,
                Some(patch),
            )
            .await?;
        decode_json::<DataEnvelope<SkillSettings>>(response)
            .await
            .map(|e| e.data)
    }

    /// `POST /api/compaction/settings`: `[compaction] at` is written to
    /// `~/.plasma/config.toml` and applies from the next step.
    pub async fn set_compaction_at(&self, at: u8) -> Result<CompactionSettings> {
        let response = self
            .send(
                &COMPACTION_SETTINGS_SET,
                COMPACTION_SETTINGS_SET.path,
                None,
                Some(&serde_json::json!({ "at": at })),
            )
            .await?;
        decode_json::<DataEnvelope<CompactionSettings>>(response)
            .await
            .map(|e| e.data)
    }

    /// `GET /api/mcp`.
    pub async fn mcp_servers(&self, location: Option<&LocationQuery>) -> Result<Vec<McpServer>> {
        self.get::<LocationList<McpServer>>(&MCP_LIST, MCP_LIST.path, location_query(location))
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
        let path = render_path(spec.path, &[server]);
        let response = self
            .send::<Value>(spec, &path, location_query(location), None)
            .await?;
        decode_empty(response).await
    }

    /// `GET /api/integration`.
    pub async fn integrations(
        &self,
        location: Option<&LocationQuery>,
    ) -> Result<Vec<IntegrationInfo>> {
        self.get::<LocationList<IntegrationInfo>>(
            &INTEGRATION_LIST,
            INTEGRATION_LIST.path,
            location_query(location),
        )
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
        let path = render_path(INTEGRATION_KEY.path, &[integration]);
        let response = self
            .send(
                &INTEGRATION_KEY,
                &path,
                location_query(location),
                Some(&KeyBody { key }),
            )
            .await?;
        decode_empty(response).await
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
        let path = render_path(INTEGRATION_CUSTOM.path, &[integration]);
        let response = self
            .send(
                &INTEGRATION_CUSTOM,
                &path,
                location_query(location),
                Some(&CustomBody { base_url, key }),
            )
            .await?;
        decode_empty(response).await
    }

    /// `POST /api/integration/:integrationID/connect/oauth`.
    pub async fn connect_oauth(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        method: &str,
    ) -> Result<OAuthAttempt> {
        let path = render_path(INTEGRATION_OAUTH.path, &[integration]);
        let response = self
            .send(
                &INTEGRATION_OAUTH,
                &path,
                location_query(location),
                Some(&MethodBody { method_id: method }),
            )
            .await?;
        decode_json::<DataEnvelope<OAuthAttempt>>(response)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/integration/:integrationID/connect/oauth/:attemptID`.
    pub async fn oauth_status(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
    ) -> Result<AttemptStatus> {
        let path = render_path(INTEGRATION_OAUTH_STATUS.path, &[integration, attempt]);
        self.get::<DataEnvelope<AttemptStatus>>(
            &INTEGRATION_OAUTH_STATUS,
            &path,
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
        let path = render_path(INTEGRATION_OAUTH_COMPLETE.path, &[integration, attempt]);
        let response = self
            .send(
                &INTEGRATION_OAUTH_COMPLETE,
                &path,
                location_query(location),
                Some(&CodeBody { code }),
            )
            .await?;
        decode_empty(response).await
    }

    /// `POST /api/integration/:integrationID/connect/command`.
    pub async fn connect_command(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        method: &str,
    ) -> Result<CommandAttempt> {
        let path = render_path(INTEGRATION_COMMAND.path, &[integration]);
        let response = self
            .send(
                &INTEGRATION_COMMAND,
                &path,
                location_query(location),
                Some(&MethodBody { method_id: method }),
            )
            .await?;
        decode_json::<DataEnvelope<CommandAttempt>>(response)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/integration/:integrationID/connect/command/:attemptID`.
    pub async fn command_status(
        &self,
        location: Option<&LocationQuery>,
        integration: &str,
        attempt: &str,
    ) -> Result<AttemptStatus> {
        let path = render_path(INTEGRATION_COMMAND_STATUS.path, &[integration, attempt]);
        self.get::<DataEnvelope<AttemptStatus>>(
            &INTEGRATION_COMMAND_STATUS,
            &path,
            location_query(location),
        )
        .await
        .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/context/breakdown`.
    pub async fn context_breakdown(&self, session_id: &str) -> Result<ContextBreakdown> {
        let path = render_path(SESSION_CONTEXT.path, &[session_id]);
        self.get::<DataEnvelope<ContextBreakdown>>(&SESSION_CONTEXT, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/tools`.
    pub async fn session_tools(&self, session_id: &str) -> Result<ToolsInfo> {
        let path = render_path(SESSION_TOOLS.path, &[session_id]);
        self.get::<DataEnvelope<ToolsInfo>>(&SESSION_TOOLS, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    /// `GET /api/session/:sessionID/diff`.
    pub async fn session_diff(&self, session_id: &str) -> Result<Vec<FileDiff>> {
        let path = render_path(SESSION_DIFF.path, &[session_id]);
        self.get::<DataEnvelope<Vec<FileDiff>>>(&SESSION_DIFF, &path, None)
            .await
            .map(|envelope| envelope.data)
    }

    async fn get<T: DeserializeOwned>(
        &self,
        spec: &OperationSpec,
        path: &str,
        query: Option<String>,
    ) -> Result<T> {
        let response = self.send::<Value>(spec, path, query, None).await?;
        decode_json(response).await
    }

    async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        spec: &OperationSpec,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let response = self.send(spec, path, None, Some(body)).await?;
        decode_json(response).await
    }

    async fn post_empty<B: Serialize>(
        &self,
        spec: &OperationSpec,
        path: &str,
        body: &B,
    ) -> Result<()> {
        let response = self.send(spec, path, None, Some(body)).await?;
        decode_empty(response).await
    }

    async fn post_no_body<T: DeserializeOwned>(
        &self,
        spec: &OperationSpec,
        path: &str,
    ) -> Result<T> {
        let response = self.send::<Value>(spec, path, None, None).await?;
        decode_json(response).await
    }

    async fn post_no_body_empty(&self, spec: &OperationSpec, path: &str) -> Result<()> {
        let response = self.send::<Value>(spec, path, None, None).await?;
        decode_empty(response).await
    }

    async fn delete_empty(&self, spec: &OperationSpec, path: &str) -> Result<()> {
        let response = self.send::<Value>(spec, path, None, None).await?;
        decode_empty(response).await
    }

    async fn send<B: Serialize>(
        &self,
        spec: &OperationSpec,
        path: &str,
        query: Option<String>,
        body: Option<&B>,
    ) -> Result<reqwest::Response> {
        self.send_within(spec, path, query, body, Some(self.timeout))
            .await
    }

    async fn send_within<B: Serialize>(
        &self,
        spec: &OperationSpec,
        path: &str,
        query: Option<String>,
        body: Option<&B>,
        timeout: Option<Duration>,
    ) -> Result<reqwest::Response> {
        let endpoint = self.endpoint();
        let result = self
            .send_to(&endpoint, spec, path, query.clone(), body, timeout)
            .await;
        let Err(Error::Retryable(_) | Error::Unauthorized(_)) = &result else {
            return result;
        };
        let Some(moved) = self.moved(&endpoint) else {
            return result;
        };
        self.send_to(&moved, spec, path, query, body, timeout).await
    }

    /// The registered endpoint when it differs from `current`, stored for
    /// every later request.
    fn moved(&self, current: &Endpoint) -> Option<Endpoint> {
        let (path, allow_plaintext) = self.registration.as_ref()?;
        let next = Registration::read(path)
            .ok()?
            .endpoint(*allow_plaintext)
            .ok()?;
        if next.url == current.url && next.password == current.password {
            return None;
        }
        match self.endpoint.write() {
            Ok(mut endpoint) => *endpoint = next.clone(),
            Err(poisoned) => *poisoned.into_inner() = next.clone(),
        }
        Some(next)
    }

    async fn send_to<B: Serialize>(
        &self,
        endpoint: &Endpoint,
        spec: &OperationSpec,
        path: &str,
        query: Option<String>,
        body: Option<&B>,
        timeout: Option<Duration>,
    ) -> Result<reqwest::Response> {
        let mut url = join(endpoint.url(), path)?;
        if query.is_some() {
            url.set_query(query.as_deref());
        }
        let mut request = match spec.method {
            Method::Get => self.http.get(url),
            Method::Post => self.http.post(url),
            Method::Patch => self.http.patch(url),
            Method::Delete => self.http.delete(url),
        };
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        if let Some(authorization) = endpoint.authorization() {
            request = request.header(AUTHORIZATION, authorization);
        }
        if let Some(body) = body {
            request = request.header(CONTENT_TYPE, "application/json").json(body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| Error::Retryable(format!("{}: {}", spec.id, unreachable(&error))))?;
        let status = response.status().as_u16();
        if status == spec.success {
            return Ok(response);
        }
        Err(response_error(response).await)
    }
}

/// Why a request got no response, without the URL and its credentials.
fn unreachable(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "the server did not answer in time"
    } else if error.is_connect() {
        "the server is not reachable"
    } else {
        "the connection to the server failed"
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

/// Optional filters for `workflow.recent`.
#[derive(Debug, Clone, Default)]
pub struct WorkflowRecentQuery {
    pub session_id: Option<String>,
    pub limit: Option<u32>,
}

/// The body of `workflow.start`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStartRequest {
    pub workflow: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// A JSON value takes precedence over `input`, even when explicitly null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The SHA-256 of the script the operator approved; the server refuses the
    /// start when the definition's file no longer has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// The body of `workflow.save`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSaveRequest {
    pub name: String,
    /// `project` or `global`; the personal scope is the global directory.
    pub scope: &'static str,
    /// Legacy option; the native server does not support overwriting.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub overwrite: bool,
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

fn location_query(location: Option<&LocationQuery>) -> Option<String> {
    location.and_then(LocationQuery::encode)
}

/// One HTTP client with the rustls provider installed exactly once.
///
/// Environment proxies are never used. The server is local or explicitly
/// configured, and plaintext is allowed only because a loopback hop never
/// leaves the machine: an `HTTP_PROXY` would carry the Basic credential to the
/// proxy in the clear.
pub(crate) fn http_client() -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .no_proxy()
        .user_agent(concat!("plasma-protocol/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| Error::Retryable(format!("could not build the HTTP client: {error}")))
}

async fn decode_json<T: DeserializeOwned>(response: reqwest::Response) -> Result<T> {
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    if !is_json(&content_type) {
        return Err(Error::Malformed(format!(
            "expected a JSON response, received {content_type:?}"
        )));
    }
    let text = response
        .text()
        .await
        .map_err(|error| Error::Retryable(format!("could not read the response body: {error}")))?;
    serde_json::from_str(&text)
        .map_err(|error| Error::Malformed(format!("invalid JSON body: {error}")))
}

async fn decode_empty(response: reqwest::Response) -> Result<()> {
    let _ = response.bytes().await;
    Ok(())
}

/// Map a non-success response to a typed error.
pub(crate) async fn response_error(response: reqwest::Response) -> Error {
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    let message = error_message(&body).unwrap_or_else(|| format!("HTTP {status}"));
    match status {
        401 => Error::Unauthorized(message),
        404 => Error::NotFound(message),
        409 => Error::Conflict(message),
        500..=599 => Error::Retryable(message),
        status => Error::Rejected { status, message },
    }
}

fn error_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    value
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .get("data")
                .and_then(|data| data.get("message"))
                .and_then(Value::as_str)
        })
        .map(ToString::to_string)
}

pub(crate) fn is_json(content_type: &str) -> bool {
    let media = content_type.split(';').next().unwrap_or_default().trim();
    media.eq_ignore_ascii_case("application/json") || media.to_ascii_lowercase().ends_with("+json")
}

pub(crate) fn is_event_stream(content_type: &str) -> bool {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
}
