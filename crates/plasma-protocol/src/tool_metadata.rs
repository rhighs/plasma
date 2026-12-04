use serde_json::Value;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ToolOutputMetadata {
    pub exit: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: Option<bool>,
    pub cancelled: Option<bool>,
    pub truncated: Option<bool>,
    pub no_matches: Option<bool>,
    pub omitted_lines: Option<u64>,
    pub omitted_bytes: Option<u64>,
    pub task_id: Option<String>,
    pub queued: Option<bool>,
    pub queue_reason: Option<String>,
}

impl ToolOutputMetadata {
    pub fn from_value(value: &Value) -> Self {
        let number = |key: &str| value.get(key)?.as_i64().and_then(|n| i32::try_from(n).ok());
        Self {
            exit: number("exit"),
            signal: number("signal"),
            timed_out: value.get("timed_out").and_then(Value::as_bool),
            cancelled: value.get("cancelled").and_then(Value::as_bool),
            truncated: value.get("truncated").and_then(Value::as_bool),
            no_matches: value.get("no_matches").and_then(Value::as_bool),
            omitted_lines: value.get("omitted_lines").and_then(Value::as_u64),
            omitted_bytes: value.get("omitted_bytes").and_then(Value::as_u64),
            task_id: value
                .get("task_id")
                .and_then(Value::as_str)
                .map(str::to_owned),
            queued: value.get("queued").and_then(Value::as_bool),
            queue_reason: value
                .get("queue_reason")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_and_invalid_facts_stay_unknown() {
        assert_eq!(
            ToolOutputMetadata::from_value(&Value::Null),
            ToolOutputMetadata::default()
        );
        let facts = ToolOutputMetadata::from_value(&json!({
            "exit": 0, "signal": 9223372036854775807_i64,
            "truncated": "false", "no_matches": true, "omitted_lines": -1,
            "patch": "unchanged extension",
        }));
        assert_eq!(facts.exit, Some(0));
        assert_eq!(facts.signal, None);
        assert_eq!(facts.truncated, None);
        assert_eq!(facts.no_matches, Some(true));
        assert_eq!(facts.omitted_lines, None);
    }
}
