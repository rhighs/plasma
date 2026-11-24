//! The committed client operation table against the committed OpenAPI
//! document.
//!
//! Every check is a disappearance check: the test fails when an operation the
//! client calls loses its id, method, path, a path parameter, a query key, a
//! request-body field or a required response field.

use plasma_protocol::client::{
    OPERATIONS, OperationSpec, ResponseKind, SESSION_MESSAGES, SchemaCheck, WORKFLOW_START,
};
use plasma_protocol::location::{PARAMETER, PROPERTIES};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

type Test = Result<(), Box<dyn Error>>;

fn document() -> Result<Value, Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("openapi.json");
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

fn method_entry<'a>(document: &'a Value, operation: &OperationSpec) -> Result<&'a Value, String> {
    let path = document
        .get("paths")
        .and_then(|paths| paths.get(operation.path))
        .ok_or_else(|| format!("{} no longer exists at {}", operation.id, operation.path))?;
    let method = operation.method.as_str().to_ascii_lowercase();
    path.get(&method).ok_or_else(|| {
        format!(
            "{} is no longer a {} on {}",
            operation.id,
            operation.method.as_str(),
            operation.path
        )
    })
}

fn parameters(method: &Value) -> Vec<&Value> {
    method
        .get("parameters")
        .and_then(Value::as_array)
        .map(|values| values.iter().collect())
        .unwrap_or_default()
}

fn check_path_parameters(method: &Value, operation: &OperationSpec) -> Result<(), String> {
    let parameters = parameters(method);
    for name in placeholders(operation.path) {
        let parameter = parameters
            .iter()
            .find(|parameter| {
                parameter.get("name").and_then(Value::as_str) == Some(name)
                    && parameter.get("in").and_then(Value::as_str) == Some("path")
            })
            .ok_or_else(|| format!("{} lost the path parameter {name}", operation.id))?;
        if parameter.get("required").and_then(Value::as_bool) != Some(true) {
            return Err(format!(
                "{} path parameter {name} is no longer required",
                operation.id
            ));
        }
    }
    Ok(())
}

fn placeholders(path: &str) -> Vec<&str> {
    path.split('{')
        .skip(1)
        .filter_map(|segment| segment.split_once('}').map(|(name, _)| name))
        .collect()
}

fn object_properties(schema: &Value) -> Option<&Map<String, Value>> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .or_else(|| {
            schema
                .get("anyOf")
                .and_then(Value::as_array)
                .and_then(|variants| {
                    variants
                        .iter()
                        .find_map(|variant| variant.get("properties").and_then(Value::as_object))
                })
        })
}

fn check_query(method: &Value, operation: &OperationSpec) -> Result<(), String> {
    let parameters = parameters(method);
    for key in operation.query {
        let Some((base, suffix)) = key.split_once('[') else {
            if !parameters.iter().any(|parameter| {
                parameter.get("name").and_then(Value::as_str) == Some(key)
                    && parameter.get("in").and_then(Value::as_str) == Some("query")
            }) {
                return Err(format!(
                    "{} sends query key {key}, which the document does not declare",
                    operation.id
                ));
            }
            continue;
        };
        let property = suffix.trim_end_matches(']');
        let parameter = parameters
            .iter()
            .find(|parameter| {
                parameter.get("name").and_then(Value::as_str) == Some(base)
                    && parameter.get("in").and_then(Value::as_str) == Some("query")
            })
            .ok_or_else(|| {
                format!(
                    "{} sends query {key}, but {base} is not declared",
                    operation.id
                )
            })?;
        if parameter.get("style").and_then(Value::as_str) != Some("deepObject") {
            return Err(format!("{base} is no longer a deepObject"));
        }
        if parameter.get("explode").and_then(Value::as_bool) != Some(true) {
            return Err(format!("{base} no longer explodes"));
        }
        let properties = parameter
            .get("schema")
            .and_then(object_properties)
            .ok_or_else(|| format!("{base} no longer declares object properties"))?;
        if !properties.contains_key(property) {
            return Err(format!(
                "{} sends {key}, but {base} no longer declares {property}",
                operation.id
            ));
        }
        if base == PARAMETER {
            check_property_set(properties)?;
        }
    }
    Ok(())
}

