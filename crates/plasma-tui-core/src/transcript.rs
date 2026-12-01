//! Transcript messages, the retained window and stable render blocks.
//!
//! A message is kept in the order the server and the live stream produced it.
//! Blocks are derived on demand: a text part is one block, a reasoning part is
//! one block of its own, and adjacent tool parts collapse into one tool run.
//! Every block ID is `(messageID, partIndex)`, so a redraw at the same width
//! addresses the same block and nothing shifts when earlier messages trim.

use plasma_protocol::{
    AssistantMessage, CompactionMessage, CompactionReason, CompactionState, FinishReason, ModelRef,
    RetryInfo, SessionMessage, SessionOutcome, StructuredError, TaskStatus, TokenUsage,
    ToolContent, ToolState,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, OnceLock};

/// Messages requested when opening a session; large enough that a session
/// loads in full instead of truncating older messages.
pub const MESSAGE_WINDOW: usize = 100_000;
/// Messages requested per older-page read.
pub const PAGE_SIZE: usize = 20;

/// One ordered part of an assistant message.
#[derive(Debug, Clone)]
pub enum AssistantPart {
    Text(TextPart),
    Reasoning(ReasoningPart),
    Tool(Box<ToolPart>),
}

/// A streamed assistant text fragment.
#[derive(Debug, Clone)]
pub struct TextPart {
    pub ordinal: u64,
    pub text: String,
}

/// A streamed reasoning fragment. Reasoning is a block of its own.
#[derive(Debug, Clone)]
pub struct ReasoningPart {
    pub ordinal: u64,
    pub text: String,
    pub created: f64,
    pub completed: Option<f64>,
}

/// A tool call's lifecycle state in the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Streaming,
    Running,
    Completed,
    Error,
}

/// A tool's input, either still arriving as JSON text or parsed.
#[derive(Debug, Clone)]
pub enum ToolInput {
    Streaming(String),
    Ready(serde_json::Value),
}

/// One assistant tool call.
#[derive(Debug, Clone)]
pub struct ToolPart {
    pub id: String,
    pub name: String,
    pub input: ToolInput,
    pub status: ToolStatus,
    pub executed: bool,
    pub metadata: Option<serde_json::Value>,
    pub content: Vec<ToolContent>,
    pub error: Option<StructuredError>,
    pub created: f64,
    pub started: Option<f64>,
    pub completed: Option<f64>,
}

/// One assistant turn or step, split into ordered parts.
#[derive(Debug, Clone)]
pub struct Assistant {
    pub model: Option<ModelRef>,
    pub created: f64,
    pub streamed: Option<f64>,
    pub completed: Option<f64>,
    pub content: Vec<AssistantPart>,
    pub finish: Option<FinishReason>,
    pub cost: Option<f64>,
    pub tokens: Option<TokenUsage>,
    pub error: Option<StructuredError>,
    pub retry: Option<RetryInfo>,
}

impl Assistant {
    fn new(created: f64) -> Self {
        Self {
            model: None,
            created,
            streamed: None,
            completed: None,
            content: Vec::new(),
            finish: None,
            cost: None,
            tokens: None,
            error: None,
            retry: None,
        }
    }

    fn close(&mut self, created: f64) {
        if self.completed.is_none() {
            self.completed = Some(created);
        }
    }

    pub(crate) fn ensure_text(&mut self, ordinal: u64) -> Option<&mut TextPart> {
        let index = self
            .content
            .iter()
            .position(|part| matches!(part, AssistantPart::Text(text) if text.ordinal == ordinal));
        let index = match index {
            Some(index) => index,
            None => {
                self.content.push(AssistantPart::Text(TextPart {
                    ordinal,
                    text: String::new(),
                }));
                self.content.len().saturating_sub(1)
            }
        };
        match self.content.get_mut(index) {
            Some(AssistantPart::Text(text)) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn text_mut(&mut self, ordinal: Option<u64>) -> Option<&mut TextPart> {
        match ordinal {
            Some(ordinal) => self.content.iter_mut().find_map(|part| match part {
                AssistantPart::Text(text) if text.ordinal == ordinal => Some(text),
                _ => None,
            }),
            None => self.content.iter_mut().rev().find_map(|part| match part {
                AssistantPart::Text(text) => Some(text),
                _ => None,
            }),
        }
    }

    pub(crate) fn ensure_reasoning(
        &mut self,
        ordinal: u64,
        created: f64,
    ) -> Option<&mut ReasoningPart> {
        let index = self.content.iter().position(
            |part| matches!(part, AssistantPart::Reasoning(reasoning) if reasoning.ordinal == ordinal),
        );
        let index = match index {
            Some(index) => index,
            None => {
                self.content.push(AssistantPart::Reasoning(ReasoningPart {
                    ordinal,
                    text: String::new(),
                    created,
                    completed: None,
                }));
                self.content.len().saturating_sub(1)
            }
        };
        match self.content.get_mut(index) {
            Some(AssistantPart::Reasoning(reasoning)) => Some(reasoning),
            _ => None,
        }
    }

    pub(crate) fn reasoning_mut(&mut self, ordinal: Option<u64>) -> Option<&mut ReasoningPart> {
        match ordinal {
            Some(ordinal) => self.content.iter_mut().find_map(|part| match part {
                AssistantPart::Reasoning(reasoning) if reasoning.ordinal == ordinal => {
                    Some(reasoning)
                }
                _ => None,
            }),
            None => self.content.iter_mut().rev().find_map(|part| match part {
                AssistantPart::Reasoning(reasoning) => Some(reasoning),
                _ => None,
            }),
        }
    }

    pub(crate) fn ensure_tool(
        &mut self,
        id: &str,
        name: &str,
        created: f64,
    ) -> Option<&mut ToolPart> {
        let existing = self
            .content
            .iter()
            .position(|part| matches!(part, AssistantPart::Tool(tool) if tool.id == id));
        let index = match existing {
            Some(index) => index,
            None => {
                self.content.push(AssistantPart::Tool(Box::new(ToolPart {
                    id: id.to_string(),
                    name: name.to_string(),
                    input: ToolInput::Streaming(String::new()),
                    status: ToolStatus::Streaming,
                    executed: false,
                    metadata: None,
                    content: Vec::new(),
                    error: None,
                    created,
                    started: None,
                    completed: None,
                })));
                self.content.len().saturating_sub(1)
            }
        };
        match self.content.get_mut(index) {
            Some(AssistantPart::Tool(tool)) => Some(tool),
            _ => None,
        }
    }

    pub(crate) fn tool_mut(&mut self, id: &str) -> Option<&mut ToolPart> {
        self.content.iter_mut().find_map(|part| match part {
            AssistantPart::Tool(tool) if tool.id == id => Some(tool.as_mut()),
            _ => None,
        })
    }

    pub(crate) fn settle_open_tools(&mut self, completed: f64, error: &StructuredError) -> bool {
        let mut changed = false;
        for part in &mut self.content {
            let AssistantPart::Tool(tool) = part else {
                continue;
            };
            if !matches!(tool.status, ToolStatus::Streaming | ToolStatus::Running) {
                continue;
            }
            if let ToolInput::Streaming(raw) = &tool.input {
                tool.input = ToolInput::Ready(settle_streaming_input(&tool.name, raw));
            }
            tool.status = ToolStatus::Error;
            if tool.error.is_none() {
                tool.error = Some(error.clone());
            }
            if tool.completed.is_none() {
                tool.completed = Some(completed);
            }
            changed = true;
        }
        changed
    }
}

#[derive(Debug, Clone)]
pub enum MessageKind {
    User {
        text: String,
    },
    Assistant(Box<Assistant>),
    System {
        text: String,
        description: Option<String>,
    },
    Synthetic {
        text: String,
        description: Option<String>,
        /// `metadata.source` of the message, such as `task` for the
        /// completion notice core sends a parent when a background task ends.
        source: Option<String>,
        /// How the tasks of a `task` message ended, when known.
        status: Option<TaskStatus>,
    },
    /// The expansion of a `/name args` skill, which the typed text precedes.
    Skill {
        name: String,
        text: String,
    },
    SkillLoad {
        name: String,
        status: SkillLoadStatus,
    },
    Notice {
        text: String,
    },
    Rejected {
        text: String,
        reason: String,
        retry_id: String,
        files: Vec<crate::AttachedFile>,
        prompt_id: String,
    },
    Idle {
        outcome: SessionOutcome,
    },
    Compaction {
        status: CompactionState,
        reason: CompactionReason,
        summary: Option<String>,
    },
    /// An MCP server that did not start, once per server and session.
    McpFailed {
        server: String,
        reason: String,
    },
    Other {
        kind: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillLoadStatus {
    Loading,
    Loaded,
    Failed,
    Canceled,
}

/// One retained message.
#[derive(Debug, Clone)]
pub struct TranscriptMessage {
    pub id: String,
    pub created: f64,
    pub kind: MessageKind,
    /// A client-only row: an optimistic prompt, a connection notice or a
    /// rejection line. Refetches keep these rows.
    pub local: bool,
    /// Bumped by the transcript on every change, so a renderer can keep the
    /// wrapped rows of an unchanged message.
    pub revision: u64,
}

impl TranscriptMessage {
    /// Convert one projected wire message into the client's transcript form.
    pub fn from_wire(message: &SessionMessage) -> Self {
        match message {
            SessionMessage::User(user) => Self {
                id: user.id.clone(),
                created: user.time.created,
                kind: MessageKind::User {
                    text: user.text.clone(),
                },
                local: false,
                revision: 0,
            },
            SessionMessage::Assistant(assistant) => Self::from_assistant(assistant),
            SessionMessage::System(system) => Self {
                id: system.id.clone(),
                created: system.time.created,
                kind: MessageKind::System {
                    text: system.text.clone(),
                    description: system.description.clone(),
                },
                local: false,
                revision: 0,
            },
            SessionMessage::Synthetic(synthetic)
                if synthetic
                    .metadata
                    .as_ref()
                    .is_some_and(|m| m.get("source") == Some(&serde_json::json!("skill"))) =>
            {
                Self {
                    id: synthetic.id.clone(),
                    created: synthetic.time.created,
                    kind: MessageKind::Skill {
                        name: synthetic
                            .metadata
                            .as_ref()
                            .and_then(|m| m.get("name"))
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        text: synthetic.text.clone(),
                    },
                    local: false,
                    revision: 0,
                }
            }
            SessionMessage::Synthetic(synthetic) => Self {
                id: synthetic.id.clone(),
                created: synthetic.time.created,
                kind: MessageKind::Synthetic {
                    text: synthetic.text.clone(),
                    description: synthetic.description.clone(),
                    source: synthetic
                        .metadata
                        .as_ref()
                        .and_then(|metadata| metadata.get("source"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    status: synthetic.metadata.as_ref().and_then(task_status),
                },
                local: false,
                revision: 0,
            },
            SessionMessage::Skill(skill) => Self {
                id: skill.id.clone(),
                created: skill.time.created,
                kind: MessageKind::Notice {
                    text: format!("skill {}: {}", skill.name, skill.text),
                },
                local: false,
                revision: 0,
            },
            SessionMessage::Shell(shell) => Self {
                id: shell.id.clone(),
                created: shell.time.created,
                kind: MessageKind::Notice {
                    text: format!("$ {}", shell.command),
                },
                local: false,
                revision: 0,
            },
            SessionMessage::ModelSwitched(message) => Self {
                id: message.id.clone(),
                created: message.time.created,
                kind: MessageKind::Other {
                    kind: "model-switched".to_string(),
                },
                local: false,
                revision: 0,
            },
            SessionMessage::LocationSwitched(message) => Self {
                id: message.id.clone(),
                created: message.time.created,
                kind: MessageKind::Other {
                    kind: "location-switched".to_string(),
                },
                local: false,
                revision: 0,
            },
            SessionMessage::Compaction(message) => Self::from_compaction(message),
            SessionMessage::Idle(idle) => Self {
                id: idle.id.clone(),
                created: idle.time.created,
                kind: MessageKind::Idle {
                    outcome: idle.outcome,
                },
                local: false,
                revision: 0,
            },
        }
    }

    fn from_assistant(message: &AssistantMessage) -> Self {
        let mut text_ordinal = 0u64;
        let mut reasoning_ordinal = 0u64;
        let mut content = Vec::with_capacity(message.content.len());
        for part in &message.content {
            match part {
                plasma_protocol::AssistantPart::Text { text } => {
                    content.push(AssistantPart::Text(TextPart {
                        ordinal: text_ordinal,
                        text: text.clone(),
                    }));
                    text_ordinal = text_ordinal.saturating_add(1);
                }
                plasma_protocol::AssistantPart::Reasoning {
                    text,
                    time,
                    ordinal,
                    hidden,
                } => {
                    content.push(AssistantPart::Reasoning(ReasoningPart {
                        ordinal: ordinal.unwrap_or(reasoning_ordinal),
                        text: text.clone(),
                        created: time
                            .as_ref()
                            .map_or(message.time.created, |time| time.created),
                        completed: time
                            .as_ref()
                            .and_then(|time| time.completed)
                            .or(message.time.completed)
                            .or_else(|| (*hidden == Some(true)).then_some(message.time.created)),
                    }));
                    if *hidden != Some(true) {
                        reasoning_ordinal = reasoning_ordinal.saturating_add(1);
                    }
                }
                plasma_protocol::AssistantPart::Tool {
                    id,
                    name,
                    executed,
                    state,
                    time,
                } => content.push(AssistantPart::Tool(Box::new(tool_from_wire(
                    id, name, *executed, state, time,
                )))),
            }
        }
        Self {
            id: message.id.clone(),
            created: message.time.created,
            kind: MessageKind::Assistant(Box::new(Assistant {
                model: Some(message.model.clone()),
                created: message.time.created,
                streamed: message.time.streamed,
                completed: message.time.completed,
                content,
                finish: message.finish,
                cost: message.cost,
                tokens: message.tokens.clone(),
                error: message.error.clone(),
                retry: message.retry.clone(),
            })),
            local: false,
            revision: 0,
        }
    }

    fn from_compaction(message: &CompactionMessage) -> Self {
        Self {
            id: message.id.clone(),
            created: message.time.created,
            kind: MessageKind::Compaction {
                status: message.status,
                reason: message.reason,
                summary: message.summary.clone(),
            },
            local: false,
            revision: 0,
        }
    }
}

fn tool_from_wire(
    id: &str,
    name: &str,
    executed: Option<bool>,
    state: &ToolState,
    time: &plasma_protocol::MessageTime,
) -> ToolPart {
    let (input, status, metadata, content, error, completed) = match state {
        ToolState::Streaming { input } => (
            ToolInput::Streaming(input.clone()),
            ToolStatus::Streaming,
            None,
            Vec::new(),
            None,
            None,
        ),
        ToolState::Running { input, metadata } => (
            ToolInput::Ready(input.clone()),
            ToolStatus::Running,
            metadata.clone(),
            Vec::new(),
            None,
            None,
        ),
        ToolState::Completed {
            input,
            content,
            metadata,
        } => (
            ToolInput::Ready(input.clone()),
            ToolStatus::Completed,
            metadata.clone(),
            content.clone(),
            None,
            time.completed,
        ),
        ToolState::Error {
            input,
            error,
            content,
            metadata,
        } => (
            ToolInput::Ready(input.clone()),
            ToolStatus::Error,
            metadata.clone(),
            content.clone(),
            Some(error.clone()),
            time.completed,
        ),
    };
    ToolPart {
        id: id.to_string(),
        name: name.to_string(),
        input,
        status,
        executed: executed.unwrap_or(false),
        metadata,
        content,
        error,
        created: time.created,
        started: None,
        completed,
    }
}

/// A stable block identity: the assistant or user message plus the index of
/// the part inside it. A tool run uses the index of its first call.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId {
    pub message_id: String,
    pub part_index: usize,
}

impl BlockId {
    pub fn new(message_id: impl Into<String>, part_index: usize) -> Self {
        Self {
            message_id: message_id.into(),
            part_index,
        }
    }
}

impl fmt::Display for BlockId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.message_id, self.part_index)
    }
}

/// One tool call inside a collapsed run.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub part_index: usize,
    pub status: ToolStatus,
    pub executed: bool,
    pub started: Option<f64>,
    pub completed: Option<f64>,
    /// The key argument the call row shows, such as a path or a command.
    pub detail: Option<String>,
    /// The files a write, edit or patch changed.
    pub files: Vec<FileChange>,
    /// The call's text output, collapsed to its first lines by the renderer.
    pub output: Option<String>,
    /// The failure message of a call that errored.
    pub error: Option<String>,
    /// What the tool reported about its result. A fact it did not report, as
    /// in an old event, stays unknown.
    pub facts: plasma_protocol::ToolOutputMetadata,
}

/// Adjacent tool calls, rendered as one line.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolRunBlock {
    pub calls: Vec<ToolCall>,
    pub live: bool,
    pub complete: bool,
    pub started: Option<f64>,
    pub completed: Option<f64>,
}

