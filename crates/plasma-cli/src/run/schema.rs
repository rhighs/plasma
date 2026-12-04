use serde_json::Value;

const KEYWORDS: &[&str] = &["type", "enum", "required", "properties", "items"];
const TYPES: &[&str] = &[
    "object", "array", "string", "number", "integer", "boolean", "null",
];

pub(super) fn preflight(schema: &Value) -> Result<(), String> {
    declaration(schema, "$")
}

fn declaration(schema: &Value, at: &str) -> Result<(), String> {
    let Some(obj) = schema.as_object() else {
        return if schema.is_boolean() {
            Ok(())
        } else {
            Err(format!("--json-schema {at} must be an object or boolean"))
        };
    };
    for key in obj.keys() {
        if !KEYWORDS.contains(&key.as_str()) {
            return Err(format!("--json-schema {at}: unsupported keyword `{key}`"));
        }
    }
    if let Some(ty) = obj.get("type") {
        let types: Vec<&str> = match ty {
            Value::String(s) => vec![s],
            Value::Array(values) if !values.is_empty() => values
                .iter()
                .map(|v| {
                    v.as_str().filter(|s| TYPES.contains(s)).ok_or_else(|| {
                        format!("--json-schema {at}.type must contain only supported type names")
                    })
                })
                .collect::<Result<_, _>>()?,
            _ => {
                return Err(format!(
                    "--json-schema {at}.type must be a supported type name or non-empty array"
                ));
            }
        };
        if types.iter().any(|t| !TYPES.contains(t)) {
            return Err(format!(
                "--json-schema {at}.type contains an unsupported type"
            ));
        }
    }
    if let Some(required) = obj.get("required") {
        if !required
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string))
        {
            return Err(format!(
                "--json-schema {at}.required must be an array of strings"
            ));
        }
    }
    if let Some(props) = obj.get("properties") {
        let props = props
            .as_object()
            .ok_or_else(|| format!("--json-schema {at}.properties must be an object"))?;
        for (key, sub) in props {
            declaration(sub, &format!("{at}.properties.{key}"))?;
        }
    }
    if let Some(items) = obj.get("items") {
        declaration(items, &format!("{at}.items"))?;
    }
    if let Some(enumeration) = obj.get("enum") {
        if !enumeration.as_array().is_some_and(|a| !a.is_empty()) {
            return Err(format!("--json-schema {at}.enum must be a non-empty array"));
        }
    }
    Ok(())
}

pub(super) fn validate(schema: &Value, v: &Value) -> Result<(), String> {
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

pub(super) fn reply(text: &str) -> Result<Value, String> {
    let t = text.trim();
    let t = if let Some(rest) = t.strip_prefix("```")
        && let Some(body) = rest.strip_suffix("```")
    {
        match body.find('\n') {
            Some(nl)
                if body[..nl]
                    .trim()
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+')) =>
            {
                &body[nl + 1..]
            }
            _ => body,
        }
    } else {
        t
    }
    .trim();
    serde_json::from_str(t).map_err(|e| format!("the reply is not JSON: {e}"))
}
