//! Serde types for the protocol surfaces the TUI reads.
//!
//! Only the fields the client uses are modelled. Unknown fields are ignored by
//! serde, so a server that adds a field does not break the client; a required
//! field the client depends on disappearing is caught by the contract test.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// `GET /api/info`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub version: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub urls: Vec<String>,
    pub paths: ServerPaths,
}

/// Server-local paths published for diagnostics.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPaths {
    pub tmp: String,
}

/// `GET /api/location`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationInfo {
    pub directory: String,
    pub project: ProjectInfo,
}

/// The canonical project behind a location.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub id: String,
    pub directory: String,
    pub canonical: String,
}

/// A `public` location reference embedded in responses and messages.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocationRef {
    pub directory: String,
}

/// One entry of `GET /api/config`.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ConfigEntry {
    /// A parsed configuration document.
    Document {
        #[serde(default)]
        path: Option<String>,
        info: ConfigInfo,
    },
    /// A directory that contributes configuration.
    Directory { path: String },
}

/// The configuration fields the TUI consumes.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConfigInfo {
    #[serde(default)]
    pub model: Option<ModelSelector>,
    #[serde(default)]
    pub model_tiers: Option<BTreeMap<String, ModelSelector>>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub permissions: Option<Vec<PermissionRule>>,
    #[serde(default)]
    pub snapshots: Option<bool>,
    #[serde(default)]
    pub compaction: Option<CompactionInfo>,
}

/// The context the server keeps free before a step compacts: a token count,
/// or a percentage of the model's window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct CompactionInfo {
    #[serde(default)]
    pub buffer: Option<u64>,
    #[serde(default)]
    pub buffer_percent: Option<u8>,
    /// `[compaction] at`: the percentage of the window filled when a step compacts.
    #[serde(default)]
    pub at: Option<u8>,
}

/// `Compaction.Settings`: the trigger as the server runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct CompactionSettings {
    pub at: u8,
}

/// A model selection in either `provider/model` or structured form.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ModelSelector {
    /// `provider/model` or `provider/model#variant`.
    Slug(String),
    /// Explicit parts.
    Explicit {
        #[serde(rename = "providerID")]
        provider_id: String,
        model: String,
        #[serde(default)]
        variant: Option<String>,
    },
}

/// A model identity used by sessions, messages and configuration.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelRef {
    pub id: String,
    #[serde(rename = "providerID")]
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

/// The daemon's shared model selection, in durable write order.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct ModelSelection {
    pub revision: i64,
    pub model: Option<ModelRef>,
}

/// Omitted model and effort fields are unchanged. With no session, only the
/// choices for new sessions are updated.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelSelectionUpdate {
    #[serde(rename = "sessionID", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// Token accounting for one message or session.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    #[serde(default)]
    pub input: f64,
    #[serde(default)]
    pub output: f64,
    #[serde(default)]
    pub reasoning: f64,
    pub cache: TokenCache,
}

/// Cache read/write token counts.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TokenCache {
    #[serde(default)]
    pub read: f64,
    #[serde(default)]
    pub write: f64,
}

/// Money in US dollars.
pub type Cost = f64;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPage {
    #[serde(default)]
    pub data: Vec<SessionInfo>,
    pub cursor: Cursor,
}

/// Opaque pagination cursors.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
}

/// `Session.Info`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    #[serde(rename = "parentID", default)]
    pub parent_id: Option<String>,
    #[serde(rename = "resumedParentID", default)]
    pub resumed_parent_id: Option<String>,
    #[serde(rename = "projectID")]
    pub project_id: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub model: Option<ModelRef>,
    pub cost: Cost,
    pub tokens: TokenUsage,
    #[serde(default)]
    pub outcome: Option<SessionOutcome>,
    pub time: SessionTime,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub subpath: Option<String>,
    #[serde(default)]
    pub metadata: Option<Value>,
    #[serde(default)]
    pub permissions: Option<Vec<PermissionRule>>,
    pub location: LocationRef,
    /// The session's directory no longer exists.
    #[serde(default)]
    pub missing: bool,
}