impl ToolRunBlock {
    pub fn count(&self) -> usize {
        self.calls.len()
    }

    /// Unique call names in first-seen order.
    pub fn kinds(&self) -> Vec<&str> {
        let mut kinds: Vec<&str> = Vec::new();
        for call in &self.calls {
            if kinds.contains(&call.name.as_str()) {
                continue;
            }
            kinds.push(&call.name);
        }
        kinds
    }

    pub fn duration(&self) -> Option<f64> {
        match (self.started, self.completed) {
            (Some(started), Some(completed)) => Some(completed - started),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockKind {
    User {
        text: String,
    },
    Text {
        text: String,
        streaming: bool,
    },
    Reasoning {
        text: String,
        streaming: bool,
    },
    ToolRun(ToolRunBlock),
    Notice {
        text: String,
    },
    /// A turn that ended in a provider or runtime error: the message the user has to read to
    /// know why no answer arrived. Rendered in the failed tone, never as a quiet notice.
    Failed {
        text: String,
    },
    /// A system or synthetic message the model also reads: markdown.
    System {
        text: String,
    },
    /// A background task's completion: one line, with its result behind a
    /// click.
    TaskNote {
        text: String,
        status: TaskStatus,
        body: String,
    },
    Rejected {
        text: String,
        reason: String,
        retry_id: String,
    },
    Compaction {
        status: CompactionState,
        summary: Option<String>,
    },
    /// Text plasma added to the conversation on its own, such as a reminder
    /// that a file changed on disk: one line, its text behind a click.
    Injection {
        text: String,
        body: String,
    },
    /// A skill's expansion: `skill(name)` on one line, its text behind a
    /// click.
    Skill {
        name: String,
        body: String,
    },
    McpFailed {
        server: String,
        reason: String,
    },
    Other {
        kind: String,
    },
}

/// One stable unit of transcript output.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub id: BlockId,
    pub kind: BlockKind,
    pub complete: bool,
    /// The revision of the message the block came from.
    pub version: u64,
}

/// The recent history a startup or session switch writes to scrollback.
#[derive(Debug, Clone)]
pub struct Emission {
    pub session_id: String,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Default)]
struct SessionBlockCache {
    raw: [OnceLock<Vec<Arc<Block>>>; 2],
    grouped: [OnceLock<Vec<Arc<Block>>>; 2],
    held: [OnceLock<Vec<Arc<Block>>>; 2],
    grouped_held: [OnceLock<Vec<Arc<Block>>>; 2],
}

impl SessionBlockCache {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone, Default)]
struct SessionTranscript {
    messages: Vec<TranscriptMessage>,
    holds: u32,
    /// Whether a full message page has arrived for this session.
    loaded: bool,
    /// The server cursor for the next older page, when one is known.
    cursor: Option<String>,
    /// Prompts this client admitted that no message page has shown yet. A page
    /// read before the delivery must not drop them.
    admitted: BTreeSet<String>,
    /// Admitted prompts the kernel has not delivered yet. They stay below every
    /// other new message so a queued prompt is never buried by agent notices.
    undelivered: BTreeSet<String>,
    /// Deliveries that arrived before this client's admission was recorded.
    delivered: BTreeSet<String>,
    hidden: BTreeSet<String>,
    cache: Arc<SessionBlockCache>,
}

impl SessionTranscript {
    fn pending(&self, message: &TranscriptMessage) -> bool {
        matches!(message.kind, MessageKind::User { .. })
            && (message.local || self.undelivered.contains(&message.id))
    }

    fn invalidate_cache(&mut self) {
        if let Some(cache) = Arc::get_mut(&mut self.cache) {
            cache.clear();
        } else {
            self.cache = Arc::default();
        }
    }

    /// Incrementally update cached block projections when only the last
    /// message changed, avoiding a full-session rebuild on every streamed delta.
    fn update_tail_cache(&mut self, tail_index: usize) {
        if tail_index + 1 != self.messages.len() {
            self.invalidate_cache();
            return;
        }
        let Some(message) = self.messages.get(tail_index) else {
            self.invalidate_cache();
            return;
        };
        if self.hidden.contains(&message.id) {
            self.invalidate_cache();
            return;
        }
        let Some(cache) = Arc::get_mut(&mut self.cache) else {
            self.cache = Arc::default();
            return;
        };
        for reasoning_visible in [false, true] {
            let idx = usize::from(reasoning_visible);
            let raw_has = cache.raw[idx].get().is_some();
            let grouped_has = cache.grouped[idx].get().is_some();
            let held_has = cache.held[idx].get().is_some();
            let grouped_held_has = cache.grouped_held[idx].get().is_some();
            if !raw_has && !grouped_has && !held_has && !grouped_held_has {
                continue;
            }
            let tail_blocks: Vec<Arc<Block>> = message_blocks(message, reasoning_visible)
                .into_iter()
                .map(Arc::new)
                .collect();
            if let Some(raw) = cache.raw[idx].get_mut() {
                while raw.last().is_some_and(|b| b.id.message_id == message.id) {
                    raw.pop();
                }
                raw.extend(tail_blocks.iter().cloned());
            }
            if let Some(grouped) = cache.grouped[idx].get_mut() {
                while grouped
                    .last()
                    .is_some_and(|b| b.id.message_id == message.id)
                {
                    grouped.pop();
                }
                let prev_is_tool = grouped
                    .last()
                    .is_some_and(|b| matches!(b.kind, BlockKind::ToolRun(_)));
                if prev_is_tool {
                    cache.grouped[idx] = OnceLock::new();
                } else {
                    grouped.extend(group_tools(tail_blocks.clone()));
                }
            }
            if let Some(held) = cache.held[idx].get_mut() {
                while held.last().is_some_and(|b| b.id.message_id == message.id) {
                    held.pop();
                }
                held.extend(hold(tail_blocks.clone()));
            }
            if let Some(grouped_held) = cache.grouped_held[idx].get_mut() {
                while grouped_held
                    .last()
                    .is_some_and(|b| b.id.message_id == message.id)
                {
                    grouped_held.pop();
                }
                let prev_is_tool = grouped_held
                    .last()
                    .is_some_and(|b| matches!(b.kind, BlockKind::ToolRun(_)));
                if prev_is_tool {
                    cache.grouped_held[idx] = OnceLock::new();
                } else {
                    grouped_held.extend(hold(group_tools(tail_blocks)));
                }
            }
        }
    }
}

