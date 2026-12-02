use serde_json::{Map, Value, json};

pub const KEY: &str = "goal";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalCommand {
    Status,
    Clear,
    Pause,
    Resume,
    Set(String),
}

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

pub fn goal(metadata: Option<&Value>) -> Option<&Map<String, Value>> {
    let goal = metadata?.get(KEY)?.as_object()?;
    goal.get("text")?.as_str()?;
    goal.get("status")?.as_str()?;
    Some(goal)
}

pub fn status(metadata: Option<&Value>) -> Option<&str> {
    goal(metadata)?.get("status")?.as_str()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalState {
    Active,
    Paused,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalFooter {
    pub text: String,
    pub state: GoalState,
    pub used: u64,
    pub reason: Option<String>,
}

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

pub fn summary(metadata: Option<&Value>) -> String {
    let Some(goal) = goal(metadata) else {
        return "no goal set".to_string();
    };
    let text = goal.get("text").and_then(Value::as_str).unwrap_or_default();
    let status = goal
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut notes = Vec::new();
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
        return format!("goal {status}: {text}");
    }
    format!("goal {status}: {text} ({})", notes.join(", "))
}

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

pub fn new_goal(text: &str) -> Value {
    json!({ "text": text, "status": "active" })
}

pub fn with_status(metadata: Option<&Value>, status: &str) -> Option<Value> {
    let mut goal = goal(metadata)?.clone();
    goal.insert("status".to_string(), Value::String(status.to_string()));
    Some(Value::Object(goal))
}