/// How a session finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionOutcome {
    Succeeded,
    Failed,
    Interrupted,
}

/// Session timestamps in milliseconds since the epoch.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub updated: f64,
    #[serde(default)]
    pub idle: Option<f64>,
    #[serde(default)]
    pub viewed: Option<f64>,
    #[serde(default)]
    pub archived: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    #[serde(default)]
    pub data: Vec<SessionMessage>,
    pub cursor: Cursor,
}

/// The discriminated `Session.Message.Info` union.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum SessionMessage {
    #[serde(rename = "user")]
    User(UserMessage),
    #[serde(rename = "assistant")]
    Assistant(AssistantMessage),
    #[serde(rename = "system")]
    System(SystemMessage),
    #[serde(rename = "synthetic")]
    Synthetic(SyntheticMessage),
    #[serde(rename = "skill")]
    Skill(SkillMessage),
    #[serde(rename = "shell")]
    Shell(ShellMessage),
    #[serde(rename = "model-switched")]
    ModelSwitched(ModelSwitchedMessage),
    #[serde(rename = "location-switched")]
    LocationSwitched(LocationSwitchedMessage),
    #[serde(rename = "compaction")]
    Compaction(CompactionMessage),
    #[serde(rename = "idle")]
    Idle(IdleMessage),
}

/// A prompt the operator sent.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserMessage {
    pub id: String,
    pub time: MessageTime,
    pub text: String,
    #[serde(default)]
    pub files: Vec<FileAttachment>,
    #[serde(default)]
    pub agents: Vec<AgentAttachment>,
    #[serde(default)]
    pub skills: Vec<SkillAttachment>,
}

/// An assistant turn, split into ordered parts.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessage {
    pub id: String,
    pub time: AssistantTime,
    pub model: ModelRef,
    #[serde(default)]
    pub content: Vec<AssistantPart>,
    #[serde(default)]
    pub finish: Option<FinishReason>,
    #[serde(default)]
    pub cost: Option<Cost>,
    #[serde(default)]
    pub tokens: Option<TokenUsage>,
    #[serde(default)]
    pub error: Option<StructuredError>,
    #[serde(default)]
    pub retry: Option<RetryInfo>,
}

/// One ordered assistant content part.
#[derive(Debug, Clone, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum AssistantPart {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
        #[serde(default)]
        ordinal: Option<u64>,
        #[serde(default)]
        time: Option<ReasoningTime>,
    },
    Tool {
        id: String,
        name: String,
        #[serde(default)]
        executed: Option<bool>,
        state: ToolState,
        time: MessageTime,
    },
}

/// A tool call's lifecycle state.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum ToolState {
    Streaming {
        input: String,
    },
    Running {
        input: Value,
        #[serde(default)]
        metadata: Option<Value>,
    },
    Completed {
        input: Value,
        #[serde(default)]
        content: Vec<ToolContent>,
        #[serde(default)]
        metadata: Option<Value>,
    },
    Error {
        input: Value,
        error: StructuredError,
        #[serde(default)]
        content: Vec<ToolContent>,
        #[serde(default)]
        metadata: Option<Value>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ToolContent {
    Text {
        text: String,
    },
    File {
        uri: String,
        mime: String,
        #[serde(default)]
        name: Option<String>,
    },
}

/// Why generation stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinishReason {
    Stop,
    Length,
    ToolCalls,
    ContentFilter,
    Error,
    Unknown,
}

/// A provider or tool failure attached to a message.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredError {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub status: Option<u16>,
}

/// Sanitized cause shared by failed steps and executions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FailureCause {
    #[serde(rename = "type")]
    pub kind: FailureKind,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Provider,
    Execution,
}

/// A scheduled retry for an assistant turn.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryInfo {
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub at: f64,
    pub error: StructuredError,
}

/// A durable system notice.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMessage {
    pub id: String,
    pub time: MessageTime,
    pub text: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// A client-supplied synthetic message.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyntheticMessage {
    pub id: String,
    pub time: MessageTime,
    pub text: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub metadata: Option<Value>,
}

