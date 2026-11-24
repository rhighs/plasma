//! Messages into the reducer and effects out of it.
//!
//! `Msg` is the only input to [`crate::update`]; `Effect` names work the I/O
//! edge must perform. Effects are values: tests compare them and the runtime
//! executes them in order.

use crate::app::{CatalogPart, ConnectionStatus};
use crate::composer::AttachedFile;
use crate::config::ScreenMode;
use crate::overlay::Overlay;
use crate::settings::Settings;
use crate::workflow::{ApprovalDecision, Approvals, SaveScope};
use plasma_protocol::{
    AgentInfo, CommandInfo, ConfigEntry, Event, FileEntry, FormAnswer, FormInfo, InboxUser,
    IntegrationInfo, LocationInfo, McpServer, MermaidDiagram, ModelInfo, ModelRef, PermissionReply,
    PermissionRequest, ReferenceInfo, SessionInfo, SessionMessage, SkillInfo, TaskInfo,
    WorkflowDefinition, WorkflowDetail, WorkflowRun,
};
use serde_json::Value;

/// The file format `/export` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Json,
}

/// One input to the reducer.
#[derive(Debug, Clone)]
pub enum Msg {
    /// One volatile SSE event.
    Event(Box<Event>),
    /// A change in the event stream's state, including the first connection.
    Connection {
        status: ConnectionStatus,
        attempt: u32,
        error: Option<String>,
    },
    /// A client tick carrying epoch milliseconds. Ignored while disconnected.
    Tick {
        now: f64,
    },
    /// The operator is quitting; freeze timers without reporting a lost stream.
    Shutdown,

    RestoreDraft {
        session_id: String,
        revision: u64,
        snapshot: crate::composer::Snapshot,
    },
    /// Submit the current draft.
    SubmitPrompt,
    /// Move the home's selection; the first move lands on an end.
    HomeMove {
        delta: isize,
    },
    /// Open the selected home row.
    HomeOpen,
    /// Drop the home's selection.
    HomeClear,
    AcceptPromptSuggestion,
    /// The server admitted one optimistic prompt.
    PromptAdmitted {
        client_id: String,
        item: Box<InboxUser>,
    },
    /// `session.create` succeeded for a first prompt; admit it into the new
    /// session.
    SessionCreated {
        info: Box<SessionInfo>,
        text: String,
    },
    /// Creating a session for a first prompt failed. The draft is restored.
    SessionCreateFailed {
        text: String,
        message: String,
    },
    /// The server rejected one optimistic prompt.
    PromptRejected {
        client_id: String,
        reason: String,
    },
    PromptChecking {
        client_id: String,
    },
    CheckSavedInputs {
        session_id: String,
        input_ids: Vec<String>,
    },
    InputReceiptLoaded(plasma_protocol::InputReceipt),
    InputReceiptFetched {
        token: u64,
        receipt: plasma_protocol::InputReceipt,
    },
    /// The session exists, but the successful lookup returned no receipt.
    InputReceiptAbsent {
        token: u64,
        session_id: String,
        input_id: String,
    },
    InputReceiptFailed {
        token: u64,
        session_id: String,
        input_id: String,
        error: plasma_protocol::Error,
    },
    /// Resubmit the text on one rejection line.
    RetryPrompt {
        rejection_id: String,
    },