/// Every retained session transcript.
#[derive(Debug, Clone)]
pub struct Transcript {
    sessions: BTreeMap<String, SessionTranscript>,
    window: usize,
    page_size: usize,
    next_local: u64,
    next_revision: u64,
    blocks: BlockCache,
}

/// The blocks each message projected to, by session, then by whether
/// reasoning shows, then by message ID, with the revision they were built
/// at. Only changed messages are projected again when a session's cache
/// invalidates, so tool output is not joined and parsed per frame.
#[derive(Default)]
struct BlockCache(std::sync::Mutex<BlockMap>);

type BlockMap = HashMap<String, [HashMap<String, (u64, Vec<Arc<Block>>)>; 2]>;

/// How a view reshapes the cached blocks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Tool runs of one answer joined into one.
    Grouped,
    /// Every block incomplete, so none is committed yet.
    Held,
    /// Tool runs joined and every block held incomplete.
    GroupedHeld,
}

impl Clone for BlockCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl fmt::Debug for BlockCache {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("BlockCache")
    }
}

impl Default for Transcript {
    fn default() -> Self {
        Self::new()
    }
}

impl Transcript {
    pub fn new() -> Self {
        Self {
            sessions: BTreeMap::new(),
            window: MESSAGE_WINDOW,
            page_size: PAGE_SIZE,
            next_local: 0,
            next_revision: 0,
            blocks: BlockCache::default(),
        }
    }

    /// Start keeping this session's transcript.
    pub fn ensure(&mut self, session_id: &str) {
        self.sessions.entry(session_id.to_string()).or_default();
    }

