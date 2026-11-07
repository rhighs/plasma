use plasma_provider::{Message, Part, Role};
use serde_json::{Value, json};

/// Projected history as model input. A tool call without a recorded result
/// gets an `interrupted` error result, because every wire requires one. A
/// call cut off mid-arguments keeps its partial JSON as a string, which wires
/// reject, so it goes out as an empty object.
pub(crate) fn request(msgs: &[plasma_store::Message]) -> Vec<Message> {
    let mut out = Vec::new();
    for m in msgs {
        let mut parts = Vec::new();
        let mut results = Vec::new();
        for p in &m.parts {
            let s = |k: &str| p.data.get(k).and_then(Value::as_str).map(str::to_owned);
            match p.kind.as_str() {
                "text" => parts.extend(s("text").filter(|t| !t.is_empty()).map(Part::Text)),
                "file" => parts.push(Part::Text(format!(
                    "<file path=\"{}\">\n{}\n</file>",
                    s("path").unwrap_or_default(),
                    s("text").unwrap_or_default()
                ))),
                "reasoning" => parts.push(Part::Reasoning {
                    text: s("text").unwrap_or_default(),
                    signature: s("signature").filter(|x| !x.is_empty()),
                }),
                "tool" => {
                    let id = s("call_id").unwrap_or_default();
                    parts.push(Part::ToolCall {
                        id: id.clone(),
                        name: s("name").unwrap_or_default(),
                        input: p
                            .data
                            .get("input")
                            .filter(|v| v.is_object())
                            .cloned()
                            .unwrap_or_else(|| json!({})),
                    });
                    results.push(Part::ToolResult {
                        id,
                        output: s("output").unwrap_or_else(|| "interrupted".to_owned()),
                        is_error: s("status").as_deref() != Some("completed"),
                    });
                }
                _ => {}
            }
        }
        let role = if m.role == "assistant" {
            Role::Assistant
        } else {
            Role::User
        };
        push(&mut out, role, parts);
        push(&mut out, Role::User, results);
    }
    if out.first().is_some_and(|m| m.role == Role::Assistant) {
        out.insert(
            0,
            Message {
                role: Role::User,
                parts: vec![Part::Text("I ran a shell command.".to_owned())],
            },
        );
    }
    out
}

fn push(out: &mut Vec<Message>, role: Role, parts: Vec<Part>) {
    if parts.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.role == role => last.parts.extend(parts),
        _ => out.push(Message { role, parts }),
    }
}