    /// A `session.get` response.
    SessionLoaded(Box<SessionInfo>),
    /// A message page response that replaces the retained range.
    /// `generation` echoes the request; an older response than the newest
    /// request for the session is dropped.
    MessagesLoaded {
        session_id: String,
        messages: Vec<SessionMessage>,
        cursor: Option<String>,
        generation: u64,
    },
    /// The sessions the server is executing right now (`session.active`).
    ActiveLoaded {
        sessions: Vec<String>,
        generation: u64,
    },
    /// An older message page, prepended to the retained range.
    OlderMessagesLoaded {
        session_id: String,
        messages: Vec<SessionMessage>,
        cursor: Option<String>,
    },
    OlderMessagesFailed {
        session_id: String,
        message: String,
    },
    /// Request the next 20-message page before the retained range.
    LoadOlder,
    /// Hold the retained range while it is being read.
    HoldTranscript {
        session_id: String,
    },
    /// Release one hold; trimming resumes when none remain.
    ReleaseTranscript {
        session_id: String,
    },
    /// A permission list response.
    PermissionsLoaded {
        generation: u64,
        session_id: String,
        requests: Vec<PermissionRequest>,
    },
    /// A form list response.
    FormsLoaded {
        generation: u64,
        session_id: String,
        forms: Vec<FormInfo>,
    },
    QuestionsLoaded(Vec<FormInfo>),
    /// A permission or form read failed without a snapshot. `retryable`
    /// failed on the transport, so the active session is read again soon.
    QueueReadFailed {
        generation: u64,
        session_id: String,
        forms: bool,
        retryable: bool,
    },
    /// A session, message, task or active-set read failed on the transport:
    /// the active session is read again after a delay, a few times.
    ReadRetry,
    /// A task list response.
    TasksLoaded {
        session_id: String,
        tasks: Vec<TaskInfo>,
    },
    /// A workflow list response.
    WorkflowsLoaded {
        session_id: String,
        runs: Vec<WorkflowRun>,
    },
    /// A `workflow.recent` response across sessions.
    WorkflowRecentLoaded(Vec<WorkflowRun>),
    /// A `workflow.definition.list` response.
    WorkflowDefinitionsLoaded {
        session_id: String,
        definitions: Vec<WorkflowDefinition>,
    },
    /// A workflow definition was picked and its script read from disk.
    WorkflowScriptLoaded {
        session_id: String,
        workflow: String,
        input: Option<String>,
        script: String,
    },
    /// Reading a definition's script failed; the approval still shows the
    /// phases with the reason the script is missing.
    WorkflowScriptFailed {
        session_id: String,
        workflow: String,
        input: Option<String>,
        message: String,
    },
    /// The server accepted a launch.
    WorkflowStarted(Box<WorkflowRun>),
    /// The server saved a run's script.
    WorkflowSaved(Box<WorkflowDefinition>),
    /// A workflow action failed at the I/O edge.
    WorkflowActionFailed {
        message: String,
    },
    /// Ask whether to stop these subagents, named by `label`.
    AskStop {
        tasks: Vec<String>,
        label: String,
    },
    /// The answer to the stop question; only `y` is a yes.
    AnswerStop {
        yes: bool,
    },
    /// A `workflow.get` response.
    WorkflowLoaded(Box<WorkflowDetail>),
    /// Open one run in the progress view.
    WorkflowOpen {
        run_id: String,
    },
    /// Move the progress view selection.
    WorkflowMove {
        delta: isize,
    },
    /// Scroll the launch dialog or the agent detail by rows, up to `max`, the
    /// offset of the body's last full page.
    WorkflowScroll {
        delta: isize,
        max: usize,
    },
    /// Drill one level into the progress view, or activate the list row.
    WorkflowDrill,
    /// Return one level in the progress view, then close it.
    WorkflowBack,
    /// Cycle the progress view's status filter.
    WorkflowCycleFilter,
    /// Pause a running run, or resume a paused one.
    WorkflowPause,
    /// Close the workflow view and its list.
    WorkflowClose,
    /// Stop the selected list run, the run in view at the phase list, or the
    /// selected running agent.
    WorkflowStop {
        run_id: Option<String>,
    },
    /// Restart the selected agent's task, leaving siblings running.
    WorkflowRestart,
    /// Open the save dialog for the run in view.
    WorkflowSaveOpen,
    /// Append one character to the save dialog's name.
    WorkflowSaveName {
        value: char,
    },
    /// Delete the last character of the save dialog's name.
    WorkflowSaveBackspace,
    /// Toggle the save scope between project and personal.
    WorkflowSaveScope,
    WorkflowSaveSubmit,
    /// Answer the launch consent dialog.
    WorkflowApproval {
        decision: ApprovalDecision,
    },
    /// Open the approvals list.
    WorkflowApprovals,
    /// Revoke the approval selected in the approvals list.
    WorkflowRevoke {
        workflow: String,
    },
    /// The persisted consent map arrived from the state file.
    StateLoaded(Approvals),
    /// A `location.get` response.
    LocationLoaded(Box<LocationInfo>),
    /// A `config.get` response.
    ConfigLoaded(Vec<ConfigEntry>),
    /// A `session.list` response.
    SessionsLoaded(Vec<SessionInfo>),
    /// A `model.list` response.
    ModelsLoaded(Vec<ModelInfo>),
    /// An `agent.list` response.
    AgentsLoaded(Vec<AgentInfo>),
    /// A `command.list` response.
    CommandsLoaded(Vec<CommandInfo>),
    /// A `reference.list` response.
    ReferencesLoaded(Vec<ReferenceInfo>),
    /// An `fs.find` answer for the `@` popup.
    FilesFound {
        query: String,
        directory: String,
        entries: Vec<FileEntry>,
    },
    /// A catalogue read failed.
    CatalogFailed {
        part: CatalogPart,
        error: String,
    },

