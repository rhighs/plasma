use serde_json::Value;

/// A journaled host effect, never a model tool or subagent step.
#[derive(Debug, Clone, PartialEq)]
pub struct EnduranceCall {
    pub run_id: String,
    pub key: String,
    pub operation: String,
    pub args: Value,
}

/// Fixed CLI commands; authentication and remote schema validation remain CLI-owned.
pub fn endurance_command(operation: &str, args: &Value) -> Result<[&'static str; 2], String> {
    let command = match operation {
        "squad_report" | "assembly_report" => ["squad", "report"],
        "prompt_snapshot_put" => ["prompt", "snapshot-put"],
        "agent_get_identity" => ["agent", "get-identity"],
        _ => {
            return Err(format!(
                "unsupported Endurance workflow operation: {operation}"
            ));
        }
    };
    let object = args
        .as_object()
        .ok_or("endurance() args must be an object")?;
    if args.to_string().len() > 262_144 {
        return Err("Endurance input exceeds 256 KiB".into());
    }
    match operation {
        "squad_report" | "assembly_report" => {
            if object
                .get("idempotency_key")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err(format!(
                    "{operation} requires a stable, nonempty idempotency_key"
                ));
            }
        }
        "prompt_snapshot_put" => {
            if object.len() != 1
                || object
                    .get("text")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            {
                return Err("prompt_snapshot_put requires only a nonempty text string".into());
            }
        }
        "agent_get_identity" if !object.is_empty() => {
            return Err("agent_get_identity requires empty args".into());
        }
        _ => {}
    }
    Ok(command)
}
