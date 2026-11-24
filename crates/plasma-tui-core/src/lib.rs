//! Client state, messages and the pure reducer behind the Rust TUI.
//!
//! [`AppState`] is a plain, cloneable value. [`update`] is the only writer: it
//! takes one [`Msg`] and returns the [`Effect`] values the I/O edge must run.
//! There is no clock, randomness, filesystem or network access in this crate,
//! so a recorded event stream replays to byte-identical state.
//!
//! The wire is treated as volatile. Streaming events mutate only sessions the
//! transcript already follows; a reconnect refetches session, permission, form,
//! task and workflow state instead of replaying a missed event.

pub mod app;
pub mod commands;
pub mod composer;
pub mod config;
pub mod footer;
pub mod fuzzy;
pub mod goal;
pub mod home;
pub mod manage;
pub mod modes;
pub mod msg;
pub mod overlay;
pub mod prompt;
pub mod report;
pub mod scroll;
pub mod search;
pub mod session;
pub mod settings;
pub mod slash;
pub mod transcript;
pub mod update;
pub mod workflow;

pub use app::{
    AnswerKind, AppState, Catalog, CatalogPart, Connection, ConnectionStatus, FileMatches,
    FormInput, Loaded, LocationState, Notice, QueuedItem, Requests, RetryClock, StopAsk,
    Unsupported, field_choices, field_hidden, field_label, field_options, is_posted, is_question,
    is_stale, typable, visible_fields,
};
pub use commands::{COMMANDS, CommandSpec, Group, Scope};
pub use composer::{
    AttachedFile, Composer, Draft, Editor, HISTORY_LIMIT, Mode, PASTE_CHARS, PASTE_LIMIT,
    PASTE_LINES, Submitted, is_known_command, is_known_skill, placeholders, prepare_paste,
    slash_command,
};
pub use config::{
    CliConfig, Config, CopyMode, Grouping, KeybindValue, Markdown, ScreenMode, SessionPreferences,
    TerminalPreferences, Verbosity, WorkflowPreferences,
};
pub use footer::{
    CONTEXT_CRITICAL, CONTEXT_WARNING, ContextUsage, Footer, SystemStats, UsageLevel,
    context_tokens, context_window,
};
pub use modes::ModeState;
pub use msg::{Effect, ExportFormat, Msg};
pub use overlay::{
    Overlay, Overlays, Row, RowKind, Rows, Surface, chord_label, format_age, format_in, help_rows,
    rows, stem_state, surface_rows,
};
pub use prompt::OutboxEntry;
pub use scroll::TranscriptScroll;
pub use session::{SessionStatus, SessionSummary, Sessions, model_slug, parse_model_slug};
pub use settings::{COMPACT_AT, Setting, Settings, THEMES, step_compact_at};
pub use transcript::{
    Assistant, AssistantPart, Block, BlockId, BlockKind, Emission, FileChange, HookEffect,
    HookNote, MESSAGE_WINDOW, MessageKind, OMITTED_LINE, PAGE_SIZE, RECENT_MESSAGES, ReasoningPart,
    SkillLoadStatus, TextPart, ToolCall, ToolInput, ToolPart, ToolRunBlock, ToolStatus, Transcript,
    TranscriptMessage,
};
pub use update::{CONNECTION_LOST, SERVER_GONE, update};
pub use workflow::{
    AgentCall, AgentDetail, AgentRow, AgentStatus, AgentTask, ApprovalDecision, ApprovalDialog,
    ApprovalEntry, Approvals, CallStatus, IDLE_MS, LARGE_RUN_AGENTS, LARGE_RUN_TOKENS,
    LargeRunThresholds, LiveLine, PhaseGroup, PhaseStatus, RowState, SaveDialog, SaveScope,
    SessionUsage, StatusFilter, WorkflowDialog, WorkflowLevel, WorkflowProjection, WorkflowState,
    WorkflowView, compact, duration_text, elapsed_text, model_label, resume_in, script_digest,
    slug, titles_match, token_count,
};