/// The client encodes exactly this property set; adding or removing one is drift.
fn check_property_set(properties: &Map<String, Value>) -> Result<(), String> {
    let declared: BTreeSet<&str> = properties.keys().map(String::as_str).collect();
    let expected: BTreeSet<&str> = PROPERTIES.iter().copied().collect();
    if declared != expected {
        return Err(format!(
            "location properties changed: client {expected:?}, document {declared:?}"
        ));
    }
    Ok(())
}

fn check_body(document: &Value, method: &Value, operation: &OperationSpec) -> Result<(), String> {
    if operation.body.is_empty() {
        return Ok(());
    }
    let schema = method
        .get("requestBody")
        .and_then(|body| body.get("content"))
        .and_then(|content| content.get("application/json"))
        .and_then(|json| json.get("schema"))
        .ok_or_else(|| format!("{} lost its JSON request body", operation.id))?;
    require_fields(
        resolve(document, schema),
        operation.body,
        &format!("{} request body", operation.id),
    )
}

fn check_response(
    document: &Value,
    method: &Value,
    operation: &OperationSpec,
) -> Result<(), String> {
    let response = method
        .get("responses")
        .and_then(|responses| responses.get(operation.success.to_string()))
        .ok_or_else(|| {
            format!(
                "{} no longer responds with {}",
                operation.id, operation.success
            )
        })?;
    if operation.response == ResponseKind::Sse {
        if response.pointer("/content/text~1event-stream").is_none() {
            return Err(format!("{} is no longer an SSE response", operation.id));
        }
        return Ok(());
    }
    if operation.response == ResponseKind::Empty {
        return Ok(());
    }
    let raw_schema = response
        .pointer("/content/application~1json/schema")
        .ok_or_else(|| format!("{} no longer returns JSON", operation.id))?;
    let schema = resolve(document, raw_schema);
    match operation.schema {
        SchemaCheck::None => Ok(()),
        SchemaCheck::Inline => require_fields(
            schema,
            operation.required,
            &format!("{} response", operation.id),
        ),
        SchemaCheck::Ref(name) => {
            require_ref(raw_schema, name, operation.id)?;
            require_schema_fields(document, name, operation.required)
        }
        SchemaCheck::EnvelopeRef(name) => {
            require_ref(property(schema, "data", operation.id)?, name, operation.id)?;
            require_schema_fields(document, name, operation.required)
        }
        SchemaCheck::EnvelopeItems(name) => {
            let items = property(schema, "data", operation.id)?
                .get("items")
                .ok_or_else(|| format!("{} data is no longer an array", operation.id))?;
            require_ref(items, name, operation.id)?;
            require_schema_fields(document, name, operation.required)
        }
        SchemaCheck::PropertyRef(prop, name) => {
            require_ref(property(schema, prop, operation.id)?, name, operation.id)?;
            require_schema_fields(document, name, operation.required)
        }
        SchemaCheck::PropertyItems(prop, name) => {
            let items = property(schema, prop, operation.id)?
                .get("items")
                .ok_or_else(|| format!("{} {prop} is no longer an array", operation.id))?;
            require_ref(items, name, operation.id)?;
            require_schema_fields(document, name, operation.required)
        }
    }
}

fn resolve<'a>(document: &'a Value, mut schema: &'a Value) -> &'a Value {
    for _ in 0..8 {
        let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
            return schema;
        };
        let Some(name) = reference.strip_prefix("#/components/schemas/") else {
            return schema;
        };
        let Some(next) = document
            .get("components")
            .and_then(|components| components.get("schemas"))
            .and_then(|schemas| schemas.get(name))
        else {
            return schema;
        };
        schema = next;
    }
    schema
}

fn property<'a>(schema: &'a Value, name: &str, operation_id: &str) -> Result<&'a Value, String> {
    schema
        .get("properties")
        .and_then(|properties| properties.get(name))
        .ok_or_else(|| format!("{operation_id} response lost {name}"))
}

fn require_ref(schema: &Value, name: &str, operation_id: &str) -> Result<(), String> {
    let expected = format!("#/components/schemas/{name}");
    match schema.get("$ref").and_then(Value::as_str) {
        Some(actual) if actual == expected => Ok(()),
        actual => Err(format!(
            "{operation_id} expected $ref {expected}, found {actual:?}"
        )),
    }
}