/// A skill invocation record.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillMessage {
    pub id: String,
    pub time: MessageTime,
    pub skill: String,
    pub name: String,
    pub text: String,
}

/// A shell command message and its captured output.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMessage {
    pub id: String,
    pub time: ShellTime,
    #[serde(rename = "shellID")]
    pub shell_id: String,
    pub command: String,
    pub status: ShellStatus,
    #[serde(default)]
    pub exit: Option<ShellExit>,
    #[serde(default)]
    pub output: Option<ShellOutput>,
}

/// A process exit code, or the non-finite marker strings the wire allows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ShellExit {
    Finite(f64),
    Unbounded(String),
}

/// Shell command state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellStatus {
    Running,
    Exited,
    Timeout,
    Killed,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellOutput {
    pub output: String,
    #[serde(default)]
    pub cursor: u64,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub truncated: bool,
}

/// A selected-model record.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSwitchedMessage {
    pub id: String,
    pub time: MessageTime,
    pub model: ModelRef,
    #[serde(default)]
    pub previous: Option<ModelRef>,
}

/// A location switch record.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationSwitchedMessage {
    pub id: String,
    pub time: MessageTime,
    #[serde(rename = "projectID")]
    pub project_id: String,
    #[serde(default)]
    pub subpath: Option<String>,
    pub location: LocationRef,
}

/// A compaction record; fields depend on `status`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionMessage {
    pub id: String,
    pub time: MessageTime,
    pub status: CompactionState,
    pub reason: CompactionReason,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub recent: Option<String>,
    #[serde(default)]
    pub model: Option<ModelRef>,
    #[serde(default)]
    pub cost: Option<Cost>,
    #[serde(default)]
    pub tokens: Option<TokenUsage>,
    #[serde(default)]
    pub error: Option<StructuredError>,
}

/// Compaction progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompactionState {
    Running,
    Completed,
    Failed,
}

/// Why compaction ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompactionReason {
    Auto,
    Manual,
}

/// The session went idle.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleMessage {
    pub id: String,
    pub time: MessageTime,
    pub outcome: SessionOutcome,
}

/// Timestamps shared by message records.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub completed: Option<f64>,
}

/// Assistant timestamps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub streamed: Option<f64>,
    #[serde(default)]
    pub completed: Option<f64>,
}

/// Reasoning timestamps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub completed: Option<f64>,
}

/// Shell timestamps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub completed: Option<f64>,
}

/// A file attached to a prompt message.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAttachment {
    pub data: String,
    pub mime: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// An agent mention attached to a prompt message.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAttachment {
    pub name: String,
}

/// A skill attached to a prompt message.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillAttachment {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub id: String,
    #[serde(rename = "sessionID")]
    pub session_id: String,
    pub action: String,
    #[serde(default)]
    pub resources: Vec<String>,
    #[serde(default)]
    pub save: Vec<String>,
    #[serde(default)]
    pub metadata: Option<Value>,
    #[serde(default)]
    pub message: Option<String>,
}

/// The operator's answer to a permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionReply {
    Once,
    Always,
    Reject,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRule {
    pub action: String,
    pub resource: String,
    pub effect: PermissionEffect,
}

/// What a permission rule does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionEffect {
    Allow,
    Deny,
    Ask,
}

/// A pending form question.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormInfo {
    pub id: String,
    #[serde(rename = "sessionID")]
    pub session_id: String,
    pub title: String,
    #[serde(default)]
    pub metadata: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    pub fields: Vec<FormField>,
}

