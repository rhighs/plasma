//! The `/goal` command, ported from `packages/schema/src/session-goal.ts`.
//!
//! A goal lives under the session metadata key `goal` as
//! `{ text, status, acceptance?, evidence? }`. Setting or resuming one also
//! admits a synthetic message marked `metadata.goal`, which starts the turn.

use serde_json::{Map, Value, json};

/// The metadata key.
pub const KEY: &str = "goal";

/// The synthetic text that starts work on a new goal.
pub const START: &str = "The user set the session goal. Start working toward it.";

/// The completion claim `packages/core/src/plugin/goal.ts` looks for.
pub const COMPLETE: &str = "GOAL COMPLETE";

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
    let criteria: Vec<&str> = goal
        .get("acceptance")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if criteria.is_empty() {
        return format!("Goal {status}: {text}");
    }
    let met = criteria
        .iter()
        .filter(|criterion| criterion_met(goal, criterion))
        .count();
    format!(
        "Goal {status}: {text} ({met}/{} criteria met)",
        criteria.len()
    )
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

/// The synthetic description shown when a goal is set.
pub fn start_description(text: &str) -> String {
    format!("Goal set: {text}")
}

/// The synthetic text that continues a resumed goal, naming the criteria that
/// still lack met evidence.
pub fn continue_text(metadata: Option<&Value>) -> String {
    let pending: Vec<&str> = goal(metadata)
        .map(|goal| {
            goal.get("acceptance")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|criterion| !criterion_met(goal, criterion))
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    if pending.is_empty() {
        return format!(
            "Continue working toward the session goal. If it is achieved and verified, say so and end your reply with a line containing only {COMPLETE}."
        );
    }
    format!(
        "Continue working toward the session goal. Acceptance criteria still without met evidence: {}. If it is achieved and verified, say so and end your reply with a line containing only {COMPLETE}.",
        pending.join("; ")
    )
}

fn criterion_met(goal: &Map<String, Value>, criterion: &str) -> bool {
    goal.get("evidence")
        .and_then(|evidence| evidence.get(criterion))
        .and_then(|entry| entry.get("status"))
        .and_then(Value::as_str)
        == Some("met")
}