fn require_schema_fields(document: &Value, name: &str, fields: &[&str]) -> Result<(), String> {
    if fields.is_empty() {
        return Ok(());
    }
    let schema = document
        .get("components")
        .and_then(|components| components.get("schemas"))
        .and_then(|schemas| schemas.get(name))
        .ok_or_else(|| format!("schema {name} no longer exists"))?;
    require_fields(schema, fields, name)
}

fn require_fields(schema: &Value, fields: &[&str], context: &str) -> Result<(), String> {
    let required: BTreeSet<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{context} no longer declares properties"))?;
    for field in fields {
        if !properties.contains_key(*field) {
            return Err(format!("{context} no longer declares {field}"));
        }
        if !required.contains(field) {
            return Err(format!("{context} no longer requires {field}"));
        }
    }
    Ok(())
}

#[test]
fn every_committed_operation_matches_the_document() -> Test {
    let document = document()?;
    for operation in OPERATIONS {
        let method = method_entry(&document, operation).map_err(Box::<dyn Error>::from)?;
        let id = method
            .get("operationId")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{} has no operationId", operation.path))?;
        assert_eq!(
            id,
            operation.id,
            "operation id changed at {} {}",
            operation.method.as_str(),
            operation.path
        );
        check_path_parameters(method, operation).map_err(Box::<dyn Error>::from)?;
        check_query(method, operation).map_err(Box::<dyn Error>::from)?;
        check_body(&document, method, operation).map_err(Box::<dyn Error>::from)?;
        check_response(&document, method, operation).map_err(Box::<dyn Error>::from)?;
    }
    Ok(())
}

#[test]
fn the_operation_table_has_no_duplicates() {
    let ids: BTreeSet<&str> = OPERATIONS.iter().map(|operation| operation.id).collect();
    assert_eq!(ids.len(), OPERATIONS.len());
    let paths: BTreeSet<(&str, &str)> = OPERATIONS
        .iter()
        .map(|operation| (operation.method.as_str(), operation.path))
        .collect();
    assert_eq!(paths.len(), OPERATIONS.len());
}

/// Workflow parity fields are optional on the wire, so the required-field check
/// cannot see them. The client reads them anyway; their disappearance is drift.
#[test]
fn optional_parity_fields_the_client_reads_stay_in_the_document() -> Test {
    let document = document()?;
    for (schema, fields) in [
        (
            "Task.Info",
            vec![
                "usage",
                "attempt",
                "stalled",
                "stallRestarted",
                "waitingUntil",
            ],
        ),
        ("Workflow.Run", vec!["waitingUntil", "projection"]),
        (
            "Workflow.Projection",
            vec!["agents", "tokens", "projectedTokens"],
        ),
        ("Task.Usage", vec!["cost", "tokens"]),
    ] {
        let value = document
            .pointer(&format!("/components/schemas/{schema}"))
            .ok_or_else(|| format!("schema {schema} no longer exists"))?;
        let properties = object_properties(value)
            .ok_or_else(|| format!("schema {schema} no longer declares properties"))?;
        for field in fields {
            if !properties.contains_key(field) {
                return Err(format!("schema {schema} no longer declares {field}").into());
            }
        }
    }
    Ok(())
}

/// Request fields the client sends that the document marks optional.
#[test]
fn optional_request_fields_the_client_sends_stay_in_the_document() -> Test {
    let document = document()?;
    for (operation_id, fields) in [
        ("workflow.start", vec!["script", "path", "input"]),
        ("workflow.save", vec!["name", "scope"]),
        ("session.create", vec!["location", "agent", "model"]),
        ("session.prompt", vec!["files", "id"]),
        ("session.update", vec!["title", "metadata"]),
        ("session.synthetic", vec!["description", "metadata"]),
        ("integration.custom.connect", vec!["key"]),
    ] {
        let path = document
            .get("paths")
            .and_then(Value::as_object)
            .and_then(|paths| {
                paths.values().find(|entry| {
                    entry.as_object().is_some_and(|methods| {
                        methods.values().any(|method| {
                            method.get("operationId").and_then(Value::as_str) == Some(operation_id)
                        })
                    })
                })
            })
            .ok_or_else(|| format!("{operation_id} no longer exists"))?;
        let method = path
            .as_object()
            .and_then(|methods| {
                methods.values().find(|method| {
                    method.get("operationId").and_then(Value::as_str) == Some(operation_id)
                })
            })
            .ok_or_else(|| format!("{operation_id} no longer exists"))?;
        let schema = method
            .pointer("/requestBody/content/application~1json/schema")
            .ok_or_else(|| format!("{operation_id} lost its JSON request body"))?;
        let properties = object_properties(resolve(&document, schema))
            .ok_or_else(|| format!("{operation_id} body has no properties"))?;
        for field in fields {
            if !properties.contains_key(field) {
                return Err(format!("{operation_id} no longer accepts {field}").into());
            }
        }
    }
    Ok(())
}

