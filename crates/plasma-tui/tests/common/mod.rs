#![allow(
    dead_code,
    clippy::panic,
    reason = "shared renderer fixture module; helpers are used selectively and panic on invalid test fixtures"
)]

use plasma_protocol::{
    AssistantMessage, AssistantPart, AssistantTime, Event, FinishReason, FormField, FormInfo,
    LocationRef, MessageTime, ModelRef, ReasoningTime, SessionInfo, SessionMessage, SessionTime,
    TaskInfo, TaskStatus, TaskTime, TokenCache, TokenUsage, ToolContent, ToolState,
};
use plasma_tui::theme::Theme;
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{AppState, Msg, Requests, update};
use ratatui::text::Line;
use serde_json::{Value, json};

pub fn connect(state: &mut AppState) {
    update(
        state,
        Msg::Event(Box::new(event(
            "evt_kernel_ready",
            "kernel.ready",
            0.0,
            json!({}),
        ))),
    );
}

pub fn ready() -> AppState {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    connect(&mut state);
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

pub fn text(text: &str) -> AssistantPart {
    AssistantPart::Text {
        text: text.to_string(),
    }
}

pub fn reasoning(text: &str, created: f64, completed: f64) -> AssistantPart {
    AssistantPart::Reasoning {
        text: text.to_string(),
        ordinal: None,
        hidden: None,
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
        state: Box::new(ToolState::Completed {
            input,
            content: vec![ToolContent::Text {
                text: output.to_string(),
            }],
            metadata: None,
        }),
        time: MessageTime {
            created,
            completed: Some(completed),
        },
    }
}

pub fn tool_with_facts(
    id: &str,
    name: &str,
    input: Value,
    failed: bool,
    output: &str,
    metadata: Value,
) -> AssistantPart {
    let content = vec![ToolContent::Text {
        text: output.to_string(),
    }];
    let state = if failed {
        ToolState::Error {
            input,
            error: plasma_protocol::StructuredError {
                kind: "tool".to_string(),
                message: output.to_string(),
                status: None,
            },
            content,
            metadata: Some(metadata),
        }
    } else {
        ToolState::Completed {
            input,
            content,
            metadata: Some(metadata),
        }
    };
    AssistantPart::Tool {
        id: id.to_string(),
        name: name.to_string(),
        executed: Some(true),
        state: Box::new(state),
        time: MessageTime {
            created: 10.0,
            completed: Some(11.0),
        },
    }
}

pub fn tool_running(id: &str, name: &str, input: Value, created: f64) -> AssistantPart {
    AssistantPart::Tool {
        id: id.to_string(),
        name: name.to_string(),
        executed: Some(true),
        state: Box::new(ToolState::Running {
            input,
            metadata: None,
        }),
        time: MessageTime {
            created,
            completed: None,
        },
    }
}

pub fn session(id: &str, parent: Option<&str>, updated: f64) -> SessionInfo {
    SessionInfo {
        usage_omitted: false,
        id: id.to_string(),
        parent_id: parent.map(ToString::to_string),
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
            archived: None,
        },
        title: Some(format!("child {id}")),
        metadata: None,
        location: LocationRef {
            directory: "/tmp/app".to_string(),
        },
        missing: false,
        todos: Vec::new(),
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
        call_id: None,
        id: id.to_string(),
        title: title.to_string(),
        description: None,
        parent_id: parent.to_string(),
        session_id: Some(session_id.to_string()),
        status,
        agent: Some("explore".to_string()),
        slug: None,
        model: None,
        background: true,
        kind: None,
        usage: None,
        attempt: None,
        result: None,
        error: None,
        log: None,
        time: TaskTime {
            created,
            updated,
            started: Some(created),
            completed: None,
        },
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
        "enabled": true,
        "limit": { "context": 200000 }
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
        "name": format!("agent {id}")
    }))
    .unwrap_or_else(|error| panic!("the agent fixture is valid: {error}"))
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

pub fn panel_lines(
    panel: &plasma_tui::agents::AgentPanel,
    focus: Option<usize>,
    scroll: Option<usize>,
    budget: u16,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let shown = plasma_tui::agents::window(panel, focus, scroll, budget, width);
    plasma_tui::agents::panel_lines_in(panel, focus, shown, budget, now, width, theme)
}

pub fn request_zone(
    requests: &Requests,
    scope: &[String],
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let rows = usize::from(plasma_tui::layout::REQUEST_ROWS);
    plasma_tui::overlays::request_zone_in(requests, scope, width, rows, theme)
}

pub fn toggle_expand_all(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
) {
    plasma_tui::runtime::refold_with_banner(renderer, state, now, width, height, 0, |renderer| {
        renderer.set_expand_all(!renderer.expand_all());
    });
}