/// One form field, discriminated by `type`.
#[derive(Debug, Clone, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum FormField {
    String {
        key: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        required: Option<bool>,
        #[serde(default)]
        hidden: Option<bool>,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        min_length: Option<u64>,
        #[serde(default)]
        max_length: Option<u64>,
        #[serde(default)]
        pattern: Option<String>,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        default: Option<String>,
        #[serde(default)]
        options: Vec<FormOption>,
        #[serde(default)]
        custom: Option<bool>,
    },
    Number {
        key: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        required: Option<bool>,
        #[serde(default)]
        hidden: Option<bool>,
        #[serde(default)]
        minimum: Option<FormNumber>,
        #[serde(default)]
        maximum: Option<FormNumber>,
        #[serde(default)]
        default: Option<FormNumber>,
    },
    Integer {
        key: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        required: Option<bool>,
        #[serde(default)]
        hidden: Option<bool>,
        #[serde(default)]
        minimum: Option<FormNumber>,
        #[serde(default)]
        maximum: Option<FormNumber>,
        #[serde(default)]
        default: Option<FormNumber>,
    },
    Boolean {
        key: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        required: Option<bool>,
        #[serde(default)]
        hidden: Option<bool>,
        #[serde(default)]
        default: Option<bool>,
    },
    Multiselect {
        key: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        required: Option<bool>,
        #[serde(default)]
        hidden: Option<bool>,
        options: Vec<FormOption>,
        #[serde(default)]
        min_items: Option<u64>,
        #[serde(default)]
        max_items: Option<u64>,
        #[serde(default)]
        custom: Option<bool>,
        #[serde(default)]
        default: Vec<String>,
    },
    External {
        key: String,
        url: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
    },
}

impl FormField {
    /// The field's answer key.
    pub fn key(&self) -> &str {
        match self {
            FormField::String { key, .. }
            | FormField::Number { key, .. }
            | FormField::Integer { key, .. }
            | FormField::Boolean { key, .. }
            | FormField::Multiselect { key, .. }
            | FormField::External { key, .. } => key,
        }
    }
}

/// One selectable option.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormOption {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// A numeric bound. The wire uses a JSON number or the string `Infinity`/`NaN`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FormNumber {
    Finite(f64),
    Unbounded(String),
}

/// A form field answer.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FormValue {
    String(String),
    Number(f64),
    Boolean(bool),
    Strings(Vec<String>),
}

/// Answers keyed by field key.
pub type FormAnswer = BTreeMap<String, FormValue>;

/// A form's lifecycle state.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum FormState {
    Pending,
    Answered { answer: FormAnswer },
    Cancelled,
}

/// A slash command exposed by the server.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The argument hint completion shows.
    #[serde(default)]
    pub args: Option<String>,
}

/// A project reference the `@` popup can insert.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceInfo {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub hidden: Option<bool>,
}

/// One model the picker can offer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    #[serde(rename = "modelID")]
    pub model_id: String,
    #[serde(rename = "providerID")]
    pub provider_id: String,
    #[serde(default)]
    pub canonical: Option<String>,
    #[serde(default)]
    pub family: Option<String>,
    pub name: String,
    pub capabilities: ModelCapabilities,
    #[serde(default)]
    pub variants: Vec<ModelVariant>,
    pub time: ModelTime,
    #[serde(default)]
    pub cost: Vec<ModelCost>,
    pub status: ModelStatus,
    #[serde(default)]
    pub enabled: bool,
    pub limit: ModelLimit,
}

/// What a model can do.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCapabilities {
    #[serde(default)]
    pub tools: bool,
    #[serde(default)]
    pub input: Vec<String>,
    #[serde(default)]
    pub output: Vec<String>,
}

/// A model variant the picker can select.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelVariant {
    pub id: String,
    /// The effort the model uses when none is sent.
    #[serde(default)]
    pub default: bool,
}

/// Release timestamp.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTime {
    #[serde(default)]
    pub released: f64,
}

/// Pricing for one context tier.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCost {
    #[serde(default)]
    pub input: f64,
    #[serde(default)]
    pub output: f64,
    pub cache: ModelCacheCost,
}

/// Cache pricing.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCacheCost {
    #[serde(default)]
    pub read: f64,
    #[serde(default)]
    pub write: f64,
}

/// Model lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelStatus {
    Alpha,
    Beta,
    Deprecated,
    Active,
}

/// Token limits.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLimit {
    #[serde(default)]
    pub context: u64,
    #[serde(default)]
    pub input: Option<u64>,
    #[serde(default)]
    pub output: u64,
}

/// An agent the picker can offer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub model: Option<ModelRef>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub steps: Option<u32>,
    #[serde(default)]
    pub timeout: Option<u64>,
    #[serde(default)]
    pub permissions: Vec<PermissionRule>,
}

