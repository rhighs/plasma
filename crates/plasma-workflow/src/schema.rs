use serde_json::Value;

/// Checks `v` against the JSON Schema subset workflow authors use: `type`, `properties`, `required`, `items`,
/// `enum`. Returns the first mismatch as a path and reason.
pub fn validate(schema: &Value, v: &Value) -> Result<(), String> {
    check(schema, v, "$")
}

fn check(schema: &Value, v: &Value, at: &str) -> Result<(), String> {
    if schema == &Value::Bool(false) {
        return Err(format!("{at}: forbidden by schema"));
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(v)
    {
        return Err(format!(
            "{at}: must be one of {}",
            Value::Array(allowed.clone())
        ));
    }
    if let Some(ty) = schema.get("type") {
        let types: Vec<&str> = match ty {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !types.is_empty() && !types.iter().any(|t| is(t, v)) {
            return Err(format!("{at}: expected {}", types.join(" or ")));
        }
    }
    if let Value::Object(obj) = v {
        if let Some(req) = schema.get("required").and_then(Value::as_array) {
            for k in req.iter().filter_map(Value::as_str) {
                if !obj.contains_key(k) {
                    return Err(format!("{at}: missing required property `{k}`"));
                }
            }
        }
        if let Some(props) = schema.get("properties").and_then(Value::as_object) {
            for (k, sub) in props {
                if let Some(x) = obj.get(k) {
                    check(sub, x, &format!("{at}.{k}"))?;
                }
            }
        }
    }
    if let (Value::Array(items), Some(sub)) = (v, schema.get("items")) {
        for (i, x) in items.iter().enumerate() {
            check(sub, x, &format!("{at}[{i}]"))?;
        }
    }
    Ok(())
}

fn is(ty: &str, v: &Value) -> bool {
    match ty {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_i64().is_some() || v.as_u64().is_some(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        _ => true,
    }
}

/// The JSON an agent replied with: the structured value when the runner has one, else the reply text with an
/// optional Markdown code fence stripped.
pub fn reply(json: Option<&Value>, text: &str) -> Result<Value, String> {
    if let Some(v) = json {
        return Ok(v.clone());
    }
    let t = text.trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(t)
        .trim();
    serde_json::from_str(t).map_err(|e| format!("the reply is not JSON: {e}"))
}
