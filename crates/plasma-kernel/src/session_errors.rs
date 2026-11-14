use plasma_provider::Tool;
use plasma_store::Event;
use serde_json::{Value, json};

use crate::kind;

pub(crate) const NAME: &str = "session_errors";

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.to_owned(),
        description: "Inspect recent errors in the current session.".to_owned(),
        schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
    }
}

pub(crate) fn collect(events: Vec<Event>) -> Value {
    let errors: Vec<Value> = events
        .into_iter()
        .rev()
        .filter_map(|event| {
            let (tool, error) = match event.kind.as_str() {
                kind::STEP_FAILED => (None, event.data.get("error")?.as_str()?),
                kind::MESSAGE_PART_UPDATED
                    if event.data.get("kind")?.as_str()? == "tool"
                        && (event.data.pointer("/data/status")?.as_str()? == "error"
                            || (event.data.pointer("/data/status")?.as_str()? == "completed"
                                && matches!(
                                    event.data.pointer("/data/name")?.as_str()?,
                                    "shell" | "bash"
                                )
                                && event.data.pointer("/data/exit").is_some_and(|exit| {
                                    exit.is_null() || exit.as_i64().is_some_and(|exit| exit != 0)
                                }))) =>
                {
                    (
                        event.data.pointer("/data/name").and_then(Value::as_str),
                        event.data.pointer("/data/output")?.as_str()?,
                    )
                }
                _ => return None,
            };
            Some(json!({
                "sequence": event.aggregate_seq,
                "kind": event.kind,
                "tool": tool,
                "exit": event.data.pointer("/data/exit"),
                "error": error.chars().take(2000).collect::<String>(),
            }))
        })
        .take(20)
        .collect();
    json!({ "errors": errors })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_killed_and_long_failed_shells() {
        let events = [json!(null), json!(7)]
            .into_iter()
            .enumerate()
            .map(|(i, exit)| Event {
                stream_seq: i as i64,
                id: i.to_string(),
                aggregate_id: "session".into(),
                aggregate_seq: i as i64,
                kind: kind::MESSAGE_PART_UPDATED.into(),
                version: 1,
                data: json!({"kind": "tool", "data": {"status": "completed", "name": if i == 0 { "bash" } else { "shell" }, "exit": exit, "output": "x".repeat(3000)}}),
                created: 0,
            })
            .collect();
        let result = collect(events);
        assert_eq!(result["errors"][0]["exit"], 7);
        assert!(result["errors"][1]["exit"].is_null());
        assert_eq!(result["errors"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn returns_recent_failures_with_bounded_output() -> Result<(), Box<dyn std::error::Error>> {
        let events = (0..25)
            .map(|i| Event {
                stream_seq: i,
                id: i.to_string(),
                aggregate_id: "session".into(),
                aggregate_seq: i,
                kind: kind::STEP_FAILED.into(),
                version: 1,
                data: json!({"error": "é".repeat(2001)}),
                created: 0,
            })
            .collect();
        let result = collect(events);
        let errors = result["errors"].as_array().ok_or("no errors array")?;
        assert_eq!(errors.len(), 20);
        assert_eq!(errors[0]["sequence"], 24);
        assert_eq!(errors[19]["sequence"], 5);
        assert_eq!(
            errors[0]["error"]
                .as_str()
                .ok_or("no error")?
                .chars()
                .count(),
            2000
        );
        Ok(())
    }
}