/// What a task's child session has spent so far.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskUsage {
    #[serde(default)]
    pub cost: f64,
    pub tokens: TokenUsage,
    #[serde(default)]
    pub last_step_tokens: Option<TokenUsage>,
    /// Child session event position of the latest finished assistant step.
    #[serde(default)]
    pub last_step_seq: Option<u64>,
}

/// A task spawned by a session.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "parentID")]
    pub parent_id: String,
    #[serde(rename = "sessionID", default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    pub status: TaskStatus,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub background: bool,
    /// `agent`, `shell` or `resumed`; absent from older servers.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(rename = "callID", default)]
    pub call_id: Option<String>,
    #[serde(default)]
    pub isolation: Option<TaskIsolation>,
    #[serde(default)]
    pub worktree: Option<TaskWorktree>,
    #[serde(default)]
    pub workflow: Option<TaskWorkflowRef>,
    #[serde(rename = "teamID", default)]
    pub team_id: Option<String>,
    /// Child session spend, joined at read time. Absent until the session
    /// records usage.
    #[serde(default)]
    pub usage: Option<TaskUsage>,
    /// The workflow step's attempt for a workflow task, or the runtime attempt
    /// count otherwise.
    #[serde(default)]
    pub attempt: Option<u32>,
    /// Runtime only: no observed progress for the stall window.
    #[serde(default)]
    pub stalled: Option<bool>,
    /// Runtime only: the current attempt replaced one that stalled.
    #[serde(default)]
    pub stall_restarted: Option<bool>,
    /// Runtime only: when a provider asked the task to wait.
    #[serde(default)]
    pub waiting_until: Option<f64>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    pub time: TaskTime,
}

/// Task lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Blocked,
    Ready,
    Running,
    Waiting,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskIsolation {
    Worktree,
}

/// The worktree a task was isolated in.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskWorktree {
    pub directory: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub kept: Option<bool>,
}

/// The workflow step a task belongs to.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskWorkflowRef {
    #[serde(rename = "runID")]
    pub run_id: String,
    #[serde(rename = "stepID")]
    pub step_id: String,
}

/// Task timestamps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub updated: f64,
    #[serde(default)]
    pub started: Option<f64>,
    #[serde(default)]
    pub completed: Option<f64>,
}

/// Run-level rollup used by the large-run warning.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowProjectionInfo {
    #[serde(default)]
    pub agents: u32,
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub projected_tokens: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRun {
    pub id: String,
    #[serde(rename = "sessionID")]
    pub session_id: String,
    pub workflow: String,
    pub source: WorkflowSource,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub input: Option<String>,
    pub status: WorkflowStatus,
    #[serde(default)]
    pub current_step: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
    /// The nearest provider resume time any held task reported.
    #[serde(default)]
    pub waiting_until: Option<f64>,
    #[serde(default)]
    pub projection: Option<WorkflowProjectionInfo>,
    /// `meta.description` of the run's script.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub args: Option<Value>,
    pub time: WorkflowTime,
}

/// Where a run's definition came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowSource {
    Builtin,
    Project,
    Global,
    Dynamic,
}

/// Run lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStatus {
    Queued,
    Running,
    Waiting,
    Paused,
    Failed,
    Completed,
    Cancelled,
}

/// Run timestamps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub updated: f64,
    #[serde(default)]
    pub completed: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStep {
    #[serde(rename = "runID")]
    pub run_id: String,
    pub id: String,
    #[serde(rename = "parentID", default)]
    pub parent_id: Option<String>,
    pub kind: WorkflowStepKind,
    pub title: String,
    pub state: WorkflowStepState,
    #[serde(default)]
    pub attempt: f64,
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(rename = "taskID", default)]
    pub task_id: Option<String>,
    /// 1-based `agent()` call order within the run.
    #[serde(default)]
    pub index: Option<u32>,
    /// The phase title the agent was grouped under.
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    /// Resolved `providerID/modelID` the agent runs on.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub isolation: Option<TaskIsolation>,
    #[serde(default)]
    pub tool_calls: Option<u32>,
    #[serde(default)]
    pub last_progress_at: Option<f64>,
    /// Served from the resume journal.
    #[serde(default)]
    pub cached: Option<bool>,
    #[serde(default)]
    pub attempt_reason: Option<AttemptReason>,
    /// The user skipped the agent.
    #[serde(default)]
    pub skipped: Option<bool>,
    pub time: TaskTime,
}