    /// Drop every session transcript, and its cached blocks, that `keep`
    /// rejects.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.sessions.retain(|session_id, _| keep(session_id));
        let mut cache = match self.blocks.0.lock() {
            Ok(cache) => cache,
            Err(poisoned) => poisoned.into_inner(),
        };
        cache.retain(|session_id, _| keep(session_id));
    }

    /// Whether live events for this session have a transcript to target.
    pub fn has_session(&self, session_id: &str) -> bool {
        self.sessions.contains_key(session_id)
    }

    /// Whether a full message page has arrived for this session. The initial
    /// scrollback emission waits for this so it never prints a partial list.
    pub fn is_loaded(&self, session_id: &str) -> bool {
        self.sessions
            .get(session_id)
            .is_some_and(|session| session.loaded)
    }

    pub fn messages(&self, session_id: &str) -> &[TranscriptMessage] {
        self.sessions
            .get(session_id)
            .map_or(&[], |session| session.messages.as_slice())
    }

    pub fn message(&self, session_id: &str, message_id: &str) -> Option<&TranscriptMessage> {
        self.messages(session_id)
            .iter()
            .find(|message| message.id == message_id)
    }

    pub fn len(&self, session_id: &str) -> usize {
        self.messages(session_id).len()
    }

    pub fn is_empty(&self, session_id: &str) -> bool {
        self.len(session_id) == 0
    }

    pub fn holds(&self, session_id: &str) -> u32 {
        self.sessions
            .get(session_id)
            .map_or(0, |session| session.holds)
    }

    /// Hold the retained range, for example while the operator reads an older
    /// page.
    pub(crate) fn hold(&mut self, session_id: &str) {
        let session = self.sessions.entry(session_id.to_string()).or_default();
        session.holds = session.holds.saturating_add(1);
    }

    /// Release one hold.
    pub(crate) fn release(&mut self, session_id: &str) {
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.holds = session.holds.saturating_sub(1);
        }
    }

    /// Insert a message, replacing one with the same ID.
    pub fn upsert(&mut self, session_id: &str, mut message: TranscriptMessage) {
        message.revision = self.bump();
        let session = self.sessions.entry(session_id.to_string()).or_default();
        match session
            .messages
            .iter()
            .rposition(|existing| existing.id == message.id)
        {
            Some(index) => session.messages[index] = message,
            None if session.pending(&message) => session.messages.push(message),
            None => {
                let tail = session
                    .messages
                    .iter()
                    .rev()
                    .take_while(|existing| session.pending(existing))
                    .count();
                let at = session.messages.len() - tail;
                session.messages.insert(at, message);
            }
        }
        session.invalidate_cache();
    }

    /// Insert a prompt this client admitted. It is kept across page reloads
    /// until a page contains it.
    pub fn admit(&mut self, session_id: &str, message: TranscriptMessage) {
        let session = self.sessions.entry(session_id.to_string()).or_default();
        session.admitted.insert(message.id.clone());
        if !session.delivered.remove(&message.id) {
            session.undelivered.insert(message.id.clone());
        }
        self.upsert(session_id, message);
    }

    /// Keep a pending prompt's history slot without projecting it yet.
    pub(crate) fn hide(&mut self, session_id: &str, message_id: &str) {
        let session = self.sessions.entry(session_id.to_string()).or_default();
        if session.hidden.insert(message_id.to_string()) {
            session.invalidate_cache();
        }
    }

    /// The kernel delivered a prompt: it stops being pinned below new messages.
    pub fn delivered(&mut self, session_id: &str, message_id: &str) {
        let session = self.sessions.entry(session_id.to_string()).or_default();
        if session.hidden.remove(message_id) {
            session.invalidate_cache();
        }
        let shown = session
            .messages
            .iter()
            .any(|message| message.id == message_id);
        if !session.undelivered.remove(message_id) && !shown {
            session.delivered.insert(message_id.to_string());
        }
    }

    /// Move a delivered prompt in front of the message it was delivered to, so
    /// a steer that arrives after its answer began still reads before it.
    pub fn place_before(&mut self, session_id: &str, message_id: &str, anchor: &str) {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        let find = |id: &str| session.messages.iter().position(|m| m.id == id);
        let (Some(from), Some(to)) = (find(message_id), find(anchor)) else {
            return;
        };
        if from < to {
            return;
        }
        let message = session.messages.remove(from);
        session.messages.insert(to, message);
        session.invalidate_cache();
    }

    /// Stop keeping an admitted prompt that will never be delivered.
    pub fn forget_admitted(&mut self, session_id: &str, message_id: &str) {
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.admitted.remove(message_id);
        }
    }

    /// Replace the projected server range, keeping live assistants, client-only
    /// rows and admitted prompts the page does not contain yet, each placed by
    /// its `created` time.
    pub fn replace_messages(
        &mut self,
        session_id: &str,
        mut messages: Vec<TranscriptMessage>,
        cursor: Option<&str>,
        position: u64,
    ) {
        for message in &mut messages {
            message.revision = self.bump();
        }
        {
            let session = self.sessions.entry(session_id.to_string()).or_default();
            for message in &mut messages {
                if let MessageKind::Assistant(incoming) = &mut message.kind
                    && let Some(existing) = session.messages.iter().find(|m| m.id == message.id)
                    && let MessageKind::Assistant(live) = &existing.kind
                {
                    for (index, part) in live.content.iter().enumerate() {
                        if !matches!(part, AssistantPart::Tool(_))
                            && (incoming.completed.is_some() || incoming.finish.is_some())
                        {
                            continue;
                        }
                        let matching =
                            incoming
                                .content
                                .iter()
                                .position(|candidate| match (part, candidate) {
                                    (AssistantPart::Text(a), AssistantPart::Text(b)) => {
                                        a.ordinal == b.ordinal
                                    }
                                    (AssistantPart::Reasoning(a), AssistantPart::Reasoning(b)) => {
                                        a.ordinal == b.ordinal
                                    }
                                    (AssistantPart::Tool(a), AssistantPart::Tool(b)) => {
                                        a.id == b.id
                                    }
                                    _ => false,
                                });
                        if let Some(at) = matching {
                            let keep_live = match (part, &incoming.content[at]) {
                                (AssistantPart::Tool(live), AssistantPart::Tool(loaded)) => {
                                    let live_state = (
                                        matches!(
                                            live.status,
                                            ToolStatus::Completed | ToolStatus::Error
                                        ),
                                        live.status != ToolStatus::Streaming,
                                    );
                                    let loaded_state = (
                                        matches!(
                                            loaded.status,
                                            ToolStatus::Completed | ToolStatus::Error
                                        ),
                                        loaded.status != ToolStatus::Streaming,
                                    );
                                    live_state > loaded_state
                                        || (live_state == loaded_state
                                            && existing.revision > position)
                                }
                                (AssistantPart::Reasoning(_), AssistantPart::Reasoning(loaded)) => {
                                    !loaded.text.is_empty()
                                }
                                _ => true,
                            };
                            if keep_live {
                                incoming.content[at] = part.clone();
                            }
                        } else if !matches!(part, AssistantPart::Tool(_))
                            || existing.revision > position
                            || (incoming.completed.is_none() && incoming.finish.is_none())
                        {
                            incoming
                                .content
                                .insert(index.min(incoming.content.len()), part.clone());
                        }
                    }
                    incoming.streamed = live.streamed.or(incoming.streamed);
                    if incoming.completed.is_none()
                        && incoming.finish.is_none()
                        && (live.completed.is_some() || live.finish.is_some())
                    {
                        incoming.completed = live.completed;
                        incoming.finish = live.finish;
                        incoming.cost = live.cost;
                        incoming.tokens = live.tokens.clone();
                        incoming.error = live.error.clone();
                        incoming.retry = live.retry.clone();
                    }
                }
            }
            let admitted = &mut session.admitted;
            admitted.retain(|id| !messages.iter().any(|message| &message.id == id));
            session
                .undelivered
                .retain(|id| !messages.iter().any(|message| &message.id == id));
            let local: Vec<TranscriptMessage> = session
                .messages
                .iter()
                .filter(|message| {
                    message.local
                        || (message.revision > position
                            && matches!(message.kind, MessageKind::Assistant(_)))
                        || admitted.contains(&message.id)
                        || session.hidden.contains(&message.id)
                        || matches!(&message.kind, MessageKind::Assistant(assistant) if assistant.completed.is_none() && assistant.finish.is_none())
                })
                .cloned()
                .collect();
            session.messages = messages;
            for message in local {
                if session
                    .messages
                    .iter()
                    .any(|existing| existing.id == message.id)
                {
                    continue;
                }
                if session.pending(&message) {
                    session.messages.push(message);
                    continue;
                }
                let index = session
                    .messages
                    .iter()
                    .position(|existing| existing.created > message.created)
                    .unwrap_or(session.messages.len());
                session.messages.insert(index, message);
            }
            session.cursor = cursor.map(ToString::to_string);
            session.loaded = true;
            session.invalidate_cache();
        }
    }

    /// Prepend one older page, keeping message order and client-only rows.
    pub fn prepend_messages(
        &mut self,
        session_id: &str,
        mut messages: Vec<TranscriptMessage>,
        cursor: Option<&str>,
    ) {
        for message in &mut messages {
            message.revision = self.bump();
        }
        {
            let session = self.sessions.entry(session_id.to_string()).or_default();
            let mut merged: Vec<TranscriptMessage> = messages
                .into_iter()
                .filter(|message| {
                    !session
                        .messages
                        .iter()
                        .any(|existing| existing.id == message.id)
                })
                .collect();
            merged.append(&mut session.messages);
            session.messages = merged;
            session.cursor = cursor.map(ToString::to_string);
            session.invalidate_cache();
        }
    }

    /// The cursor for the next older page, if the server supplied one.
    pub fn cursor(&self, session_id: &str) -> Option<&str> {
        self.sessions
            .get(session_id)
            .and_then(|session| session.cursor.as_deref())
    }

    pub fn remove(&mut self, session_id: &str, message_id: &str) -> Option<TranscriptMessage> {
        let session = self.sessions.get_mut(session_id)?;
        let unhid = session.hidden.remove(message_id);
        session.admitted.remove(message_id);
        session.undelivered.remove(message_id);
        session.delivered.remove(message_id);
        let removed = session
            .messages
            .iter()
            .position(|message| message.id == message_id)
            .map(|index| session.messages.remove(index));
        if unhid || removed.is_some() {
            session.invalidate_cache();
        }
        removed
    }

    pub(crate) fn skill_load(
        &mut self,
        session_id: &str,
        event_id: &str,
        created: f64,
        name: &str,
        status: SkillLoadStatus,
    ) {
        // A session runs one slash command at a time. Update only the pending
        // row, so another invocation of the same skill gets its own row.
        let pending = (status != SkillLoadStatus::Loading)
            .then(|| {
                self.messages(session_id).iter().rev().find(|message| {
                    matches!(&message.kind, MessageKind::SkillLoad {
                        name: pending_name,
                        status: SkillLoadStatus::Loading,
                    } if pending_name == name)
                })
            })
            .flatten();
        self.upsert(
            session_id,
            TranscriptMessage {
                id: pending.map_or_else(|| format!("skill-load:{event_id}"), |row| row.id.clone()),
                created: pending.map_or(created, |row| row.created),
                kind: MessageKind::SkillLoad {
                    name: name.to_string(),
                    status,
                },
                local: true,
                revision: 0,
            },
        );
    }

    /// An idle session loads no skill: a row still `Loading` lost its end
    /// event (a restart or a dropped stream) and shows as failed.
    pub(crate) fn settle_skill_loads(&mut self, session_id: &str) {
        let stale: Vec<(String, f64, String)> = self
            .messages(session_id)
            .iter()
            .filter_map(|m| match &m.kind {
                MessageKind::SkillLoad {
                    name,
                    status: SkillLoadStatus::Loading,
                } => Some((m.id.clone(), m.created, name.clone())),
                _ => None,
            })
            .collect();
        for (id, created, name) in stale {
            self.upsert(
                session_id,
                TranscriptMessage {
                    id,
                    created,
                    kind: MessageKind::SkillLoad {
                        name,
                        status: SkillLoadStatus::Failed,
                    },
                    local: true,
                    revision: 0,
                },
            );
        }
    }

    /// Append a client notice and return its stable local ID.
    pub fn append_notice(&mut self, session_id: &str, created: f64, text: &str) -> String {
        let id = self.local_id("notice");
        self.upsert(
            session_id,
            TranscriptMessage {
                id: id.clone(),
                created,
                kind: MessageKind::Notice {
                    text: text.to_string(),
                },
                local: true,
                revision: 0,
            },
        );
        id
    }

    /// Notes that an MCP server failed to start; a server already noted in
    /// this session is not noted again.
    pub fn mcp_failed(&mut self, session_id: &str, created: f64, server: &str, reason: &str) {
        if let Some(session) = self.sessions.get(session_id)
            && session
                .messages
                .iter()
                .any(|m| matches!(&m.kind, MessageKind::McpFailed { server: s, .. } if s == server))
        {
            return;
        }
        let id = self.local_id("mcpfail");
        self.upsert(
            session_id,
            TranscriptMessage {
                id,
                created,
                kind: MessageKind::McpFailed {
                    server: server.to_string(),
                    reason: reason.to_string(),
                },
                local: true,
                revision: 0,
            },
        );
    }

    /// Append a rejection line and return its stable local ID.
    pub fn append_rejection(
        &mut self,
        session_id: &str,
        created: f64,
        text: &str,
        reason: &str,
        files: Vec<crate::AttachedFile>,
        prompt_id: String,
    ) -> String {
        let id = self.local_id("rejected");
        self.upsert(
            session_id,
            TranscriptMessage {
                id: id.clone(),
                created,
                kind: MessageKind::Rejected {
                    text: text.to_string(),
                    reason: reason.to_string(),
                    retry_id: id.clone(),
                    files,
                    prompt_id,
                },
                local: true,
                revision: 0,
            },
        );
        id
    }

    pub fn revision(&self) -> u64 {
        self.next_revision
    }

    fn bump(&mut self) -> u64 {
        self.next_revision = self.next_revision.saturating_add(1);
        self.next_revision
    }

    fn local_id(&mut self, prefix: &str) -> String {
        self.next_local = self.next_local.saturating_add(1);
        format!("{prefix}-{}", self.next_local)
    }

    /// Apply an update to an assistant message, creating it on first sight.
    pub fn with_assistant<F>(&mut self, session_id: &str, message_id: &str, created: f64, apply: F)
    where
        F: FnOnce(&mut Assistant),
    {
        let revision = self.bump();
        {
            let session = self.sessions.entry(session_id.to_string()).or_default();
            let index = match session
                .messages
                .iter()
                .rposition(|message| message.id == message_id)
            {
                Some(index) => {
                    let message = &mut session.messages[index];
                    if !matches!(message.kind, MessageKind::Assistant(_)) {
                        message.created = created;
                        message.kind = MessageKind::Assistant(Box::new(Assistant::new(created)));
                    }
                    if let MessageKind::Assistant(assistant) = &mut message.kind {
                        apply(assistant);
                    }
                    message.revision = revision;
                    index
                }
                None => {
                    let mut assistant = Assistant::new(created);
                    apply(&mut assistant);
                    let tail = session
                        .messages
                        .iter()
                        .rev()
                        .take_while(|existing| session.pending(existing))
                        .count();
                    let at = session.messages.len() - tail;
                    session.messages.insert(
                        at,
                        TranscriptMessage {
                            id: message_id.to_string(),
                            created,
                            kind: MessageKind::Assistant(Box::new(assistant)),
                            local: false,
                            revision,
                        },
                    );
                    if tail > 0 {
                        session.invalidate_cache();
                        return;
                    }
                    at
                }
            };
            session.update_tail_cache(index);
        }
    }

    /// Apply an update only when the assistant message is already retained.
    /// Late or stale streaming events that target a trimmed or unknown message
    /// are dropped instead of creating a phantom turn.
    pub fn edit_assistant<F>(&mut self, session_id: &str, message_id: &str, apply: F)
    where
        F: FnOnce(&mut Assistant),
    {
        let revision = self.bump();
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        let Some(index) = session
            .messages
            .iter()
            .rposition(|message| message.id == message_id)
        else {
            return;
        };
        if let MessageKind::Assistant(assistant) = &mut session.messages[index].kind {
            apply(assistant);
            session.messages[index].revision = revision;
            session.update_tail_cache(index);
        }
    }

    /// Close the previous open assistant when a new step starts.
    pub fn close_active_assistant(&mut self, session_id: &str, except_id: &str, created: f64) {
        let revision = self.bump();
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        let target = session.messages.iter_mut().rev().find(|message| {
            message.id != except_id
                && matches!(&message.kind, MessageKind::Assistant(assistant) if assistant.completed.is_none())
        });
        let Some(message) = target else {
            return;
        };
        if let MessageKind::Assistant(assistant) = &mut message.kind {
            assistant.close(created);
            message.revision = revision;
            session.invalidate_cache();
        }
    }

    /// Drop a scheduled retry once the execution settles.
    pub fn clear_active_retry(&mut self, session_id: &str) {
        let revision = self.bump();
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        let target = session
            .messages
            .iter_mut()
            .rev()
            .find(|message| matches!(&message.kind, MessageKind::Assistant(_)));
        let Some(message) = target else {
            return;
        };
        if let MessageKind::Assistant(assistant) = &mut message.kind {
            assistant.retry = None;
            message.revision = revision;
            session.invalidate_cache();
        }
    }

    /// Settle any open streaming or running tools when a step fails or an
    /// execution terminates without individual `session.tool.failed` events.
    pub fn settle_open_tools(&mut self, session_id: &str, completed: f64, error: &StructuredError) {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        let revision = self.next_revision.saturating_add(1);
        let mut changed = false;
        for message in &mut session.messages {
            let MessageKind::Assistant(assistant) = &mut message.kind else {
                continue;
            };
            if assistant.settle_open_tools(completed, error) {
                message.revision = revision;
                changed = true;
            }
        }
        if changed {
            session.invalidate_cache();
            self.bump();
        }
    }

    /// A 20-message page counted from the newest retained message: index `0`
    /// is the newest page, index `1` the page before it.
    pub fn page(&self, session_id: &str, index: usize) -> Vec<&TranscriptMessage> {
        let Some(session) = self.sessions.get(session_id) else {
            return Vec::new();
        };
        let end = session
            .messages
            .len()
            .saturating_sub(index.saturating_mul(self.page_size));
        let start = end.saturating_sub(self.page_size);
        session
            .messages
            .get(start..end)
            .map_or_else(Vec::new, |page| page.iter().collect())
    }

    pub fn page_size(&self) -> usize {
        self.page_size
    }

    pub fn window(&self) -> usize {
        self.window
    }

    fn raw_blocks<'a>(
        &self,
        session: &'a SessionTranscript,
        session_id: &str,
        reasoning_visible: bool,
    ) -> &'a Vec<Arc<Block>> {
        session.cache.raw[usize::from(reasoning_visible)].get_or_init(|| {
            let messages = &session.messages;
            let mut cache = match self.blocks.0.lock() {
                Ok(cache) => cache,
                Err(poisoned) => poisoned.into_inner(),
            };
            let cached = &mut cache.entry(session_id.to_string()).or_default()
                [usize::from(reasoning_visible)];
            let mut blocks = Vec::with_capacity(messages.len());
            for message in messages {
                if session.hidden.contains(&message.id) {
                    continue;
                }
                match cached.get(&message.id) {
                    Some((revision, projected)) if *revision == message.revision => {
                        blocks.extend(projected.iter().cloned());
                    }
                    _ => {
                        let projected: Vec<Arc<Block>> = message_blocks(message, reasoning_visible)
                            .into_iter()
                            .map(Arc::new)
                            .collect();
                        blocks.extend(projected.iter().cloned());
                        cached.insert(message.id.clone(), (message.revision, projected));
                    }
                }
            }
            if cached.len() > messages.len().saturating_mul(2) {
                let live: BTreeSet<&str> =
                    messages.iter().map(|message| message.id.as_str()).collect();
                cached.retain(|id, _| live.contains(id.as_str()));
            }
            blocks
        })
    }

    /// Render blocks for a retained range. Each block is shared with the
    /// per-session cache, so repeated reads copy only pointers when nothing
    /// in the session changed.
    pub fn blocks(&self, session_id: &str, reasoning_visible: bool) -> Vec<Arc<Block>> {
        let Some(session) = self.sessions.get(session_id) else {
            return Vec::new();
        };
        self.raw_blocks(session, session_id, reasoning_visible)
            .clone()
    }

    /// [`Self::blocks`] reshaped. Memoized per session and shape until that
    /// session mutates, so a frame does not re-scan or re-group blocks.
    pub(crate) fn shaped_blocks(
        &self,
        session_id: &str,
        reasoning_visible: bool,
        shape: Shape,
    ) -> Vec<Arc<Block>> {
        let Some(session) = self.sessions.get(session_id) else {
            return Vec::new();
        };
        let idx = usize::from(reasoning_visible);
        let slot = match shape {
            Shape::Grouped => &session.cache.grouped[idx],
            Shape::Held => &session.cache.held[idx],
            Shape::GroupedHeld => &session.cache.grouped_held[idx],
        };
        slot.get_or_init(|| {
            let raw = self
                .raw_blocks(session, session_id, reasoning_visible)
                .clone();
            match shape {
                Shape::Grouped => group_tools(raw),
                Shape::Held => hold(raw),
                Shape::GroupedHeld => hold(group_tools(raw)),
            }
        })
        .clone()
    }

    /// The startup/session-switch page: every retained message.
    pub fn emit_recent(&self, session_id: &str, reasoning_visible: bool) -> Emission {
        let Some(session) = self.sessions.get(session_id) else {
            return Emission {
                session_id: session_id.to_string(),
                blocks: Vec::new(),
            };
        };
        Emission {
            session_id: session_id.to_string(),
            blocks: session
                .messages
                .iter()
                .filter(|message| !session.hidden.contains(&message.id))
                .flat_map(|message| message_blocks(message, reasoning_visible))
                .collect(),
        }
    }
}

