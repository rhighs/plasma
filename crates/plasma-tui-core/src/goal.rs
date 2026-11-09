//! The `/goal` command, ported from `packages/schema/src/session-goal.ts`.
//!
//! A goal lives under the session metadata key `goal` as
//! `{ text, status, acceptance?, evidence? }`. This crate only edits it; the
//! kernel starts, continues and ends the work when the metadata changes.

use serde_json::{Map, Value, json};

/// The metadata key.
pub const KEY: &str = "goal";

/// One parsed `/goal` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalCommand {
    Status,
    Clear,
    Pause,
    Resume,
    Set(String),
}

/// `/goal`, `/goal status`, `/goal clear`, `/goal pause`, `/goal resume`, or
/// any other text, which sets the goal.
pub fn parse(input: &str) -> GoalCommand {
    let text = input.trim();
    match text.to_lowercase().as_str() {
        "" | "status" => GoalCommand::Status,
        "clear" => GoalCommand::Clear,
        "pause" => GoalCommand::Pause,
        "resume" => GoalCommand::Resume,
        _ => GoalCommand::Set(text.to_string()),
    }
}

/// The goal object in a session's metadata, when it has a text and status.
pub fn goal(metadata: Option<&Value>) -> Option<&Map<String, Value>> {
    let goal = metadata?.get(KEY)?.as_object()?;
    goal.get("text")?.as_str()?;
    goal.get("status")?.as_str()?;
    Some(goal)
}

/// The goal's status: `active`, `paused` or `completed`.
pub fn status(metadata: Option<&Value>) -> Option<&str> {
    goal(metadata)?.get("status")?.as_str()
}

/// The continuation cap the kernel enforces before it pauses a goal.
pub const LOOP_CAP: u64 = 25;

/// Where a goal stands, as the footer shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalState {
    Active,
    Paused,
    Done,
}

/// What the footer shows of a session's goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalFooter {
    pub text: String,
    pub state: GoalState,
    pub used: u64,
    pub reason: Option<String>,
}

/// The goal for the footer: one line of text, its state, the continuations
/// used and, while paused, the reason.
pub fn footer(metadata: Option<&Value>) -> Option<GoalFooter> {
    let goal = goal(metadata)?;
    let state = match goal.get("status")?.as_str()? {
        "active" => GoalState::Active,
        "paused" => GoalState::Paused,
        "completed" => GoalState::Done,
        _ => return None,
    };
    let text = goal
        .get("text")?
        .as_str()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let used = goal
        .get("loop")
        .and_then(|l| l.get("n"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let reason = goal
        .get("reason")
        .and_then(Value::as_str)
        .filter(|_| state == GoalState::Paused)
        .map(str::to_string);
    Some(GoalFooter {
        text,
        state,
        used,
        reason,
    })
}

/// One line describing the goal, or that none is set.
pub fn summary(metadata: Option<&Value>) -> String {
    let Some(goal) = goal(metadata) else {
        return "No goal set".to_string();
    };
    let text = goal.get("text").and_then(Value::as_str).unwrap_or_default();
    let status = goal
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut notes = Vec::new();
    let criteria: Vec<&str> = goal
        .get("acceptance")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !criteria.is_empty() {
        let met = criteria
            .iter()
            .filter(|criterion| criterion_met(goal, criterion))
            .count();
        notes.push(format!("{met}/{} criteria met", criteria.len()));
    }
    let used = goal
        .get("loop")
        .and_then(|l| l.get("n"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if used > 0 {
        notes.push(format!(
            "{used} continuation{}",
            if used == 1 { "" } else { "s" }
        ));
    }
    if let Some(reason) = goal.get("reason").and_then(Value::as_str)
        && status == "paused"
    {
        notes.push(reason.to_string());
    }
    if notes.is_empty() {
        return format!("Goal {status}: {text}");
    }
    format!("Goal {status}: {text} ({})", notes.join(", "))
}

/// The metadata with `goal` replaced, or removed when `goal` is `None`. Every
/// other key is kept, because `session.update` replaces the whole object.
pub fn with_goal(metadata: Option<&Value>, goal: Option<Value>) -> Value {
    let mut map = metadata
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    map.remove(KEY);
    if let Some(goal) = goal {
        map.insert(KEY.to_string(), goal);
    }
    Value::Object(map)
}

/// A fresh active goal.
pub fn new_goal(text: &str) -> Value {
    json!({ "text": text, "status": "active" })
}

/// The existing goal with another status, keeping its criteria and evidence.
pub fn with_status(metadata: Option<&Value>, status: &str) -> Option<Value> {
    let mut goal = goal(metadata)?.clone();
    goal.insert("status".to_string(), Value::String(status.to_string()));
    Some(Value::Object(goal))
}

fn criterion_met(goal: &Map<String, Value>, criterion: &str) -> bool {
    goal.get("evidence")
        .and_then(|evidence| evidence.get(criterion))
        .and_then(|entry| entry.get("status"))
        .and_then(Value::as_str)
        == Some("met")
}
