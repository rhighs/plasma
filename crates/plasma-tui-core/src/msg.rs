use crate::app::{CatalogPart, ConnectionStatus};
use crate::composer::AttachedFile;
use crate::config::ScreenMode;
use crate::overlay::Overlay;
use crate::settings::Settings;
use plasma_protocol::{
    AgentInfo, CommandInfo, ConfigEntry, Event, FileEntry, FormAnswer, FormInfo, InboxUser,
    IntegrationInfo, LocationInfo, McpServer, ModelInfo, ModelRef, SessionInfo, SessionMessage,
    SkillInfo, TaskInfo,
};
use serde_json::Value;

#[derive(Debug, Clone)]
pub enum Msg {
    Event(Box<Event>),
    Connection {
        status: ConnectionStatus,
    },
    Tick {
        now: f64,
    },
    Shutdown,

    SubmitPrompt,
    HomeMove {
        delta: isize,
    },
    HomeOpen,
    HomeClear,
    PromptAdmitted {
        client_id: String,
        item: Box<InboxUser>,
    },
    SessionCreated {
        info: Box<SessionInfo>,
        text: String,
    },
    SessionCreateFailed {
        text: String,
        message: String,
    },
    PromptRejected {
        client_id: String,
        reason: String,
    },
    PromptChecking {
        client_id: String,
    },
    InputReceiptLoaded(plasma_protocol::InputReceipt),
    RetryPrompt {
        rejection_id: String,
    },

    SessionLoaded(Box<SessionInfo>),
    MessagesLoaded {
        session_id: String,
        messages: Vec<SessionMessage>,
        cursor: Option<String>,
        generation: u64,
    },
    ActiveLoaded {
        sessions: Vec<String>,
        generation: u64,
    },
    OlderMessagesLoaded {
        session_id: String,
        messages: Vec<SessionMessage>,
        cursor: Option<String>,
    },
    OlderMessagesFailed {
        session_id: String,
        message: String,
    },
    LoadOlder,
    HoldTranscript {
        session_id: String,
    },
    FormsLoaded {
        generation: u64,
        session_id: String,
        forms: Vec<FormInfo>,
    },
    QuestionsLoaded {
        generation: u64,
        questions: Vec<FormInfo>,
    },
    FormSettled {
        form_id: String,
        cancelled: bool,
    },
    FormFailed {
        form_id: String,
        session_id: String,
        message: String,
    },
    QueueReadFailed {
        generation: u64,
        session_id: String,
    },
    TasksLoaded {
        session_id: String,
        tasks: Vec<TaskInfo>,
    },
    AskStop {
        tasks: Vec<String>,
        label: String,
    },
    AnswerStop {
        yes: bool,
    },
    LocationLoaded(Box<LocationInfo>),
    ConfigLoaded(Vec<ConfigEntry>),
    SessionsLoaded(Vec<SessionInfo>),
    ModelsLoaded(Vec<ModelInfo>),
    AgentsLoaded(Vec<AgentInfo>),
    CommandsLoaded(Vec<CommandInfo>),
    FilesFound {
        query: String,
        directory: String,
        entries: Vec<FileEntry>,
    },
    CatalogFailed {
        part: CatalogPart,
        error: String,
    },

    ReplyForm {
        form_id: String,
    },
    CancelForm {
        form_id: String,
    },
    OpenQuestion {
        form_id: String,
    },
    DismissQuestion {
        form_id: String,
    },
    Interrupt,
    ActionCompleted,
    ActionFailed {
        session_id: Option<String>,
        message: String,
    },