fn is_user_shell_run(run: &ToolRunBlock) -> bool {
    run.calls.iter().any(|call| call.id.starts_with("shell_"))
}

/// Joins tool runs that follow each other across the steps of one answer,
/// with nothing shown between them, into one run under the first one's id.
/// Operator `!` shell commands (`shell_*`) always stay separate runs.
pub fn group_tools(blocks: Vec<Arc<Block>>) -> Vec<Arc<Block>> {
    let mut out: Vec<Arc<Block>> = Vec::with_capacity(blocks.len());
    let mut run: Option<Block> = None;
    for block in blocks {
        if let (Some(run), BlockKind::ToolRun(next)) = (run.as_mut(), &block.kind)
            && !is_user_shell_run(next)
        {
            join(run, &block, next);
            continue;
        }
        out.extend(run.take().map(Arc::new));
        let BlockKind::ToolRun(next) = &block.kind else {
            out.push(block);
            continue;
        };
        if is_user_shell_run(next) {
            out.push(block);
            continue;
        }
        match out.pop() {
            Some(prev)
                if matches!(&prev.kind, BlockKind::ToolRun(p) if !is_user_shell_run(p)) =>
            {
                let mut first = Arc::unwrap_or_clone(prev);
                join(&mut first, &block, next);
                run = Some(first);
            }
            Some(prev) => {
                out.push(prev);
                out.push(block);
            }
            None => out.push(block),
        }
    }
    out.extend(run.map(Arc::new));
    out
}

fn hold(mut blocks: Vec<Arc<Block>>) -> Vec<Arc<Block>> {
    for block in &mut blocks {
        if block.complete {
            Arc::make_mut(block).complete = false;
        }
    }
    blocks
}

fn join(run: &mut Block, block: &Block, next: &ToolRunBlock) {
    if let BlockKind::ToolRun(prev) = &mut run.kind {
        prev.calls.extend(next.calls.iter().cloned());
        prev.live |= next.live;
        prev.complete &= next.complete;
        prev.started = prev.started.or(next.started);
        prev.completed = next.completed;
    }
    run.complete &= block.complete;
    run.version = run
        .version
        .wrapping_mul(1_000_003)
        .wrapping_add(block.version);
}

fn message_blocks(message: &TranscriptMessage, reasoning_visible: bool) -> Vec<Block> {
    let mut blocks = Vec::new();
    match &message.kind {
        MessageKind::User { text } => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: task_notification(text).map_or_else(
                || BlockKind::User { text: text.clone() },
                |text| BlockKind::System { text },
            ),
            complete: !message.local,
            version: message.revision,
        }),
        // The subagent block already owns a finished child's result.
        MessageKind::Synthetic {
            source: Some(source),
            ..
        } if source == "subagent" => {}
        MessageKind::System { text, .. } => {
            blocks.push(Block {
                id: BlockId::new(message.id.clone(), 0),
                kind: BlockKind::System { text: text.clone() },
                complete: !message.local,
                version: message.revision,
            });
        }
        MessageKind::Synthetic {
            text,
            description,
            source: Some(source),
            status,
        } if source == "task" => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::TaskNote {
                text: task_row(description.as_ref().unwrap_or(text)),
                status: status.unwrap_or(TaskStatus::Completed),
                body: text
                    .replace("<task-notification>", "")
                    .replace("</task-notification>", "")
                    .trim()
                    .to_string(),
            },
            complete: !message.local,
            version: message.revision,
        }),
        MessageKind::Synthetic {
            text,
            source: Some(source),
            ..
        } if source == "turn-failed" => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::Failed { text: text.clone() },
            complete: !message.local,
            version: message.revision,
        }),
        MessageKind::Synthetic {
            text,
            description,
            source: Some(source),
            ..
        } if source == "plasma" => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::Injection {
                text: human_note(description.as_ref().unwrap_or(text)),
                body: text.clone(),
            },
            complete: !message.local,
            version: message.revision,
        }),
        MessageKind::Synthetic {
            text, description, ..
        } => {
            blocks.push(Block {
                id: BlockId::new(message.id.clone(), 0),
                kind: BlockKind::System {
                    text: human_note(description.as_ref().unwrap_or(text)),
                },
                complete: !message.local,
                version: message.revision,
            });
        }
        MessageKind::Skill { name, text } => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::Skill {
                name: name.clone(),
                body: text.clone(),
            },
            complete: !message.local,
            version: message.revision,
        }),
        MessageKind::SkillLoad { name, status } => {
            let kind = match status {
                SkillLoadStatus::Loading => BlockKind::Notice {
                    text: format!("Loading skill /{name}"),
                },
                SkillLoadStatus::Loaded => BlockKind::Notice {
                    text: format!("Loaded skill /{name}"),
                },
                SkillLoadStatus::Failed => BlockKind::Failed {
                    text: format!("Failed to load skill /{name}"),
                },
                SkillLoadStatus::Canceled => BlockKind::Notice {
                    text: format!("Canceled loading skill /{name}"),
                },
            };
            blocks.push(Block {
                id: BlockId::new(message.id.clone(), 0),
                kind,
                complete: *status != SkillLoadStatus::Loading,
                version: message.revision,
            });
        }
        // A notice carries no interactive affordance: a rejected prompt, a
        // a shell echo or a connection line is final as soon as it exists.
        MessageKind::Notice { text } => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::Notice { text: text.clone() },
            complete: true,
            version: message.revision,
        }),
        MessageKind::Rejected {
            text,
            reason,
            retry_id,
            ..
        } => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::Rejected {
                text: text.clone(),
                reason: reason.clone(),
                retry_id: retry_id.clone(),
            },
            complete: true,
            version: message.revision,
        }),
        MessageKind::Compaction {
            status, summary, ..
        } => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::Compaction {
                status: *status,
                summary: summary.clone(),
            },
            complete: !matches!(status, CompactionState::Running),
            version: message.revision,
        }),
        MessageKind::McpFailed { server, reason } => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::McpFailed {
                server: server.clone(),
                reason: reason.clone(),
            },
            complete: true,
            version: message.revision,
        }),
        MessageKind::Other { kind } => blocks.push(Block {
            id: BlockId::new(message.id.clone(), 0),
            kind: BlockKind::Other { kind: kind.clone() },
            complete: true,
            version: message.revision,
        }),
        MessageKind::Idle { .. } => {}
        MessageKind::Assistant(assistant) => {
            blocks.extend(assistant_blocks(message, assistant, reasoning_visible));
        }
    }
    blocks
}

/// Prefix/suffix for wait-only shell tool details (no `command`, only `wait`).
const SHELL_WAIT_PREFIX: &str = "waiting up to ";
const SHELL_WAIT_SUFFIX: &str = "s for a background task";

/// Format a wait-only shell detail, e.g. `waiting up to 30s for a background task`.
pub fn shell_wait_detail(secs: u64) -> String {
    format!("{SHELL_WAIT_PREFIX}{secs}{SHELL_WAIT_SUFFIX}")
}

/// Whether `detail` is a formatted wait-only shell status rather than a command.
pub fn is_shell_wait_detail(detail: &str) -> bool {
    detail
        .strip_prefix(SHELL_WAIT_PREFIX)
        .and_then(|rest| rest.strip_suffix(SHELL_WAIT_SUFFIX))
        .is_some_and(|num| !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()))
}

/// The detail cell of a tool call: the key argument the header shows, such as
/// the file path, the command or the pattern. Input still streaming as JSON
/// text is scanned for the key so the row names its target before it parses.
pub fn tool_detail(tool: &ToolPart) -> Option<String> {
    if tool.name == "question" {
        return question_detail(tool);
    }
    if tool.name == "board" {
        return board_detail(tool);
    }
    if tool.name == "todo" {
        return todo_detail(tool);
    }
    if tool.name == "image" {
        return image_detail(tool);
    }
    if tool.name == "agent" {
        return agent_detail(tool);
    }
    if tool.name.starts_with("mcp__") {
        return match &tool.input {
            ToolInput::Ready(value) => json_summary(value),
            ToolInput::Streaming(text) => {
                Some(text.trim().to_string()).filter(|text| !text.is_empty())
            }
        };
    }
    if matches!(tool.name.as_str(), "shell" | "bash") {
        return shell_detail(tool);
    }
    let key = detail_key(&tool.name);
    let value = match &tool.input {
        ToolInput::Ready(value) => value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .or_else(|| value.get("description").and_then(serde_json::Value::as_str))
            .map(ToString::to_string)
            .or_else(|| {
                value.as_object().and_then(|fields| {
                    fields
                        .values()
                        .find_map(serde_json::Value::as_str)
                        .map(ToString::to_string)
                })
            })
            .or_else(|| json_summary(value)),
        ToolInput::Streaming(text) => partial_string(text, key),
    }?;
    if tool.name == "patch" {
        return patch_target(&value);
    }
    if tool.name == "execute" {
        return Some(code_calls(&value));
    }
    Some(value)
}