#[test]
fn the_only_location_query_is_the_deep_object() -> Test {
    let document = document()?;
    let location = document
        .get("paths")
        .and_then(|paths| paths.get("/api/location"))
        .and_then(|path| path.get("get"))
        .and_then(|method| method.get("parameters"))
        .and_then(Value::as_array)
        .ok_or("/api/location has no parameters")?;
    let parameter = location
        .iter()
        .find(|parameter| parameter.get("name").and_then(Value::as_str) == Some(PARAMETER))
        .ok_or("location parameter disappeared")?;
    let properties = parameter
        .get("schema")
        .and_then(object_properties)
        .ok_or("location has no properties")?;
    check_property_set(properties).map_err(Box::<dyn Error>::from)?;
    Ok(())
}

#[test]
fn session_message_list_has_a_next_only_cursor() -> Test {
    let document = document()?;
    let method = method_entry(&document, &SESSION_MESSAGES).map_err(Box::<dyn Error>::from)?;
    let query: Vec<_> = parameters(method)
        .into_iter()
        .filter(|parameter| parameter["in"] == "query")
        .collect();
    let query_names: BTreeSet<_> = query
        .iter()
        .filter_map(|parameter| parameter["name"].as_str())
        .collect();
    assert_eq!(query.len(), 3);
    assert_eq!(query_names, BTreeSet::from(["limit", "order", "cursor"]));
    assert!(query.iter().all(|parameter| parameter["required"] == false));

    let raw_schema = method
        .pointer("/responses/200/content/application~1json/schema")
        .ok_or("session.message.list has no JSON success schema")?;
    let schema = resolve(&document, raw_schema);
    require_fields(schema, &["data", "cursor"], SESSION_MESSAGES.id)
        .map_err(Box::<dyn Error>::from)?;
    let cursor = property(schema, "cursor", SESSION_MESSAGES.id).map_err(Box::<dyn Error>::from)?;
    assert_eq!(cursor["type"], "object");
    assert_eq!(cursor["required"], serde_json::json!(["next"]));
    assert_eq!(cursor["additionalProperties"], false);
    let properties = object_properties(cursor).ok_or("cursor has no properties")?;
    let names: BTreeSet<_> = properties.keys().map(String::as_str).collect();
    assert_eq!(names, BTreeSet::from(["next"]));
    let next = property(cursor, "next", SESSION_MESSAGES.id).map_err(Box::<dyn Error>::from)?;
    assert_eq!(
        next["anyOf"],
        serde_json::json!([{"type": "string"}, {"type": "null"}])
    );
    Ok(())
}

/// Launch consent binds to the bytes that run only while the server accepts
/// the approved digest on `workflow.start`.
#[test]
fn workflow_start_accepts_the_approved_digest() -> Test {
    let document = document()?;
    let method = method_entry(&document, &WORKFLOW_START).map_err(Box::<dyn Error>::from)?;
    let schema = method
        .pointer("/requestBody/content/application~1json/schema")
        .ok_or("workflow.start lost its JSON request body")?;
    let properties = object_properties(resolve(&document, schema))
        .ok_or("workflow.start body no longer declares properties")?;
    assert!(properties.contains_key("digest"), "{properties:?}");
    Ok(())
}

