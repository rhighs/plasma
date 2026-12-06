#![allow(
    dead_code,
    reason = "shared test fixture module; each integration test uses a subset of helpers"
)]

use plasma_protocol::{Event, InboxUser, InputReceipt, SessionMessage};
use plasma_tui_core::{AppState, Effect, Msg, update};
use serde_json::json;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_EVENT: AtomicU64 = AtomicU64::new(1);

fn next_id(prefix: &str) -> String {
    format!("{prefix}_{}", NEXT_EVENT.fetch_add(1, Ordering::Relaxed))
}

pub fn connect(state: &mut AppState) -> Vec<Effect> {
    let event = Event {
        id: next_id("evt_ready"),
        event_type: "kernel.ready".to_string(),
        created: state.connection.now(),
        durable: None,
        location: None,
        metadata: None,
        data: json!({}),
    };
    send(state, event)
}

pub fn send_receipt(state: &mut AppState, receipt: &InputReceipt) -> Vec<Effect> {
    let data = serde_json::to_value(receipt).unwrap_or_default();
    let event = Event {
        id: next_id("evt_receipt"),
        event_type: "session.input.updated".to_string(),
        created: state.connection.now(),
        durable: None,
        location: None,
        metadata: None,
        data,
    };
    send(state, event)
}

pub type Test = Result<(), Box<dyn Error>>;

pub fn fixture_events(name: &str) -> Result<Vec<Event>, Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("events")
        .join(name);
    let text = fs::read_to_string(path)?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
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
    update(&mut state, Msg::Tick { now: 1000.0 });
    state
}

pub fn event(
    id: &str,
    event_type: &str,
    created: f64,
    data: serde_json::Value,
) -> Result<Event, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "type": event_type,
        "created": created,
        "data": data,
    }))?)
}

pub fn send(state: &mut AppState, event: Event) -> Vec<Effect> {
    update(state, Msg::Event(Box::new(event)))
}

pub fn send_json(
    state: &mut AppState,
    id: &str,
    event_type: &str,
    created: f64,
    data: serde_json::Value,
) -> Result<Vec<Effect>, Box<dyn Error>> {
    Ok(send(state, event(id, event_type, created, data)?))
}

pub fn replay(state: &mut AppState, name: &str) -> Result<(), Box<dyn Error>> {
    for event in fixture_events(name)? {
        send(state, event);
    }
    Ok(())
}

pub fn admitted_item(id: &str, text: &str) -> Result<InboxUser, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "sessionID": "ses_1",
        "time": { "created": 950.0 },
        "type": "user",
        "payload": {
            "text": text,
            "files": [],
            "agents": [],
            "skills": []
        },
        "delivery": "steer"
    }))?)
}

pub fn user_message(id: &str, text: &str, created: f64) -> Result<SessionMessage, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "time": { "created": created },
        "type": "user",
        "text": text,
        "files": [],
        "agents": [],
        "skills": []
    }))?)
}

pub fn assistant_message(
    id: &str,
    started: f64,
    text: &str,
) -> Result<SessionMessage, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "time": { "created": started },
        "type": "assistant",
        "agent": "build",
        "model": { "id": "m", "providerID": "p" },
        "content": [{ "type": "text", "text": text }],
        "finish": "stop"
    }))?)
}

pub fn load_messages(
    state: &mut AppState,
    session_id: &str,
    messages: Vec<SessionMessage>,
) -> Vec<Effect> {
    let generation = state.message_fetches.get(session_id).copied().unwrap_or(0);
    update(
        state,
        Msg::MessagesLoaded {
            generation,
            session_id: session_id.to_string(),
            messages,
            cursor: None,
        },
    )
}

pub fn submitted(state: &mut AppState, text: &str) -> Vec<Effect> {
    state.composer.set_draft(text);
    update(state, Msg::SubmitPrompt)
}

pub fn session_info(
    id: &str,
    parent: Option<&str>,
    title: &str,
    updated: f64,
    cost: f64,
) -> Result<plasma_protocol::SessionInfo, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "parentID": parent,
        "projectID": "proj_1",
        "agent": "build",
        "model": { "id": "m", "providerID": "p" },
        "cost": cost,
        "tokens": { "input": 100.0, "output": 10.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
        "time": { "created": updated, "updated": updated },
        "title": title,
        "location": { "directory": "/tmp/app" }
    }))?)
}

pub fn form(
    id: &str,
    session_id: &str,
    title: &str,
    field: serde_json::Value,
) -> Result<plasma_protocol::FormInfo, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "sessionID": session_id,
        "title": title,
        "fields": [field]
    }))?)
}

pub fn required_string(key: &str, custom: bool) -> serde_json::Value {
    json!({
        "type": "string",
        "key": key,
        "title": key,
        "required": true,
        "custom": custom
    })
}

pub fn model(id: &str, provider: &str) -> Result<plasma_protocol::ModelInfo, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "modelID": id,
        "providerID": provider,
        "name": format!("{provider}/{id}"),
        "enabled": true,
        "limit": { "context": 200000 }
    }))?)
}