/// Why a step is on a later attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttemptReason {
    Stalled,
    UserRetry,
    Throttled,
}

/// The kind of work a step performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStepKind {
    Task,
    Shell,
    Verify,
    Approve,
    Phase,
    Log,
    Criterion,
    Message,
    Step,
}

/// A step's lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStepState {
    Pending,
    Running,
    Waiting,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

/// A run plus its ordered steps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDetail {
    pub run: WorkflowRun,
    #[serde(default)]
    pub steps: Vec<WorkflowStep>,
}

/// One phase a definition declares up front.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPhase {
    pub title: String,
    #[serde(default)]
    pub detail: Option<String>,
}

/// A workflow the launcher can start by name.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinition {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub phases: Vec<WorkflowPhase>,
    pub source: WorkflowSource,
    #[serde(default)]
    pub path: Option<String>,
}

/// A named workflow's script as the server reads it, and its SHA-256.
#[derive(Debug, Clone, Deserialize)]
pub struct WorkflowScript {
    pub script: String,
    pub digest: String,
}

/// One changed file in the working tree.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsFileStatus {
    pub file: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    pub status: VcsFileState,
}

/// How a file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VcsFileState {
    Added,
    Deleted,
    Modified,
}

/// One configured ACLP server and what it did this session.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AclpInfo {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
    pub delivery: String,
    /// `enabled`, `disabled`, or `untrusted` for a project layer
    /// `plasma trust` has not listed.
    pub state: String,
    pub file: String,
    #[serde(default)]
    pub stats: Option<AclpStats>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AclpStats {
    #[serde(default)]
    pub allows: u64,
    #[serde(default)]
    pub denies: u64,
    #[serde(default)]
    pub contexts: u64,
    #[serde(default)]
    pub rewrites: u64,
    #[serde(default)]
    pub delivered: u64,
    #[serde(default)]
    pub failures: u64,
    #[serde(default)]
    pub timeouts: u64,
    pub last_ms: Option<u64>,
    pub last: Option<String>,
}

/// The result of `aclp.test`; an error string is a failed step.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AclpProbe {
    pub name: Option<String>,
    #[serde(default)]
    pub ms: u64,
    #[serde(default)]
    pub missing: Vec<String>,
    pub discovery: Option<String>,
    pub handshake: Option<String>,
}

/// An ACLP server to add. Empty `events` asks the server to read them from
/// its `/.well-known/aclp` discovery.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AclpDraft {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// `endurance` fills the url and token from this machine's Endurance login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub events: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline_ms: Option<u64>,
    /// An environment variable name, or `@file:PATH` for a token file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    pub global: bool,
}

/// One environment variable or header of a configured MCP server. `reference`
/// is its `${VAR}` or `${file:PATH}` value; a literal is never sent back.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpRef {
    pub name: String,
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
}

/// `mcp.server.get`: one server's configuration.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfig {
    pub name: String,
    pub file: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<McpRef>,
    #[serde(default)]
    pub headers: Vec<McpRef>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

/// An MCP server to write. A map value of `None` keeps the stored value.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpDraft {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    pub replace: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, Option<String>>,
    pub headers: BTreeMap<String, Option<String>>,
    pub tools: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
}

/// Where `mcp.server.set` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpSaved {
    pub name: String,
    pub file: String,
}

/// Where to log in, from `mcp.server.login`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpLogin {
    pub url: String,
}

/// One server another harness configures, from `mcp.import.list`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpCandidate {
    pub id: String,
    pub source: String,
    pub name: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub skip: bool,
}

/// The outcome of importing one candidate.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpImported {
    pub id: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// A generic `{ data }` envelope.