    SelectSession {
        session_id: String,
    },
    ToggleReasoning,
    PushOverlay {
        overlay: Overlay,
    },
    PopOverlay,
    OverlayFilter {
        filter: String,
    },
    OverlayMove {
        delta: isize,
    },
    OverlayAccept,
    OverlaySideways {
        delta: isize,
    },
    SessionsScope,
    ModelSelectionLoaded(plasma_protocol::ModelSelection),
    ModelSelectionSaved {
        session_id: Option<String>,
        result: Result<plasma_protocol::ModelSelection, String>,
    },
    ScrollTranscript {
        delta: isize,
    },
    FollowTranscript,
    VcsLoaded {
        branch: Option<String>,
    },
    SettingsLoaded(Settings),
    SkillsLoaded(Vec<SkillInfo>),
    McpLoaded(Vec<McpServer>),
    SkillSettingsLoaded {
        settings: plasma_protocol::SkillSettings,
        saved: bool,
    },
    CompactionAtSaved(u8),
    IntegrationsLoaded(Vec<IntegrationInfo>),
    SessionPatched {
        session_id: String,
    },
    McpChanged,
    McpConfigLoaded(plasma_protocol::McpConfig),
    McpCandidates(Vec<plasma_protocol::McpCandidate>),
    McpImported(Vec<plasma_protocol::McpImported>),
    McpSaved {
        name: String,
        edit: bool,
    },
    ManageFailed {
        message: String,
    },
    FormInsert {
        value: char,
    },
    FormBackspace,
    OverlayKey {
        key: char,
    },
    IntegrationConnected {
        integration: String,
    },
    OAuthStarted {
        integration: String,
        attempt: plasma_protocol::OAuthAttempt,
    },
    Notice {
        text: String,
        error: bool,
    },
    DiffLoaded {
        session_id: String,
        text: String,
    },
    RetryFinished {
        session_id: String,
        result: Result<bool, String>,
    },
    SystemStatsLoaded {
        directory: String,
        stats: crate::footer::SystemStats,
        sampled_at: f64,
    },
    ResourceSettingsSaved(plasma_protocol::ResourceSettings),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    CreateSession {
        text: String,
        agent: Option<String>,
        model: Option<ModelRef>,
    },
    FetchSessions {
        usage_limit: u32,
    },
    FetchSession {
        session_id: String,
    },
    FetchMessages {
        session_id: String,
        limit: u32,
        cursor: Option<String>,
        generation: u64,
    },
    FetchActive {
        generation: u64,
    },
    FetchForms {
        generation: u64,
        session_id: String,
    },
    FetchQuestions {
        generation: u64,
    },
    FetchTasks {
        session_id: String,
    },
    CancelTasks {
        task_ids: Vec<String>,
    },
    RestartTask {
        task_id: String,
    },
    FetchLocation,
    FetchConfig,
    FetchVcs,
    FetchModels,
    FetchAgents,
    FetchCommands,
    AdmitPrompt {
        client_id: String,
        prompt_id: String,
        intent: plasma_protocol::InputIntent,
        session_id: String,
        text: String,
        files: Vec<AttachedFile>,
    },
    FindFiles {
        query: String,
    },
    RunCommand {
        session_id: String,
        name: String,
        text: String,
    },
    RunShell {
        session_id: String,
        command: String,
        background: bool,
    },
    Interrupt {
        session_id: String,
    },
    FetchModelSelection,
    SelectModel(plasma_protocol::ModelSelectionUpdate),
    ReplyForm {
        session_id: String,
        form_id: String,
        answer: FormAnswer,
    },
    CancelForm {
        session_id: String,
        form_id: String,
    },
    SetScreen {
        mode: Option<ScreenMode>,
    },
    Quit,
    PersistSettings(Settings),
    UpdateSession {
        session_id: String,
        title: Option<String>,
        metadata: Option<Value>,
    },
    Compact {
        session_id: String,
    },
    RetryNow {
        session_id: String,
    },
    FetchSkills,
    FetchSkillSettings,
    SetSkillSettings(plasma_protocol::SkillSettingsPatch),
    SetCompactionAt(u8),
    SetResourceSettings(plasma_protocol::ResourceSettingsPatch),
    FetchMcp,
    FetchMcpConfig {
        name: String,
    },
    FetchMcpCandidates,
    SaveMcp {
        save: crate::manage::McpSave,
    },
    RemoveMcp {
        name: String,
    },
    LoginMcp {
        name: String,
    },
    LogoutMcp {
        name: String,
    },
    ImportMcp {
        ids: Vec<String>,
    },
    FetchIntegrations,
    ToggleMcp {
        name: String,
        connect: bool,
    },
    ConnectKey {
        integration: String,
        key: String,
    },
    ConnectCustom {
        name: String,
        base_url: String,
        key: Option<String>,
        wire: Option<String>,
    },
    ConnectOAuth {
        integration: String,
        method: String,
    },
    AwaitOAuth {
        integration: String,
        attempt: String,
    },
    CompleteOAuth {
        integration: String,
        attempt: String,
        code: String,
    },
    ConnectCommand {
        integration: String,
        method: String,
    },
    FetchDiff {
        session_id: String,
    },
    MoveSession {
        session_id: String,
        directory: String,
    },
    ChangeLocation {
        directory: String,
    },
}