    /// Answer one permission with an explicit decision.
    ReplyPermission {
        request_id: String,
        decision: PermissionReply,
    },
    /// Validate and answer the first pending form of this session.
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
    /// Interrupt the active session's turn.
    Interrupt,
    /// Move the active session's running foreground tools to the background.
    Background,
    /// Switch the active session's model.
    ModelSelected {
        provider_id: String,
        model_id: String,
        variant: Option<String>,
    },
    /// A slash command reached the server.
    CommandSubmitted {
        session_id: String,
        name: String,
        text: String,
    },
    /// An effect completed without changing state.
    ActionCompleted,
    /// An effect failed; the reason is appended beside the transcript, of
    /// `session_id` when the effect belonged to one other than the active.
    ActionFailed {
        session_id: Option<String>,
        message: String,
    },

    /// Switch the transcript and the workflow surface to another session.
    SelectSession {
        session_id: String,
    },
    /// Remove one answered permission from the request queue.
    ResolvePermission {
        request_id: String,
    },
    /// Remove one answered or cancelled form from the request queue.
    ResolveForm {
        form_id: String,
    },
    ToggleReasoning,
    PushOverlay {
        overlay: Overlay,
    },
    PopOverlay,
    /// Replace the top overlay's filter text.
    OverlayFilter {
        filter: String,
    },
    /// Move the top overlay's selection.
    OverlayMove {
        delta: isize,
    },
    InspectScroll {
        delta: isize,
    },
    InspectRefresh,
    SearchScroll {
        delta: isize,
    },
    /// Activate the selected row of the top overlay.
    OverlayAccept,
    /// `←` `→` in the top overlay: the `/inspect` tab or the selected
    /// `/settings` value.
    OverlaySideways {
        delta: isize,
    },
    /// Switch the session switcher between every directory and this one.
    SessionsScope,
    ModelSelectionLoaded(plasma_protocol::ModelSelection),
    ModelSelectionSaved {
        session_id: Option<String>,
        result: Result<plasma_protocol::ModelSelection, String>,
    },
    /// Scroll the request zone without changing the answer target.
    ScrollRequests {
        delta: isize,
        total_rows: usize,
    },
    /// Scroll the fullscreen transcript; negative moves toward older rows.
    ScrollTranscript {
        delta: isize,
    },
    /// Jump back to the newest transcript row and follow it.
    FollowTranscript,
    /// A `mermaid.render` response; `None` when the server cannot lay the
    /// source out or could not be reached, so the fence stays code.
    MermaidRendered {
        source: String,
        width: u16,
        diagram: Option<MermaidDiagram>,
    },
    /// A `vcs.get` response; `None` when the location has no branch.
    VcsLoaded {
        branch: Option<String>,
    },
    /// The settings stored in `state.toml`.
    SettingsLoaded(Settings),
    /// A `skill.list` response.
    SkillsLoaded(Vec<SkillInfo>),
    /// An `mcp.list` response.
    McpLoaded(Vec<McpServer>),
    /// A `stem.list` response.
    StemsLoaded(Vec<plasma_protocol::StemInfo>),
    /// A stem was run, paused or deleted; reread the list.
    StemsChanged,
    /// An `aclp.server.list` response.
    AclpLoaded(Vec<plasma_protocol::AclpInfo>),
    /// An ACLP server was enabled or disabled; reread the list.
    AclpChanged,
    /// The `[skills]` settings the server runs with; `saved` after a change.
    SkillSettingsLoaded {
        settings: plasma_protocol::SkillSettings,
        saved: bool,
    },
    /// `[compaction] at` as the server now runs it.
    CompactionAtSaved(u8),
    /// An `aclp.server.test` answer, or why it failed.
    AclpTested {
        name: String,
        result: Result<plasma_protocol::AclpProbe, String>,
    },
    /// An `integration.list` response.
    IntegrationsLoaded(Vec<IntegrationInfo>),
    /// A `session.generate` answer for `/btw`, or why it failed.
    BtwAnswered {
        question: String,
        answer: Result<String, String>,
    },
    /// `session.fork` created a copy; switch to it.
    SessionForked(Box<SessionInfo>),
    /// `session.update` succeeded; reread the session.
    SessionPatched {
        session_id: String,
    },
    /// The last prompt was taken back; its text returns to the draft.
    Undone {
        session_id: String,
        message_id: String,
        text: String,
    },
    /// A staged undo was dropped.
    Redone {
        session_id: String,
    },
    /// An MCP server connected or disconnected; reread the list.
    McpChanged,
    /// An `mcp.server.get` answer: open the edit form.
    McpConfigLoaded(plasma_protocol::McpConfig),
    /// An `mcp.import.list` answer.
    McpCandidates(Vec<plasma_protocol::McpCandidate>),
    /// An `mcp.import.run` answer, one result per server.
    McpImported(Vec<plasma_protocol::McpImported>),
    /// `mcp.server.set` wrote the server and started it.
    McpSaved {
        name: String,
        edit: bool,
    },
    /// `aclp.server.add` wrote the server and started it.
    AclpAdded {
        name: String,
    },
    /// An add, edit, remove or import the server refused, in one line.
    ManageFailed {
        message: String,
    },
    /// A character typed into the focused field of the open form.
    FormInsert {
        value: char,
    },
    FormBackspace,
    /// A key pressed on a list that has its own actions.
    OverlayKey {
        key: char,
    },
    /// An integration accepted a key; reread integrations and models.
    IntegrationConnected {
        integration: String,
    },
    /// An OAuth connect started: the operator opens its URL.
    OAuthStarted {
        integration: String,
        attempt: plasma_protocol::OAuthAttempt,
    },
    /// A one-line outcome shown above the status line.
    Notice {
        text: String,
        error: bool,
    },
    RetryFinished {
        session_id: String,
        result: Result<bool, String>,
    },
    InspectContextLoaded {
        session_id: String,
        result: Result<plasma_protocol::ContextBreakdown, String>,
    },
    InspectToolsLoaded {
        session_id: String,
        result: Result<plasma_protocol::ToolsInfo, String>,
    },
    SystemStatsLoaded {
        directory: String,
        stats: crate::footer::SystemStats,
        sampled_at: f64,
    },
}