#[derive(Debug, Clone, Deserialize)]
pub struct DataEnvelope<T> {
    pub data: T,
}

/// One `FileSystem.Entry` from `fs.find`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileEntry {
    pub path: String,
    #[serde(rename = "type")]
    pub kind: FileEntryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileEntryKind {
    File,
    Directory,
}

/// The `vcs.get` response: `{ location, data }`.
#[derive(Debug, Clone, Deserialize)]
pub struct VcsResponse {
    pub data: VcsInfo,
}

/// The version control state of a location.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VcsInfo {
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub branch: VcsBranch,
}

/// The checked-out and default branches. A detached head has no `current`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VcsBranch {
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
}

/// A location-scoped list response: `{ location, data }`.
#[derive(Debug, Clone, Deserialize)]
pub struct LocationList<T> {
    pub location: LocationRef,
    pub data: Vec<T>,
}

/// The durable admission returned by `POST /api/session/:id/prompt`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxUser {
    pub id: String,
    #[serde(rename = "sessionID")]
    pub session_id: String,
    pub time: MessageTime,
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: InboxUserPayload,
    pub delivery: InboxDelivery,
}

/// The admitted prompt payload.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxUserPayload {
    pub text: String,
    #[serde(default)]
    pub files: Vec<FileAttachment>,
    #[serde(default)]
    pub agents: Vec<AgentAttachment>,
    #[serde(default)]
    pub skills: Vec<SkillAttachment>,
    #[serde(default)]
    pub metadata: Option<Value>,
}

/// How the admission will be delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InboxDelivery {
    Steer,
    Queue,
}

/// `POST /api/session/:id/interrupt`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptResponse {
    #[serde(default)]
    pub interrupted: bool,
}

/// One event from `GET /api/event`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    /// Absent on `server.connected`, which the server sends before any clock
    /// fact exists. Every other event carries it.
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub durable: Option<DurableEvent>,
    #[serde(default)]
    pub metadata: Option<Value>,
    #[serde(default)]
    pub location: Option<LocationRef>,
}

impl Event {
    /// Decode the event payload into a typed event from the core crate.
    pub fn decode_data<T: serde::de::DeserializeOwned>(&self) -> crate::Result<T> {
        T::deserialize(&self.data)
            .map_err(|error| crate::Error::Malformed(format!("event {} payload: {error}", self.id)))
    }
}

/// The position of a durable event in its aggregate log.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DurableEvent {
    #[serde(rename = "aggregateID")]
    pub aggregate_id: String,
    pub seq: u64,
    pub version: u32,
}

/// One `Skill.ListEntry` from `skill.list`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// `bundled`, `user`, `project` or `plugin`.
    #[serde(default)]
    pub scope: Option<String>,
    pub path: String,
    /// The argument hint.
    #[serde(default)]
    pub args: Option<String>,
    /// The plugin a skill belongs to.
    #[serde(default)]
    pub plugin: Option<String>,
    /// Whether the model may load it.
    #[serde(default)]
    pub autoinvoke: bool,
    /// False for a skill only the model may load: `/name` does not run it.
    #[serde(default = "yes")]
    pub user_invocable: bool,
}

fn yes() -> bool {
    true
}

/// `Skill.Settings`: `[skills]` as the server runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct SkillSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub model: bool,
}

/// What `skill.settings.set` changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SkillSettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<bool>,
}

/// One `Mcp.Server` from `mcp.list`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServer {
    pub name: String,
    pub status: McpStatus,
    #[serde(default)]
    pub scope: Option<String>,
    /// Where it runs: `stdio <command>` or the URL's host.
    #[serde(default)]
    pub transport: Option<String>,
    #[serde(default)]
    pub tools: Option<u64>,
    /// What its tools add to every request, in tokens.
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub tool_names: Vec<String>,
}

/// The connection state of one MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpStatus {
    /// `connected`, `pending`, `disabled`, `failed` or `needs_auth`.
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// One `Integration.Info` from `integration.list`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntegrationInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub methods: Vec<IntegrationMethod>,
    #[serde(default)]
    pub connections: Vec<Value>,
}