/// An input object as one line of JSON; `None` when it carries nothing.
fn json_summary(value: &serde_json::Value) -> Option<String> {
    let empty = match value {
        serde_json::Value::Null => true,
        serde_json::Value::Object(fields) => fields.is_empty(),
        _ => false,
    };
    (!empty).then(|| value.to_string())
}

fn wait_seconds(value: &serde_json::Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|secs| secs.is_finite() && *secs >= 0.0)
            .map(|secs| secs.round() as u64)
    })
}

fn shell_detail(tool: &ToolPart) -> Option<String> {
    match &tool.input {
        ToolInput::Ready(value) => {
            if let Some(cmd) = value
                .get("command")
                .and_then(serde_json::Value::as_str)
                .filter(|cmd| !cmd.trim().is_empty())
            {
                return Some(cmd.to_string());
            }
            if let Some(secs) = value.get("wait").and_then(wait_seconds) {
                return Some(shell_wait_detail(secs));
            }
            value
                .get("description")
                .and_then(serde_json::Value::as_str)
                .filter(|desc| !desc.trim().is_empty())
                .map(ToString::to_string)
        }
        ToolInput::Streaming(text) => partial_string(text, "command")
            .filter(|cmd| !cmd.trim().is_empty())
            .or_else(|| partial_u64(text, "wait").map(shell_wait_detail))
            .or_else(|| partial_string(text, "description").filter(|desc| !desc.trim().is_empty())),
    }
}

pub(crate) fn settle_streaming_input(name: &str, raw: &str) -> serde_json::Value {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
        && value.is_object()
    {
        return value;
    }
    let mut map = serde_json::Map::new();
    let key = detail_key(name);
    if let Some(val) = partial_string(raw, key) {
        map.insert(key.to_string(), serde_json::Value::String(val));
    } else if matches!(name, "shell" | "bash")
        && let Some(secs) = partial_u64(raw, "wait")
    {
        map.insert("wait".to_string(), serde_json::Value::from(secs));
    }
    serde_json::Value::Object(map)
}

fn span_detail(tool: &ToolPart) -> Option<String> {
    let path = tool_detail(tool)?;
    let ToolInput::Ready(input) = &tool.input else {
        return Some(path);
    };
    match tool.name.as_str() {
        "read" => {
            let nums = tool_output(tool)
                .map(|out| {
                    out.lines()
                        .filter_map(|l| l.split_once('\t')?.0.parse::<usize>().ok())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            match (nums.first(), nums.last()) {
                (Some(a), Some(b)) if a == b => Some(format!("{path}:{a}")),
                (Some(a), Some(b)) => Some(format!("{path}:{a}-{b}")),
                _ => Some(path),
            }
        }
        "write" => {
            let n = input
                .get("content")
                .and_then(serde_json::Value::as_str)?
                .lines()
                .count();
            Some(if n == 0 {
                path
            } else {
                format!("{path}:1-{n}")
            })
        }
        _ => Some(path),
    }
}

/// A question call's answers by header, such as `Plan: Large; Scope: All`;
/// the questions it asks while no answer has arrived.
fn question_detail(tool: &ToolPart) -> Option<String> {
    let ToolInput::Ready(input) = &tool.input else {
        return None;
    };
    let questions = input.get("questions")?.as_array()?;
    let answers = tool
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("answers"))
        .and_then(serde_json::Value::as_array);
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string)
    };
    let parts: Vec<String> = questions
        .iter()
        .enumerate()
        .filter_map(|(index, question)| {
            let Some(answers) = answers else {
                return text(question, "header").or_else(|| text(question, "question"));
            };
            let picked = answers
                .get(index)?
                .as_array()?
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if picked.is_empty() {
                return None;
            }
            Some(match text(question, "header") {
                Some(header) => format!("{header}: {picked}"),
                None => picked,
            })
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// What a code-mode script calls, such as `git.status, fs.read`; its
/// first line when it calls no tool.
fn code_calls(code: &str) -> String {
    let ident = |text: &str| -> String {
        text.chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect()
    };
    let calls = code
        .split("tools.")
        .skip(1)
        .fold(Vec::new(), |mut calls: Vec<String>, rest| {
            let namespace = ident(rest);
            let after = &rest[namespace.len()..];
            let tool = match (after.strip_prefix('.'), after.strip_prefix("[\"")) {
                (Some(dotted), _) => ident(dotted),
                (_, Some(quoted)) => quoted.chars().take_while(|ch| *ch != '"').collect(),
                _ => String::new(),
            };
            let call = [namespace, tool]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(".");
            if !call.is_empty() && !calls.contains(&call) {
                calls.push(call);
            }
            calls
        });
    if calls.is_empty() {
        return code
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .to_string();
    }
    calls.join(", ")
}

/// A background agent's completion arrives as a `<task-notification>` user
/// prompt; it shows as its one-line summary, not as something the user typed.
/// How the tasks a `task` message covers ended: failed if any failed, timed
/// out if any did, cancelled if all were, otherwise completed.
pub(crate) fn task_status(metadata: &serde_json::Value) -> Option<TaskStatus> {
    let list = metadata.get("tasks")?.as_array()?;
    let has = |s: &str| {
        list.iter()
            .any(|t| t.get("status").and_then(serde_json::Value::as_str) == Some(s))
    };
    Some(if has("failed") {
        TaskStatus::Failed
    } else if has("timed_out") {
        TaskStatus::TimedOut
    } else if !list.is_empty()
        && list
            .iter()
            .all(|t| t.get("status").and_then(serde_json::Value::as_str) == Some("cancelled"))
    {
        TaskStatus::Cancelled
    } else if has("paused") {
        TaskStatus::Waiting
    } else {
        TaskStatus::Completed
    })
}

const STATES: [&str; 6] = [
    "finished",
    "completed",
    "failed",
    "cancelled",
    "timed_out",
    "paused",
];

/// A task note's one row as `label · state`, from its description
/// (`task <title> finished`) or the model-facing text (`task <id> "<title>"
/// completed`); anything else is left as it is.
pub(crate) fn task_row(text: &str) -> String {
    let text = text.trim();
    let first = text
        .strip_prefix("<task-notification>")
        .unwrap_or(text)
        .trim_start()
        .lines()
        .next()
        .unwrap_or_default();
    let Some(rest) = first.strip_prefix("task ") else {
        return human_note(text);
    };
    let rest = match rest.split_once(' ') {
        Some((id, tail)) if id.starts_with("task_") => tail,
        _ => rest,
    };
    let Some((label, state)) = rest.trim().rsplit_once(' ') else {
        return rest.to_string();
    };
    if !STATES.contains(&state) {
        return rest.to_string();
    }
    let label = label.trim().trim_matches('"');
    let state = if state == "completed" {
        "finished"
    } else {
        state
    };
    format!("{label} \u{b7} {state}")
}

/// What a note the model reads says, as the row a user reads.
pub(crate) fn human_note(text: &str) -> String {
    let t = text.trim();
    let running = |title: &str| format!("{title} \u{b7} running in background");
    if let Some(rest) = t.strip_prefix("Task ")
        && let Some((_, rest)) = rest.split_once(" (\"")
        && let Some((title, _)) = rest.split_once("\") is still running in the background")
    {
        return running(title);
    }
    if let Some(rest) = t.strip_prefix("Started \"")
        && let Some((title, _)) = rest.split_once("\" in the background")
    {
        return running(title);
    }
    if t.starts_with("Running in the background as task") {
        return "running in background".to_string();
    }
    text.to_string()
}

pub fn task_notification(text: &str) -> Option<String> {
    let body = text.trim().strip_prefix("<task-notification>")?;
    let summary = body
        .split_once("<summary>")
        .and_then(|(_, rest)| rest.split_once("</summary>"))
        .map_or("background agent finished", |(summary, _)| summary.trim());
    Some(summary.to_string())
}

/// A team board call as one line: `→ @lead #api  text` for a post, `read
/// #api` for a read. Streaming input shows the text as it arrives.
fn board_detail(tool: &ToolPart) -> Option<String> {
    let input = match &tool.input {
        ToolInput::Ready(v) => v.clone(),
        ToolInput::Streaming(text) => {
            return partial_string(text, "text");
        }
    };
    let s = |k: &str| input.get(k).and_then(serde_json::Value::as_str);
    let channel = s("channel").map(|c| format!("#{}", c.trim_start_matches('#')));
    if s("action") == Some("read") {
        return Some(channel.map_or_else(|| "read".to_owned(), |c| format!("read {c}")));
    }
    let to: Vec<String> = input
        .get("to")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(|n| format!("@{}", n.trim_start_matches('@')))
        .collect();
    let mut parts = Vec::new();
    if !to.is_empty() {
        parts.push(format!("→ {}", to.join(" ")));
    }
    parts.extend(channel);
    if let Some(t) = s("text") {
        parts.push(t.lines().next().unwrap_or_default().to_owned());
    }
    (!parts.is_empty()).then(|| parts.join("  "))
}

fn todo_detail(tool: &ToolPart) -> Option<String> {
    let input = match &tool.input {
        ToolInput::Ready(v) => v,
        ToolInput::Streaming(text) => {
            return partial_string(text, "title").or_else(|| partial_string(text, "step"));
        }
    };
    let s = |k: &str| input.get(k).and_then(serde_json::Value::as_str);
    match s("action") {
        Some("read") => return Some("read".to_owned()),
        Some("clear") => return Some("clear".to_owned()),
        _ => {}
    }
    if let Some(steps) = input.get("steps").and_then(serde_json::Value::as_array) {
        let total = steps.len();
        if total == 0 {
            return Some("clear".to_owned());
        }
        let done = steps
            .iter()
            .filter(|item| {
                matches!(
                    item.get("status").and_then(serde_json::Value::as_str),
                    Some("done" | "skipped")
                )
            })
            .count();
        let active = steps
            .iter()
            .find(|item| {
                item.get("status").and_then(serde_json::Value::as_str) == Some("in_progress")
            })
            .or_else(|| steps.first())
            .and_then(|item| item.get("title").and_then(serde_json::Value::as_str))
            .unwrap_or_default();
        let count = if done > 0 {
            format!("{done}/{total} done")
        } else {
            format!("{total} step{}", if total == 1 { "" } else { "s" })
        };
        return Some(if active.is_empty() {
            count
        } else {
            format!("{count}  {active}")
        });
    }
    if let Some(updates) = input
        .get("updates")
        .and_then(serde_json::Value::as_array)
        .filter(|u| !u.is_empty())
    {
        let first = &updates[0];
        let label = first
            .get("title")
            .or_else(|| first.get("step"))
            .or_else(|| first.get("id"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let status = first
            .get("status")
            .and_then(serde_json::Value::as_str)
            .map(|st| st.replace('_', " "));
        return match (status, updates.len()) {
            (Some(st), 1) if !label.is_empty() => Some(format!("{st}  {label}")),
            (Some(st), n) if n > 1 => Some(format!("{n} updated  {st}")),
            (_, n) if n > 1 => Some(format!("{n} updated")),
            _ if !label.is_empty() => Some(label.to_owned()),
            _ => Some("update".to_owned()),
        };
    }
    let target = s("title").or_else(|| s("step")).or_else(|| s("id"));
    let status = s("status").map(|st| st.replace('_', " "));
    match (status, target) {
        (Some(st), Some(t)) => Some(format!("{st}  {t}")),
        (Some(st), None) => Some(st),
        (None, Some(t)) => Some(t.to_owned()),
        (None, None) => None,
    }
}

fn image_detail(tool: &ToolPart) -> Option<String> {
    match &tool.input {
        ToolInput::Ready(v) => {
            let path = v.get("path").and_then(serde_json::Value::as_str);
            let prompt = v
                .get("prompt")
                .and_then(serde_json::Value::as_str)
                .map(|p| p.lines().next().unwrap_or_default());
            match (path, prompt) {
                (Some(path), Some(p)) if !p.is_empty() => Some(format!("{path}  {p}")),
                (Some(path), _) => Some(path.to_owned()),
                (None, Some(p)) if !p.is_empty() => Some(p.to_owned()),
                _ => None,
            }
        }
        ToolInput::Streaming(text) => {
            partial_string(text, "path").or_else(|| partial_string(text, "prompt"))
        }
    }
}

fn agent_detail(tool: &ToolPart) -> Option<String> {
    match &tool.input {
        ToolInput::Ready(v) => {
            let action = v.get("action").and_then(serde_json::Value::as_str);
            match action {
                Some("models") => Some("models".to_owned()),
                Some("compact") => Some("compact".to_owned()),
                Some("set_model") => {
                    let target = v
                        .get("target")
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("self");
                    let model = v
                        .get("model")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    if model.is_empty() {
                        Some(format!("set_model {target}"))
                    } else {
                        Some(format!("set_model {target} -> {model}"))
                    }
                }
                _ => {
                    let name = v
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .map(|n| n.trim().trim_start_matches('@'))
                        .filter(|n| !n.is_empty());
                    let desc = v
                        .get("description")
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|d| !d.is_empty());
                    match (name, desc) {
                        (Some(name), Some(desc)) => Some(format!("@{name} {desc}")),
                        (Some(name), None) => Some(format!("@{name}")),
                        (None, Some(desc)) => Some(desc.to_owned()),
                        (None, None) => v
                            .get("prompt")
                            .and_then(serde_json::Value::as_str)
                            .and_then(|p| p.lines().next())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                    }
                }
            }
        }
        ToolInput::Streaming(text) => partial_string(text, "description")
            .or_else(|| partial_string(text, "action"))
            .or_else(|| partial_string(text, "name")),
    }
}

fn detail_key(name: &str) -> &'static str {
    match name {
        "patch" => "patchText",
        "bash" | "shell" => "command",
        "grep" | "glob" | "search" => "pattern",
        "agent" | "subagent" | "task" => "description",
        "webfetch" | "web_fetch" | "fetch" => "url",
        "websearch" | "web_search" => "query",
        "skill" => "id",
        "execute" => "code",
        _ => "path",
    }
}

/// The first file a patch touches, from its `*** Update File: path` lines.
fn patch_target(patch: &str) -> Option<String> {
    patch.lines().find_map(|line| {
        ["*** Update File:", "*** Add File:", "*** Delete File:"]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty())
    })
}

/// The string value of `key` in JSON text that may stop anywhere, decoded as
/// far as it arrived. `None` until the value's opening quote is in.
fn partial_string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut offset = 0;
    while let Some(pos) = text[offset..].find(&needle) {
        let after_key = offset + pos + needle.len();
        offset = after_key;
        let Some(after_colon) = text[after_key..].trim_start().strip_prefix(':') else {
            continue;
        };
        let Some(rest) = after_colon.trim_start().strip_prefix('"') else {
            continue;
        };
        let mut chars = rest.chars();
        let mut out = String::new();
        while let Some(value) = chars.next() {
            match value {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => {}
                    Some('u') => {
                        let code: String = chars.by_ref().take(4).collect();
                        if code.len() == 4
                            && let Some(decoded) =
                                u32::from_str_radix(&code, 16).ok().and_then(char::from_u32)
                        {
                            out.push(decoded);
                        }
                    }
                    Some(other) => out.push(other),
                    None => break,
                },
                other => out.push(other),
            }
        }
        if !out.is_empty() {
            return Some(out);
        }
    }
    None
}

