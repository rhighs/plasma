//! Fixture builders for the renderer tests. Every value is constructed from
//! the protocol types directly, so a fixture cannot panic on a bad shape.
#![allow(dead_code)]
#![allow(clippy::panic)]

use plasma_protocol::{
    AssistantMessage, AssistantPart, AssistantTime, Event, FinishReason, FormField, FormInfo,
    LocationRef, MessageTime, ModelRef, PermissionRequest, ReasoningTime, SessionInfo,
    SessionMessage, SessionTime, TaskInfo, TaskStatus, TaskTime, TokenCache, TokenUsage,
    ToolContent, ToolState,
};
use plasma_tui_core::{AppState, Msg, update};
use serde_json::{Value, json};

/// A connected state with one selected session and no messages.
pub fn ready() -> AppState {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    update(
        &mut state,
        Msg::Connection {
            status: plasma_tui_core::ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    update(&mut state, Msg::Tick { now: 5_000.0 });
    state
}

pub fn tokens() -> TokenUsage {
    TokenUsage {
        input: 1_200.0,
        output: 300.0,
        reasoning: 40.0,
        cache: TokenCache {
            read: 400.0,
            write: 0.0,
        },
    }
}

pub fn load(state: &mut AppState, messages: Vec<SessionMessage>) {
    let generation = state.message_fetches.get("ses_1").copied().unwrap_or(0);
    update(
        state,
        Msg::MessagesLoaded {
            generation,
            session_id: "ses_1".to_string(),
            messages,
            cursor: None,
        },
    );
}

pub fn load_child(state: &mut AppState, session_id: &str, messages: Vec<SessionMessage>) {
    let generation = state.message_fetches.get(session_id).copied().unwrap_or(0);
    update(
        state,
        Msg::MessagesLoaded {
            generation,
            session_id: session_id.to_string(),
            messages,
            cursor: None,
        },
    );
}

pub fn user(id: &str, text: &str, created: f64) -> SessionMessage {
    SessionMessage::User(plasma_protocol::UserMessage {
        id: id.to_string(),
        time: MessageTime {
            created,
            completed: None,
        },
        text: text.to_string(),
        files: Vec::new(),
        agents: Vec::new(),
        skills: Vec::new(),
    })
}

pub fn assistant(
    id: &str,
    created: f64,
    completed: f64,
    content: Vec<AssistantPart>,
) -> SessionMessage {
    SessionMessage::Assistant(AssistantMessage {
        id: id.to_string(),
        time: AssistantTime {
            created,
            streamed: Some(completed),
            completed: Some(completed),
        },
        agent: "build".to_string(),
        model: ModelRef {
            id: "claude".to_string(),
            provider_id: "anthropic".to_string(),
            variant: None,
        },
        content,
        finish: Some(FinishReason::Stop),
        cost: Some(0.02),
        tokens: Some(tokens()),
        error: None,
        retry: None,
    })
}

pub fn streaming(id: &str, created: f64, content: Vec<AssistantPart>) -> SessionMessage {
    SessionMessage::Assistant(AssistantMessage {
        id: id.to_string(),
        time: AssistantTime {
            created,
            streamed: None,
            completed: None,
        },
        agent: "build".to_string(),
        model: ModelRef {
            id: "claude".to_string(),
            provider_id: "anthropic".to_string(),
            variant: None,
        },
        content,
        finish: None,
        cost: None,
        tokens: None,
        error: None,
        retry: None,
    })
}

pub fn text(text: &str) -> AssistantPart {
    AssistantPart::Text {
        text: text.to_string(),
    }
}

pub fn reasoning(text: &str, created: f64, completed: f64) -> AssistantPart {
    AssistantPart::Reasoning {
        text: text.to_string(),
        time: Some(ReasoningTime {
            created,
            completed: Some(completed),
        }),
    }
}

pub fn tool_completed(
    id: &str,
    name: &str,
    input: Value,
    output: &str,
    created: f64,
    completed: f64,
) -> AssistantPart {
    AssistantPart::Tool {
        id: id.to_string(),
        name: name.to_string(),
        executed: Some(true),
        state: ToolState::Completed {
            input,
            content: vec![ToolContent::Text {
                text: output.to_string(),
            }],
            metadata: None,
        },
        time: MessageTime {
            created,
            completed: Some(completed),
        },
    }
}

pub fn tool_running(id: &str, name: &str, input: Value, created: f64) -> AssistantPart {
    AssistantPart::Tool {
        id: id.to_string(),
        name: name.to_string(),
        executed: Some(true),
        state: ToolState::Running {
            input,
            metadata: None,
        },
        time: MessageTime {
            created,
            completed: None,
        },
    }
}

pub fn tool_failed(
    id: &str,
    name: &str,
    input: Value,
    message: &str,
    created: f64,
    completed: f64,
) -> AssistantPart {
    AssistantPart::Tool {
        id: id.to_string(),
        name: name.to_string(),
        executed: Some(true),
        state: ToolState::Error {
            input,
            error: plasma_protocol::StructuredError {
                kind: "tool".to_string(),
                message: message.to_string(),
                status: None,
            },
            content: Vec::new(),
            metadata: None,
        },
        time: MessageTime {
            created,
            completed: Some(completed),
        },
    }
}

pub fn session(id: &str, parent: Option<&str>, updated: f64) -> SessionInfo {
    SessionInfo {
        id: id.to_string(),
        parent_id: parent.map(ToString::to_string),
        project_id: "proj_1".to_string(),
        agent: Some("explore".to_string()),
        model: Some(ModelRef {
            id: "claude".to_string(),
            provider_id: "anthropic".to_string(),
            variant: None,
        }),
        cost: 0.12,
        tokens: tokens(),
        outcome: None,
        time: SessionTime {
            created: updated,
            updated,
            idle: None,
            viewed: None,
            archived: None,
        },
        title: Some(format!("child {id}")),
        subpath: None,
        metadata: None,
        permissions: None,
        location: LocationRef {
            directory: "/tmp/app".to_string(),
        },
        missing: false,
    }
}

pub fn task(
    id: &str,
    parent: &str,
    session_id: &str,
    title: &str,
    status: TaskStatus,
    created: f64,
    updated: f64,
) -> TaskInfo {
    TaskInfo {
        id: id.to_string(),
        title: title.to_string(),
        description: None,
        parent_id: parent.to_string(),
        session_id: Some(session_id.to_string()),
        owner: None,
        status,
        dependencies: Vec::new(),
        agent: Some("explore".to_string()),
        model: None,
        background: true,
        kind: None,
        isolation: None,
        worktree: None,
        workflow: None,
        team_id: None,
        usage: None,
        attempt: None,
        stalled: None,
        stall_restarted: None,
        waiting_until: None,
        result: None,
        error: None,
        time: TaskTime {
            created,
            updated,
            started: Some(created),
            completed: None,
        },
    }
}

pub fn permission(id: &str, action: &str, resource: &str) -> PermissionRequest {
    PermissionRequest {
        id: id.to_string(),
        session_id: "ses_1".to_string(),
        action: action.to_string(),
        resources: vec![resource.to_string()],
        save: Vec::new(),
        metadata: None,
        message: None,
    }
}

pub fn form(id: &str, title: &str, field: &str) -> FormInfo {
    FormInfo {
        id: id.to_string(),
        session_id: "ses_1".to_string(),
        title: title.to_string(),
        metadata: None,
        fields: vec![FormField::String {
            key: field.to_string(),
            title: Some(field.to_string()),
            description: None,
            required: Some(true),
            hidden: None,
            format: None,
            min_length: None,
            max_length: None,
            pattern: None,
            placeholder: None,
            default: None,
            options: Vec::new(),
            custom: None,
        }],
    }
}

pub fn model(id: &str) -> plasma_protocol::ModelInfo {
    serde_json::from_value(json!({
        "id": id,
        "modelID": id,
        "providerID": "p",
        "name": format!("model {id}"),
        "capabilities": { "tools": true, "input": ["text"], "output": ["text"] },
        "time": { "released": 0.0 },
        "cost": [],
        "status": "active",
        "enabled": true,
        "limit": { "context": 200000, "output": 8192 }
    }))
    .unwrap_or_else(|error| panic!("the model fixture is valid: {error}"))
}

pub fn command(name: &str) -> plasma_protocol::CommandInfo {
    serde_json::from_value(json!({
        "name": name,
        "description": format!("run {name}")
    }))
    .unwrap_or_else(|error| panic!("the command fixture is valid: {error}"))
}

pub fn agent(id: &str) -> plasma_protocol::AgentInfo {
    serde_json::from_value(json!({
        "id": id,
        "name": format!("agent {id}"),
        "mode": "subagent",
        "hidden": false,
        "permissions": []
    }))
    .unwrap_or_else(|error| panic!("the agent fixture is valid: {error}"))
}

pub fn reference(name: &str) -> plasma_protocol::ReferenceInfo {
    serde_json::from_value(json!({
        "name": name,
        "path": format!("docs/{name}.md"),
        "source": "project"
    }))
    .unwrap_or_else(|error| panic!("the reference fixture is valid: {error}"))
}

pub fn event(id: &str, event_type: &str, created: f64, data: Value) -> Event {
    Event {
        id: id.to_string(),
        event_type: event_type.to_string(),
        created,
        data,
        durable: None,
        metadata: None,
        location: None,
    }
}

pub fn tool_event(id: &str, event_type: &str, created: f64) -> Event {
    event(
        id,
        event_type,
        created,
        json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_1",
            "input": { "path": "src/upload.ts" },
            "content": [{ "type": "text", "text": "edited output" }],
            "executed": true
        }),
    )
}