#[test]
fn workflow_start_args_are_optional_and_preserve_explicit_null() -> Test {
    let document = document()?;
    let method = method_entry(&document, &WORKFLOW_START).map_err(Box::<dyn Error>::from)?;
    let schema = resolve(
        &document,
        &method["requestBody"]["content"]["application/json"]["schema"],
    );
    let properties = object_properties(schema).ok_or("workflow.start lost its properties")?;
    assert!(properties.contains_key("args"));
    assert!(
        !schema["required"]
            .as_array()
            .ok_or("missing required list")?
            .contains(&serde_json::json!("args"))
    );

    let mut request = plasma_protocol::WorkflowStartRequest {
        workflow: "review".into(),
        input: Some("fallback".into()),
        args: None,
        script: None,
        path: None,
        digest: None,
    };
    assert!(serde_json::to_value(&request)?.get("args").is_none());
    request.args = Some(serde_json::Value::Null);
    assert_eq!(
        serde_json::to_value(&request)?.get("args"),
        Some(&serde_json::Value::Null)
    );
    Ok(())
}

#[test]
fn shell_requires_exactly_one_command_mode() -> Test {
    let document = document()?;
    let schema = &document["paths"]["/api/session/{sessionID}/shell"]["post"]["requestBody"]["content"]
        ["application/json"]["schema"];
    assert_eq!(schema["properties"]["command"]["type"], "string");
    assert_eq!(schema["properties"]["backgroundCommand"]["type"], "string");
    assert_eq!(
        schema["oneOf"],
        serde_json::json!([
            {"required": ["command"]},
            {"required": ["backgroundCommand"]}
        ])
    );
    assert_eq!(schema["additionalProperties"], false);
    Ok(())
}

#[test]
fn context_categories_allow_optional_item_details() -> Test {
    let document = document()?;
    let category = &document["components"]["schemas"]["SessionContextBreakdown.Info"]["properties"]
        ["categories"]["items"];
    assert_eq!(category["properties"]["items"]["type"], "array");
    assert_eq!(
        category["properties"]["items"]["default"],
        serde_json::json!([])
    );
    assert_eq!(
        category["properties"]["items"]["items"]["required"],
        serde_json::json!(["label", "tokens"])
    );
    let required = category["required"]
        .as_array()
        .ok_or("missing category requirements")?;
    assert!(!required.contains(&serde_json::json!("items")));
    let old: plasma_protocol::types::ContextCategory = serde_json::from_value(serde_json::json!({
        "category": "conversation", "tokens": 3
    }))?;
    assert!(old.items.is_empty());
    let detailed: plasma_protocol::types::ContextCategory =
        serde_json::from_value(serde_json::json!({
            "category": "conversation", "tokens": 3, "items": [{"label": "User 1", "tokens": 3}]
        }))?;
    assert_eq!(detailed.items[0].tokens, detailed.tokens);
    Ok(())
}

#[test]
fn reasoning_history_ordinal_is_an_optional_nonnegative_integer() -> Test {
    use plasma_protocol::types::AssistantPart;

    let document = document()?;
    let schema = &document["components"]["schemas"]["Session.Message.Assistant.Reasoning"];
    assert_eq!(schema["properties"]["ordinal"]["type"], "integer");
    assert_eq!(schema["properties"]["ordinal"]["minimum"], 0);
    let required = schema["required"]
        .as_array()
        .ok_or("missing reasoning history requirements")?;
    assert!(!required.contains(&serde_json::json!("ordinal")));
    for (wire, expected) in [
        (
            r#"{"type":"reasoning","text":"visible","ordinal":7}"#,
            Some(7),
        ),
        (r#"{"type":"reasoning","text":"visible"}"#, None),
    ] {
        let part: AssistantPart = serde_json::from_str(wire)?;
        assert!(matches!(part, AssistantPart::Reasoning { ordinal, .. } if ordinal == expected));
    }
    assert_eq!(schema["properties"]["hidden"]["type"], "boolean");
    assert!(!required.contains(&serde_json::json!("hidden")));
    for (wire, expected) in [
        (
            r#"{"type":"reasoning","text":"","ordinal":0,"hidden":true}"#,
            Some(true),
        ),
        (r#"{"type":"reasoning","text":"visible"}"#, None),
    ] {
        let part: AssistantPart = serde_json::from_str(wire)?;
        assert!(matches!(part, AssistantPart::Reasoning { hidden, .. } if hidden == expected));
    }
    Ok(())
}