/// The non-negative integer value of `key` in partial JSON text.
fn partial_u64(text: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let mut offset = 0;
    while let Some(pos) = text[offset..].find(&needle) {
        let after_key = offset + pos + needle.len();
        offset = after_key;
        let Some(after_colon) = text[after_key..].trim_start().strip_prefix(':') else {
            continue;
        };
        let rest = after_colon.trim_start();
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty()
            && let Ok(value) = digits.parse::<u64>()
        {
            return Some(value);
        }
    }
    None
}

/// One file a write, edit or patch changed, from the call's `metadata.files`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct FileChange {
    pub file: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    #[serde(default)]
    pub patch: Option<String>,
    /// The patch's size when it is too large to keep and show.
    #[serde(default)]
    pub omitted: Option<u64>,
}

const PATCH_CAP: usize = 1 << 20;

/// The file changes a call's metadata reports: its `files`, else the unified
/// `patch` the server stores for every write and edit. Metadata of any other
/// shape carries none.
pub fn file_changes(tool: &ToolPart) -> Vec<FileChange> {
    #[derive(serde::Deserialize)]
    struct Files {
        files: Vec<FileChange>,
    }
    let Some(metadata) = tool.metadata.as_ref() else {
        return Vec::new();
    };
    if let Ok(files) = serde_json::from_value::<Files>(metadata.clone()) {
        return files.files;
    }
    let Some(patch) = metadata
        .get("patch")
        .and_then(serde_json::Value::as_str)
        .filter(|patch| !patch.trim().is_empty())
    else {
        return Vec::new();
    };
    let file = tool_detail(tool)
        .or_else(|| {
            patch
                .lines()
                .find_map(|line| line.strip_prefix("+++ "))
                .map(str::to_string)
        })
        .unwrap_or_default();
    let status = patch
        .lines()
        .find(|line| line.starts_with("@@"))
        .map(|hunk| {
            if hunk.starts_with("@@ -0,0 ") {
                "added"
            } else {
                "modified"
            }
        })
        .map(str::to_string);
    let (mut additions, mut deletions) = (0, 0);
    let mut hunks = false;
    for line in patch.lines() {
        hunks = hunks || line.starts_with("@@");
        match (hunks, line.as_bytes().first()) {
            (true, Some(b'+')) => additions += 1,
            (true, Some(b'-')) => deletions += 1,
            _ => {}
        }
    }
    let big = patch.len() > PATCH_CAP;
    vec![FileChange {
        file,
        status,
        additions,
        deletions,
        patch: (!big).then(|| patch.to_string()),
        omitted: big.then_some(patch.len() as u64),
    }]
}

