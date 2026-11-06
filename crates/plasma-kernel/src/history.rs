use plasma_provider::{Message, Part, Role};
use serde_json::Value;

/// Projected history as model input. A tool call without a recorded result
/// gets an `interrupted` error result, because every wire requires one.
pub(crate) fn request(msgs: &[plasma_store::Message]) -> Vec<Message> {
    let mut out = Vec::new();
    for m in msgs {
        let mut parts = Vec::new();
        let mut results = Vec::new();
        for p in &m.parts {
            let s = |k: &str| p.data.get(k).and_then(Value::as_str).map(str::to_owned);
            match p.kind.as_str() {
                "text" => parts.push(Part::Text(s("text").unwrap_or_default())),
                "reasoning" => parts.push(Part::Reasoning {
                    text: s("text").unwrap_or_default(),
                    signature: s("signature").filter(|x| !x.is_empty()),
                }),
                "tool" => {
                    let id = s("call_id").unwrap_or_default();
                    parts.push(Part::ToolCall {
                        id: id.clone(),
                        name: s("name").unwrap_or_default(),
                        input: p.data.get("input").cloned().unwrap_or(Value::Null),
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
