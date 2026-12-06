use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationInfo {
    pub directory: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocationRef {
    pub directory: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ConfigEntry {
    Document {
        #[serde(default)]
        path: Option<String>,
        info: ConfigInfo,
    },
    Directory {
        path: String,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConfigInfo {
    #[serde(default)]
    pub model: Option<ModelSelector>,
    #[serde(default)]
    pub compaction: Option<CompactionInfo>,
    #[serde(default)]
    pub resources: Option<Box<ResourceSettings>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct CompactionInfo {
    #[serde(default)]
    pub buffer: Option<u64>,
    #[serde(default)]
    pub buffer_percent: Option<u8>,
    #[serde(default)]
    pub at: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct CompactionSettings {
    pub at: u8,
}

fn default_resource_env() -> String {
    "host".to_owned()
}

fn default_resource_memory() -> String {
    "75%".to_owned()
}

fn default_resource_cpu() -> String {
    "80%".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_resource_env")]
    pub environment: String,
    #[serde(default)]
    pub active: u32,
    #[serde(default)]
    pub queued: u32,
    #[serde(default)]
    pub queued_foreground: u32,
    #[serde(default)]
    pub queued_background: u32,
    #[serde(default)]
    pub mem_used_bytes: u64,
    #[serde(default)]
    pub mem_limit_bytes: u64,
    #[serde(default)]
    pub cpu_used_milli: u32,
    #[serde(default)]
    pub cpu_limit_milli: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_mem_pct: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_cpu_pct: Option<u8>,
    #[serde(default)]
    pub total_mem_bytes: u64,
    #[serde(default)]
    pub total_cpus: u32,
}

impl Default for ResourceStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            environment: default_resource_env(),
            active: 0,
            queued: 0,
            queued_foreground: 0,
            queued_background: 0,
            mem_used_bytes: 0,
            mem_limit_bytes: 0,
            cpu_used_milli: 0,
            cpu_limit_milli: 0,
            host_mem_pct: None,
            host_cpu_pct: None,
            total_mem_bytes: 0,
            total_cpus: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_resource_env")]
    pub environment: String,
    #[serde(default = "default_resource_memory")]
    pub memory: String,
    #[serde(default = "default_resource_cpu")]
    pub cpu: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_processes: Option<u32>,
    #[serde(default)]
    pub persisted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ResourceStatus>,
}

impl Default for ResourceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            environment: default_resource_env(),
            memory: default_resource_memory(),
            cpu: default_resource_cpu(),
            max_processes: None,
            persisted: false,
            status: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceSettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ModelSelector {
    Slug(String),
    Explicit {
        #[serde(rename = "providerID")]
        provider_id: String,
        model: String,
        #[serde(default)]
        variant: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelRef {
    pub id: String,
    #[serde(rename = "providerID")]
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct ModelSelection {
    pub revision: i64,
    pub model: Option<ModelRef>,
}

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

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TokenCache {
    #[serde(default)]
    pub read: f64,
    #[serde(default)]
    pub write: f64,
}

pub type Cost = f64;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPage {
    #[serde(default)]
    pub data: Vec<SessionInfo>,
    pub cursor: Cursor,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    #[default]
    Pending,
    InProgress,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TodoItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub status: TodoStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    #[serde(default)]
    pub usage_omitted: bool,
    pub id: String,
    #[serde(rename = "parentID", default)]
    pub parent_id: Option<String>,
    #[serde(rename = "resumedParentID", default)]
    pub resumed_parent_id: Option<String>,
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
    pub metadata: Option<Value>,
    pub location: LocationRef,
    #[serde(default)]
    pub missing: bool,
    #[serde(default)]
    pub todos: Vec<TodoItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionOutcome {
    Succeeded,
    Failed,
    Interrupted,
}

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
    pub archived: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    #[serde(default)]
    pub data: Vec<SessionMessage>,
    pub cursor: Cursor,
}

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
        hidden: Option<bool>,
        #[serde(default)]
        time: Option<ReasoningTime>,
    },
    Tool {
        id: String,
        name: String,
        #[serde(default)]
        executed: Option<bool>,
        state: Box<ToolState>,
        time: MessageTime,
    },
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredError {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub status: Option<u16>,
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryInfo {
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub at: f64,
    pub error: StructuredError,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMessage {
    pub id: String,
    pub time: MessageTime,
    pub text: String,
    #[serde(default)]
    pub description: Option<String>,
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillMessage {
    pub id: String,
    pub time: MessageTime,
    pub skill: String,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMessage {
    pub id: String,
    pub time: ShellTime,
    pub command: String,
    pub status: ShellStatus,
    #[serde(default)]
    pub exit: Option<ShellExit>,
    #[serde(default)]
    pub output: Option<ShellOutput>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ShellExit {
    Finite(f64),
    Unbounded(String),
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSwitchedMessage {
    pub id: String,
    pub time: MessageTime,
    pub model: ModelRef,
    #[serde(default)]
    pub previous: Option<ModelRef>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationSwitchedMessage {
    pub id: String,
    pub time: MessageTime,
    pub location: LocationRef,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompactionState {
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompactionReason {
    Auto,
    Manual,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleMessage {
    pub id: String,
    pub time: MessageTime,
    pub outcome: SessionOutcome,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub completed: Option<f64>,
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub completed: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub completed: Option<f64>,
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAttachment {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillAttachment {
    pub id: String,
    pub name: String,
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormOption {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FormNumber {
    Finite(f64),
    Unbounded(String),
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FormValue {
    String(String),
    Number(f64),
    Boolean(bool),
    Strings(Vec<String>),
}

pub type FormAnswer = BTreeMap<String, FormValue>;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub args: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    #[serde(rename = "modelID")]
    pub model_id: String,
    #[serde(rename = "providerID")]
    pub provider_id: String,
    pub name: String,
    #[serde(default)]
    pub variants: Vec<ModelVariant>,
    #[serde(default)]
    pub enabled: bool,
    pub limit: ModelLimit,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelVariant {
    pub id: String,
    #[serde(default)]
    pub default: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLimit {
    #[serde(default)]
    pub context: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub model: Option<ModelRef>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskUsage {
    #[serde(default)]
    pub cost: f64,
    pub tokens: TokenUsage,
    #[serde(default)]
    pub last_step_tokens: Option<TokenUsage>,
    #[serde(default)]
    pub last_step_seq: Option<u64>,
}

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
    pub status: TaskStatus,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub background: bool,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(rename = "callID", default)]
    pub call_id: Option<String>,
    #[serde(default)]
    pub usage: Option<TaskUsage>,
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub log: Option<String>,
    pub time: TaskTime,
}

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

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::TimedOut
        )
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpRef {
    pub name: String,
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpSaved {
    pub name: String,
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpLogin {
    pub url: String,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpImported {
    pub id: String,
    #[serde(default)]
    pub error: Option<String>,
}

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

#[derive(Debug, Clone, Default, Deserialize)]
pub struct VcsInfo {
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub branch: VcsBranch,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct VcsBranch {
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LocationList<T> {
    pub location: LocationRef,
    pub data: Vec<T>,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InboxDelivery {
    Steer,
    Queue,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptResponse {
    #[serde(default)]
    pub interrupted: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    #[serde(rename = "type")]
    pub event_type: String,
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
    pub fn decode_data<T: serde::de::DeserializeOwned>(&self) -> crate::Result<T> {
        T::deserialize(&self.data)
            .map_err(|error| crate::Error::Malformed(format!("event {} payload: {error}", self.id)))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DurableEvent {
    #[serde(rename = "aggregateID")]
    pub aggregate_id: String,
    pub seq: u64,
    pub version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    pub path: String,
    #[serde(default)]
    pub args: Option<String>,
    #[serde(default)]
    pub plugin: Option<String>,
    #[serde(default)]
    pub autoinvoke: bool,
    #[serde(default = "yes")]
    pub user_invocable: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct SkillSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub model: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SkillSettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServer {
    pub name: String,
    pub status: McpStatus,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub transport: Option<String>,
    #[serde(default)]
    pub tools: Option<u64>,
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub tool_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpStatus {
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntegrationInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub methods: Vec<IntegrationMethod>,
    #[serde(default)]
    pub connections: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IntegrationMethod {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct OAuthAttempt {
    #[serde(rename = "attemptID")]
    pub attempt_id: String,
    pub url: String,
    pub instructions: String,
    pub mode: String,
    pub time: AttemptTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct AttemptTime {
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub expires: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CommandAttempt {
    #[serde(rename = "attemptID")]
    pub attempt_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AttemptStatus {
    pub status: String,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileDiff {
    pub file: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    pub status: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct RetryResponse {
    #[serde(default)]
    pub retried: bool,
}