/// The call's text output joined, or `None` when it returned no text.
fn tool_output(tool: &ToolPart) -> Option<String> {
    let text = tool
        .content
        .iter()
        .filter_map(|content| match content {
            ToolContent::Text { text } => Some(text.as_str()),
            ToolContent::File { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.trim().is_empty()).then_some(text)
}

fn assistant_blocks(
    message: &TranscriptMessage,
    assistant: &Assistant,
    reasoning_visible: bool,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    let message_complete = assistant.completed.is_some();
    let mut index = 0;
    while index < assistant.content.len() {
        match &assistant.content[index] {
            AssistantPart::Text(text) => {
                if !message_complete || !text.text.trim().is_empty() {
                    blocks.push(Block {
                        id: BlockId::new(message.id.clone(), index),
                        kind: BlockKind::Text {
                            text: text.text.clone(),
                            streaming: !message_complete,
                        },
                        complete: message_complete,
                        version: message.revision,
                    });
                }
                index = index.saturating_add(1);
            }
            AssistantPart::Reasoning(reasoning) => {
                if reasoning_visible && !reasoning.text.trim().is_empty() {
                    blocks.push(Block {
                        id: BlockId::new(message.id.clone(), index),
                        kind: BlockKind::Reasoning {
                            text: reasoning.text.clone(),
                            streaming: reasoning.completed.is_none(),
                        },
                        complete: reasoning.completed.is_some(),
                        version: message.revision,
                    });
                }
                index = index.saturating_add(1);
            }
            AssistantPart::Tool(_) => {
                let start = index;
                let mut calls = Vec::new();
                while index < assistant.content.len() {
                    let AssistantPart::Tool(tool) = &assistant.content[index] else {
                        break;
                    };
                    calls.push(ToolCall {
                        id: tool.id.clone(),
                        name: tool.name.clone(),
                        part_index: index,
                        status: tool.status,
                        executed: tool.executed,
                        started: tool.started.or(Some(tool.created)),
                        completed: tool.completed,
                        detail: span_detail(tool),
                        files: file_changes(tool),
                        output: tool_output(tool),
                        error: tool.error.as_ref().map(|error| error.message.clone()),
                        facts: tool
                            .metadata
                            .as_ref()
                            .map(plasma_protocol::ToolOutputMetadata::from_value)
                            .unwrap_or_default(),
                    });
                    index = index.saturating_add(1);
                }
                let live = calls
                    .iter()
                    .any(|call| matches!(call.status, ToolStatus::Streaming | ToolStatus::Running));
                let settled = calls
                    .iter()
                    .all(|call| matches!(call.status, ToolStatus::Completed | ToolStatus::Error));
                let started = calls
                    .iter()
                    .filter_map(|call| call.started)
                    .min_by(f64::total_cmp);
                let completed = if settled {
                    calls
                        .iter()
                        .filter_map(|call| call.completed)
                        .max_by(f64::total_cmp)
                } else {
                    None
                };
                blocks.push(Block {
                    id: BlockId::new(message.id.clone(), start),
                    kind: BlockKind::ToolRun(ToolRunBlock {
                        calls,
                        live,
                        complete: settled && !live,
                        started,
                        completed,
                    }),
                    complete: settled && !live && message_complete,
                    version: message.revision,
                });
            }
        }
    }
    // A failed step carries the only explanation the user gets, so it becomes a block even when
    // the turn produced no text or tool output. Without this the transcript shows an empty answer
    // and the reason dies with the event.
    if let Some(error) = &assistant.error {
        blocks.push(Block {
            id: BlockId::new(message.id.clone(), assistant.content.len()),
            kind: BlockKind::Failed {
                text: error.message.clone(),
            },
            complete: message_complete,
            version: message.revision,
        });
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::{
        ToolContent, ToolInput, ToolPart, ToolStatus, file_changes, span_detail, tool_detail,
    };
    use serde_json::json;

    fn tool(name: &str, input: ToolInput) -> ToolPart {
        ToolPart {
            id: "call".to_string(),
            name: name.to_string(),
            input,
            status: ToolStatus::Running,
            executed: true,
            metadata: None,
            content: Vec::new(),
            error: None,
            created: 0.0,
            started: None,
            completed: None,
        }
    }

    #[test]
    fn read_and_write_rows_show_the_lines_they_span() {
        let mut read = tool("read", ToolInput::Ready(json!({ "path": "src/a.rs" })));
        assert_eq!(span_detail(&read).as_deref(), Some("src/a.rs"));
        read.content = vec![ToolContent::Text {
            text: "10\tfn a() {}\n11\t\n12\tfn b() {}\n".to_string(),
        }];
        assert_eq!(span_detail(&read).as_deref(), Some("src/a.rs:10-12"));
        let write = tool(
            "write",
            ToolInput::Ready(json!({ "path": "b.txt", "content": "x\ny\nz\n" })),
        );
        assert_eq!(span_detail(&write).as_deref(), Some("b.txt:1-3"));
    }

    #[test]
    fn a_question_row_shows_its_answers_by_header() {
        let input = ToolInput::Ready(json!({ "questions": [
            { "header": "Plan", "question": "Which plan?" },
            { "question": "Scope?" },
        ]}));
        let mut asked = tool("question", input);
        assert_eq!(tool_detail(&asked).as_deref(), Some("Plan; Scope?"));
        asked.metadata =
            Some(json!({ "answers": [["Large"], ["All", "Docs"]], "status": "answered" }));
        assert_eq!(
            tool_detail(&asked).as_deref(),
            Some("Plan: Large; All, Docs")
        );
    }

    #[test]
    fn the_detail_reads_each_tools_real_key() {
        let cases = [
            (
                "skill",
                json!({ "id": "frontend-design" }),
                "frontend-design",
            ),
            (
                "execute",
                json!({ "code": "const a = await tools.fs.read({ path: \"x\" })\nawait tools.git[\"show-log\"](a)\nawait tools.fs.read({})" }),
                "fs.read, git.show-log",
            ),
            ("shell", json!({ "command": "cargo test" }), "cargo test"),
            (
                "webfetch",
                json!({ "url": "https://example.com" }),
                "https://example.com",
            ),
            (
                "subagent",
                json!({ "agent": "explore", "description": "map auth", "prompt": "…" }),
                "map auth",
            ),
            (
                "patch",
                json!({ "patchText": "*** Begin Patch\n*** Update File: src/d.rs\n@@\n-a\n+b\n*** End Patch" }),
                "src/d.rs",
            ),
        ];
        for (name, input, expected) in cases {
            assert_eq!(
                tool_detail(&tool(name, ToolInput::Ready(input))).as_deref(),
                Some(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn streaming_input_names_its_target_before_it_parses() {
        let partial = r#"{"path": "src/x.ts", "content": "export const a = 1;\nexport"#;
        assert_eq!(
            tool_detail(&tool("write", ToolInput::Streaming(partial.to_string()))).as_deref(),
            Some("src/x.ts")
        );
        let cut = r#"{"command":"echo \"hi\" && ls"#;
        assert_eq!(
            tool_detail(&tool("shell", ToolInput::Streaming(cut.to_string()))).as_deref(),
            Some("echo \"hi\" && ls")
        );
        let patch = r#"{"patchText":"*** Begin Patch\n*** Add File: src/new.rs\n+fn"#;
        assert_eq!(
            tool_detail(&tool("patch", ToolInput::Streaming(patch.to_string()))).as_deref(),
            Some("src/new.rs")
        );
        assert_eq!(
            tool_detail(&tool("write", ToolInput::Streaming(r#"{"pa"#.to_string()))),
            None
        );

        // Escapes (\n, \t, \\, \", incomplete \u) and earlier mention of "command" in another field.
        let escaped = r#"{"description":"mentions \"command\" here","command":"echo \"ok\"\\path\tcol\nline2\u00"#;
        assert_eq!(
            tool_detail(&tool("shell", ToolInput::Streaming(escaped.to_string()))).as_deref(),
            Some("echo \"ok\"\\path\tcol\nline2")
        );

        // Wait-only shell calls (ready and streaming, including empty command).
        assert_eq!(
            tool_detail(&tool("shell", ToolInput::Ready(json!({ "wait": 30 })))).as_deref(),
            Some("waiting up to 30s for a background task")
        );
        assert_eq!(
            tool_detail(&tool(
                "shell",
                ToolInput::Ready(json!({ "command": "   ", "wait": 15 }))
            ))
            .as_deref(),
            Some("waiting up to 15s for a background task")
        );
        assert_eq!(
            tool_detail(&tool(
                "shell",
                ToolInput::Streaming(r#"{"wait": 45"#.to_string())
            ))
            .as_deref(),
            Some("waiting up to 45s for a background task")
        );
        assert!(super::is_shell_wait_detail(
            "waiting up to 30s for a background task"
        ));
        assert!(!super::is_shell_wait_detail("cargo test"));
    }

    #[test]
    fn settle_open_tools_preserves_streamed_shell_command() {
        use super::{Assistant, AssistantPart};
        let mut assistant = Assistant::new(1.0);
        let t = assistant.ensure_tool("c1", "shell", 1.0);
        assert!(t.is_some());
        if let Some(t) = t {
            t.input = ToolInput::Streaming(r#"{"command": "cargo test -p pla"#.to_string());
        }
        let err = plasma_protocol::StructuredError {
            kind: "interrupted".to_string(),
            message: "interrupted".to_string(),
            status: None,
        };
        assert!(assistant.settle_open_tools(2.0, &err));
        let Some(AssistantPart::Tool(settled)) = assistant.content.first() else {
            panic!("expected tool part");
        };
        assert!(matches!(settled.input, ToolInput::Ready(_)));
        assert_eq!(tool_detail(settled).as_deref(), Some("cargo test -p pla"));
    }

    #[test]
    fn incremental_tail_cache_preserves_prefix_arcs_and_handles_tool_grouping() {
        use super::{
            Assistant, AssistantPart, BlockKind, MessageKind, Shape, TextPart, Transcript,
            TranscriptMessage,
        };
        use std::sync::Arc;

        let mut transcript = Transcript::new();
        transcript.upsert(
            "ses_1",
            TranscriptMessage {
                id: "u1".to_string(),
                created: 1.0,
                kind: MessageKind::User {
                    text: "hello".to_string(),
                },
                local: false,
                revision: 0,
            },
        );
        let mut a1 = Assistant::new(2.0);
        a1.content.push(AssistantPart::Text(TextPart {
            ordinal: 0,
            text: "start".to_string(),
        }));
        transcript.upsert(
            "ses_1",
            TranscriptMessage {
                id: "a1".to_string(),
                created: 2.0,
                kind: MessageKind::Assistant(Box::new(a1)),
                local: false,
                revision: 0,
            },
        );

        let raw_before = transcript.blocks("ses_1", false);
        let grouped_before = transcript.shaped_blocks("ses_1", false, Shape::Grouped);
        assert_eq!(raw_before.len(), 2);
        assert_eq!(grouped_before.len(), 2);

        transcript.edit_assistant("ses_1", "a1", |a| {
            if let Some(text) = a.text_mut(Some(0)) {
                text.text.push_str(" more");
            }
        });

        let raw_after = transcript.blocks("ses_1", false);
        let grouped_after = transcript.shaped_blocks("ses_1", false, Shape::Grouped);
        assert!(Arc::ptr_eq(&raw_before[0], &raw_after[0]));
        assert!(Arc::ptr_eq(&grouped_before[0], &grouped_after[0]));
        assert!(!Arc::ptr_eq(&raw_before[1], &raw_after[1]));
        assert!(matches!(
            &raw_after[1].kind,
            BlockKind::Text { text, .. } if text == "start more"
        ));
        assert!(matches!(
            &grouped_after[1].kind,
            BlockKind::Text { text, .. } if text == "start more"
        ));
    }

    fn written(input: serde_json::Value, patch: serde_json::Value) -> ToolPart {
        let mut part = tool("write", ToolInput::Ready(input));
        part.metadata = Some(json!({ "exit": null, "patch": patch }));
        part
    }

    #[test]
    fn file_changes_read_a_new_files_patch() {
        let patch = "--- /w/a.rs\n+++ /w/a.rs\n@@ -0,0 +1,3 @@\n+a\n+b\n+c\n";
        let files = file_changes(&written(json!({ "path": "src/a.rs" }), json!(patch)));
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file, "src/a.rs");
        assert_eq!(files[0].status.as_deref(), Some("added"));
        assert_eq!((files[0].additions, files[0].deletions), (3, 0));
        assert_eq!(files[0].patch.as_deref(), Some(patch));
    }

    #[test]
    fn file_changes_keep_only_the_size_of_a_huge_patch() {
        let patch = format!(
            "--- a\n+++ a\n@@ -0,0 +1,1 @@\n+{}\n",
            "x".repeat(super::PATCH_CAP)
        );
        let files = file_changes(&written(json!({ "path": "a" }), json!(patch)));
        assert_eq!(files[0].patch, None);
        assert_eq!(files[0].omitted, Some(patch.len() as u64));
    }

    #[test]
    fn shaped_blocks_cache_hits_and_invalidates_per_session_and_clone() {
        use super::{
            Assistant, AssistantPart, BlockKind, MessageKind, Shape, TextPart, Transcript,
            TranscriptMessage,
        };
        use std::sync::Arc;

        let mut transcript = Transcript::new();
        let mut assistant_1 = Assistant::new(1.0);
        assistant_1.content.push(AssistantPart::Tool(Box::new(tool(
            "read",
            ToolInput::Ready(json!({ "path": "a.rs" })),
        ))));
        transcript.upsert(
            "ses_1",
            TranscriptMessage {
                id: "msg_1".to_string(),
                created: 1.0,
                kind: MessageKind::Assistant(Box::new(assistant_1)),
                local: false,
                revision: 0,
            },
        );
        transcript.upsert(
            "ses_2",
            TranscriptMessage {
                id: "msg_2".to_string(),
                created: 2.0,
                kind: MessageKind::User {
                    text: "hello".to_string(),
                },
                local: false,
                revision: 0,
            },
        );

        let first = transcript.shaped_blocks("ses_1", true, Shape::Grouped);
        let _other = transcript.shaped_blocks("ses_2", true, Shape::Grouped);
        let second = transcript.shaped_blocks("ses_1", true, Shape::Grouped);
        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert!(Arc::ptr_eq(&first[0], &second[0]));

        let mut cloned = transcript.clone();
        cloned.edit_assistant("ses_1", "msg_1", |assistant| {
            assistant.content.push(AssistantPart::Text(TextPart {
                ordinal: 0,
                text: "done".to_string(),
            }));
        });
        assert_eq!(
            transcript
                .shaped_blocks("ses_1", true, Shape::Grouped)
                .len(),
            1
        );
        assert_eq!(cloned.shaped_blocks("ses_1", true, Shape::Grouped).len(), 2);

        transcript.hide("ses_2", "msg_2");
        assert!(
            transcript
                .shaped_blocks("ses_2", true, Shape::Grouped)
                .is_empty()
        );
        transcript.delivered("ses_2", "msg_2");
        let shown = transcript.shaped_blocks("ses_2", true, Shape::Grouped);
        assert_eq!(shown.len(), 1);
        assert!(matches!(shown[0].kind, BlockKind::User { .. }));
    }
}