/// One way to connect an integration. Only the kind, id and label are read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IntegrationMethod {
    /// `oauth`, `command`, `key` or `env`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The method ID an OAuth or command connect names; key and env have none.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

/// A started OAuth connect: open `url`, and for `code` mode paste the code
/// the provider shows into the complete step.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct OAuthAttempt {
    #[serde(rename = "attemptID")]
    pub attempt_id: String,
    pub url: String,
    pub instructions: String,
    /// `auto` completes by itself; `code` waits for a pasted code.
    pub mode: String,
    pub time: AttemptTime,
}

/// When a connect attempt started and when the server stops accepting it, in
/// epoch milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct AttemptTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub expires: f64,
}

/// A started command connect.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CommandAttempt {
    #[serde(rename = "attemptID")]
    pub attempt_id: String,
}

/// The state of an OAuth or command connect attempt.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AttemptStatus {
    /// `pending`, `complete` or `failed`.
    pub status: String,
    #[serde(default)]
    pub message: Option<String>,
}

/// `SessionContextBreakdown.Info`: what the next request carries.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ContextBreakdown {
    pub limit: ContextLimit,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub estimated: bool,
    #[serde(default)]
    pub categories: Vec<ContextCategory>,
}

/// A model's context limits; zero means unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ContextLimit {
    #[serde(default)]
    pub context: u64,
}

/// One category's share of the next request.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ContextCategory {
    pub category: String,
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub items: Vec<ContextItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ContextItem {
    pub label: String,
    #[serde(default)]
    pub tokens: u64,
}

/// `SessionTools.Info`: what the Tools tab of the `/inspect` dashboard shows.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ToolsInfo {
    #[serde(default)]
    pub tools: Vec<ToolInfo>,
}

/// One tool visible to the model: where it comes from and what it needs to run.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ToolInfo {
    pub name: String,
    /// `builtin`, `session`, `stems` or `mcp`.
    pub source: String,
    /// `allow`, `ask` or `deny`; what a call takes when no rule overrides it.
    pub permission: String,
}

/// `FileDiff.Info`: one file a session changed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileDiff {
    pub file: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    /// `added`, `deleted` or `modified`.
    pub status: String,
}

/// The answer of `session.generate`.
#[derive(Debug, Clone, Deserialize)]
pub struct GenerateAnswer {
    pub text: String,
}

/// The answer of `session.retry`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct RetryResponse {
    #[serde(default)]
    pub retried: bool,
}

/// `SessionTransfer.Data` from `experimental.session.export`. Messages are kept
/// raw so the export writes every field the server sent.
#[derive(Debug, Clone, Deserialize)]
pub struct SessionExport {
    pub info: Value,
    #[serde(default)]
    pub messages: Vec<Value>,
}

/// `POST /api/mermaid`: a diagram laid out as terminal text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MermaidDiagram {
    pub kind: String,
    #[serde(default)]
    pub lines: Vec<Vec<MermaidRun>>,
}

/// One run of a diagram line, named by its diagram style such as `edge`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MermaidRun {
    pub text: String,
    #[serde(default)]
    pub style: Option<String>,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
}

/// The body of `POST /api/mermaid`.
#[derive(Debug, Clone, Serialize)]
pub struct MermaidRequest<'a> {
    pub source: &'a str,
    pub width: u16,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ascii: bool,
}

/// One run of a stem: a session, or a firing a `check` skipped.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StemRun {
    #[serde(rename = "sessionID", default)]
    pub session_id: Option<String>,
    pub started: i64,
    pub trigger: String,
    pub status: String,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

/// One stem from `stem.list`; `error` is set when its file does not parse.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StemInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub schedule: Option<String>,
    #[serde(default)]
    pub next: Option<i64>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub dir: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub last: Option<StemRun>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub memory: Option<String>,
}

/// The session `stem.run` started.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StemStarted {
    #[serde(rename = "sessionID")]
    pub session_id: String,
}

/// What `stem.set` changes.
#[derive(Debug, Clone, Default, Serialize)]
pub struct StemPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}
