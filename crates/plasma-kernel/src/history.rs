use std::collections::BTreeMap;
use std::path::PathBuf;

use plasma_provider::{Message, Part, Role};
use serde_json::{Value, json};

use crate::agent;

/// The newest tool results kept whole. Older ones are cleared in batches of
/// `BATCH`, so the cached request prefix changes once per batch.
pub(crate) const KEEP: usize = 12;
pub(crate) const BATCH: usize = 8;
/// Re-running these would ask the user again or rerun a subagent.
pub(crate) const KEPT_TOOLS: [&str; 2] = [agent::NAME, "question"];
pub(crate) const UNCHANGED: &str = "File unchanged since your read at step";

/// Projected history as model input, from the latest compaction summary on.
/// A tool call without a recorded result gets an `interrupted` error result,
/// because every wire requires one. A call cut off mid-arguments keeps its
/// partial JSON as a string, which wires reject, so it goes out as an empty
/// object. With `clear`, the output of every tool result older than the
/// newest `KEEP` is replaced in whole batches by a pointer to re-run it.
/// Reasoning goes only to the model that wrote it: another model cannot read
/// a provider's signed or encrypted thinking.
pub(crate) fn request(msgs: &[plasma_store::Message], clear: bool, model: &str) -> Vec<Message> {
    let (summary, msgs) = since_summary(msgs);
    let n = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| clearable(p))
        .count();
    let cut = if clear {
        n.saturating_sub(KEEP) / BATCH * BATCH
    } else {
        0
    };
    let mut seen = 0;
    let mut out = Vec::new();
    if let Some(s) = summary {
        out.push(Message {
            role: Role::User,
            parts: vec![Part::Text(format!(
                "This session continues from a summary of earlier work:\n\n{s}"
            ))],
        });
    }
    for m in msgs {
        if m.data.get("denied").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let own = m.data.get("model").and_then(Value::as_str) == Some(model);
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
                "reasoning" if !own => {}
                "reasoning" if s("redacted").is_some() => {
                    parts.extend(s("redacted").map(Part::Redacted));
                }
                "reasoning" => parts.push(Part::Reasoning {
                    text: s("text").unwrap_or_default(),
                    signature: s("signature").filter(|x| !x.is_empty()),
                }),
                "tool" => {
                    let id = s("call_id").unwrap_or_default();
                    let name = s("name").unwrap_or_default();
                    let mut output = s("output").unwrap_or_else(|| "interrupted".to_owned());
                    if clearable(p) {
                        let note = format!(
                            "[output cleared: {name} {}; re-run if needed]",
                            subject(&p.data["input"])
                        );
                        if seen < cut && output.len() > note.len() {
                            output = note;
                        }
                        seen += 1;
                    }
                    parts.push(Part::ToolCall {
                        id: id.clone(),
                        name,
                        input: p
                            .data
                            .get("input")
                            .filter(|v| v.is_object())
                            .cloned()
                            .unwrap_or_else(|| json!({})),
                    });
                    results.push(Part::ToolResult {
                        id,
                        output,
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

/// The latest compaction summary and the messages after it.
pub(crate) fn since_summary(
    msgs: &[plasma_store::Message],
) -> (Option<&str>, &[plasma_store::Message]) {
    let Some(i) = msgs.iter().rposition(|m| m.role == "compaction") else {
        return (None, msgs);
    };
    let summary = msgs[i]
        .parts
        .iter()
        .find_map(|p| p.data.get("text").and_then(Value::as_str));
    (summary, &msgs[i + 1..])
}

/// The step of the newest full read of `path`, when its output was `text`,
/// nothing wrote `path` since, and it is among the newest `KEEP` tool results,
/// so neither clearing path has hidden it from the model. Steps count every
/// model call of the session from 1.
pub(crate) fn read_before(msgs: &[plasma_store::Message], path: &str, text: &str) -> Option<usize> {
    let start = msgs.len() - since_summary(msgs).1.len();
    let mut step = 0;
    let mut calls = Vec::new();
    for (i, m) in msgs.iter().enumerate() {
        if m.role == "assistant" {
            step += 1;
        }
        if i >= start {
            calls.extend(
                m.parts
                    .iter()
                    .filter(|p| p.kind == "tool")
                    .map(|p| (step, &p.data)),
            );
        }
    }
    let n = calls.len();
    for (i, (step, d)) in calls.iter().enumerate().rev() {
        if d["input"]["path"] != path {
            continue;
        }
        let out = d["output"].as_str().unwrap_or_default();
        match d["name"].as_str() {
            Some("write" | "edit") => return None,
            Some("read")
                if d["status"] == "completed"
                    && d["input"].get("offset").is_none()
                    && d["input"].get("limit").is_none()
                    && !out.starts_with(UNCHANGED) =>
            {
                return (out == text && i + KEEP >= n).then_some(*step);
            }
            _ => {}
        }
    }
    None
}

/// The `mtime` each file had when this session's newest read, write, edit or
/// change reminder of it saw it, by resolved path, over the whole session.
pub(crate) fn stamps(msgs: &[plasma_store::Message]) -> BTreeMap<PathBuf, u64> {
    msgs.iter()
        .filter(|m| m.data.get("denied").and_then(Value::as_bool) != Some(true))
        .flat_map(|m| &m.parts)
        .filter_map(|p| {
            let f = p.data.get("file")?;
            Some((PathBuf::from(f["path"].as_str()?), f["mtime"].as_u64()?))
        })
        .collect()
}

fn clearable(p: &plasma_store::Part) -> bool {
    p.kind == "tool"
        && p.data["name"]
            .as_str()
            .is_some_and(|n| !KEPT_TOOLS.contains(&n))
}

/// What a call acted on, short enough for a cleared-output note.
fn subject(input: &Value) -> String {
    let s = ["path", "pattern", "command"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .unwrap_or_default();
    let line = s.lines().next().unwrap_or_default();
    match line.char_indices().nth(60) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line.to_owned(),
    }
}

pub(crate) fn push(out: &mut Vec<Message>, role: Role, parts: Vec<Part>) {
    if parts.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.role == role => last.parts.extend(parts),
        _ => out.push(Message { role, parts }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn assistant(model: &str, enc: &str) -> plasma_store::Message {
        plasma_store::Message {
            id: format!("m-{model}"),
            session_id: "s".into(),
            role: "assistant".into(),
            data: json!({ "model": model }),
            created: 0,
            parts: vec![
                plasma_store::Part {
                    id: "reasoning".into(),
                    kind: "reasoning".into(),
                    data: json!({ "text": "plan", "signature": enc }),
                },
                plasma_store::Part {
                    id: "text".into(),
                    kind: "text".into(),
                    data: json!({ "text": "ok" }),
                },
            ],
        }
    }

    #[test]
    fn reasoning_goes_back_only_to_the_model_that_wrote_it() {
        let msgs = [
            assistant("chatgpt/gpt", "enc"),
            assistant("anthropic/claude", "sig"),
        ];
        let kept: Vec<_> = request(&msgs, false, "anthropic/claude")
            .into_iter()
            .flat_map(|m| m.parts)
            .filter_map(|p| match p {
                Part::Reasoning { signature, .. } => signature,
                _ => None,
            })
            .collect();
        assert_eq!(kept, ["sig"]);
    }
}