/// Work the reducer asks the I/O edge to perform.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Create a session for the first prompt in a fresh workspace, with the
    /// model carried over from the session `/new` left.
    CreateSession {
        text: String,
        agent: Option<String>,
        model: Option<ModelRef>,
    },
    FetchSessions {
        limit: u32,
    },
    FetchSession {
        session_id: String,
    },
    /// `generation` tags a newest-page read so a stale response is dropped;
    /// it is `0` for an older page.
    FetchMessages {
        session_id: String,
        limit: u32,
        cursor: Option<String>,
        generation: u64,
    },
    /// Read which sessions are executing, to learn the running state on
    /// attach and after a reconnect. The generation orders the snapshot
    /// against live execution events.
    FetchActive {
        generation: u64,
    },
    FetchPermissions {
        generation: u64,
        session_id: String,
    },
    FetchForms {
        generation: u64,
        session_id: String,
    },
    FetchQuestions,
    FetchTasks {
        session_id: String,
    },
    FetchWorkflows {
        session_id: String,
    },
    FetchWorkflowRecent,
    FetchWorkflowDefinitions {
        session_id: String,
    },
    /// Read a named workflow's script through the server, which reads it
    /// where the run would.
    ReadWorkflowScript {
        session_id: String,
        workflow: String,
        input: Option<String>,
    },
    /// `digest` is the SHA-256 of the approved script; the server refuses the
    /// start when the file no longer has it. A built-in has none.
    StartWorkflow {
        session_id: String,
        workflow: String,
        input: Option<String>,
        digest: Option<String>,
    },
    PauseWorkflow {
        run_id: String,
    },
    ResumeWorkflow {
        run_id: String,
    },
    CancelWorkflow {
        run_id: String,
    },
    /// Stop one running agent; its `agent()` call resolves to null.
    SkipWorkflowStep {
        run_id: String,
        step_id: String,
    },
    RestartTask {
        task_id: String,
    },
    /// Cancel these tasks, each through `task.cancel`.
    CancelTasks {
        task_ids: Vec<String>,
    },
    /// Copy a run's script into a scope. The server owns the destination
    /// and refuses a symlinked target.
    SaveWorkflow {
        run_id: String,
        name: String,
        scope: SaveScope,
    },
    PersistApprovals(Approvals),
    FetchWorkflow {
        run_id: String,
    },
    FetchLocation,
    FetchConfig,
    /// Read the location's checked-out branch.
    FetchVcs,
    /// Lay out a mermaid fence as a diagram no wider than `width`.
    RenderMermaid {
        source: String,
        width: u16,
        ascii: bool,
    },
    FetchModels,
    FetchAgents,
    FetchCommands,
    FetchReferences,
    FetchInput {
        token: u64,
        session_id: String,
        input_id: String,
    },
    AdmitPrompt {
        client_id: String,
        prompt_id: String,
        intent: plasma_protocol::InputIntent,
        session_id: String,
        text: String,
        files: Vec<AttachedFile>,
    },
    /// Find files for the `@` popup.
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
    Background {
        session_id: String,
    },
    FetchModelSelection,
    SelectModel(plasma_protocol::ModelSelectionUpdate),
    ReplyPermission {
        session_id: String,
        request_id: String,
        decision: PermissionReply,
    },
    ReplyForm {
        session_id: String,
        form_id: String,
        answer: FormAnswer,
    },
    CancelForm {
        session_id: String,
        form_id: String,
    },
    /// Switch between the fullscreen and the inline screen. `None` toggles.
    /// The runtime performs it; it never reaches the server.
    SetScreen {
        mode: Option<ScreenMode>,
    },
    /// Leave the client. The runtime performs it.
    Quit,
    /// Clear the terminal and its scrollback. The runtime performs it.
    ClearScreen,
    /// Store the settings in `state.toml` and apply the theme. The runtime
    /// performs it.
    PersistSettings(Settings),
    /// Write `text` to the clipboard exactly as given. The runtime performs it.
    CopyText {
        text: String,
    },
    /// Copy the active session's visible transcript as plain text. The
    /// runtime renders and performs it.
    CopyTranscript,
    RecoverDraft,
    /// `session.update`; a field left `None` is not changed.
    UpdateSession {
        session_id: String,
        title: Option<String>,
        metadata: Option<Value>,
    },
    ForkSession {
        session_id: String,
    },
    Compact {
        session_id: String,
    },
    /// Answer a side question from the session's context.
    Generate {
        session_id: String,
        question: String,
    },
    /// Release a step waiting out retry backoff.
    RetryNow {
        session_id: String,
    },
    /// Take back one prompt: cancel it while it is still queued, otherwise
    /// interrupt a running turn, wait for idle, and stage a revert at it.
    Undo {
        session_id: String,
        message_id: String,
        text: String,
        queued: bool,
        running: bool,
    },
    Redo {
        session_id: String,
    },
    ExportSession {
        session_id: String,
        format: ExportFormat,
    },
    FetchSkills,
    FetchSkillSettings,
    SetSkillSettings(plasma_protocol::SkillSettingsPatch),
    SetCompactionAt(u8),
    FetchMcp,
    FetchStems,
    RunStem {
        name: String,
    },
    SetStem {
        name: String,
        enabled: Option<bool>,
        model: Option<String>,
    },
    RemoveStem {
        name: String,
    },
    FetchAclp,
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
    AddAclp {
        save: crate::manage::AclpSave,
    },
    RemoveAclp {
        name: String,
    },
    SetAclp {
        name: String,
        enabled: bool,
    },
    TestAclp {
        name: String,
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
    /// Install an OpenAI-compatible provider named `name`.
    ConnectCustom {
        name: String,
        base_url: String,
        key: Option<String>,
    },
    /// Start an OAuth connect with one of the integration's methods.
    ConnectOAuth {
        integration: String,
        method: String,
    },
    /// Wait for an OAuth attempt that completes by itself.
    AwaitOAuth {
        integration: String,
        attempt: String,
    },
    /// Finish an OAuth attempt with the code the provider showed.
    CompleteOAuth {
        integration: String,
        attempt: String,
        code: String,
    },
    /// Run a command connect and wait for it to finish.
    ConnectCommand {
        integration: String,
        method: String,
    },
    /// Read what the session's next request carries, for `/context`.
    FetchContext {
        session_id: String,
    },
    FetchInspectContext {
        session_id: String,
    },
    /// Read the model-visible tools, for the Tools tab of `/inspect`.
    FetchInspectTools {
        session_id: String,
    },
    /// Read the files the session changed, for `/diff`.
    FetchDiff {
        session_id: String,
    },
    /// Read the server and MCP state, for `/status`.
    FetchStatus,
    /// `session.move`: move the session to `directory`, which the server
    /// resolves against the session's directory.
    MoveSession {
        session_id: String,
        directory: String,
    },
    /// Switch to the location at `directory` before a session exists.
    ChangeLocation {
        directory: String,
    },
}
