use plasma_provider::{Message, Part, Role};
use serde_json::{Value, json};

use crate::agent;
use crate::runtime_stats::{self, State};

pub(crate) const KEEP: usize = 12;
pub(crate) const BATCH: usize = 8;
pub(crate) const KEPT_TOOLS: [&str; 2] = [agent::NAME, "question"];
pub(crate) const UNCHANGED: &str = "File unchanged since your read at step";
pub(crate) const DATE: &str = "date:0";
pub(crate) const THINKING_DROPPED: &str = "thinking:0";
const BRIDGE: &str = "Continue.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Thinking {
    Own,
    Prefix(String),
    Omit,
}

pub(crate) fn request(
    msgs: &[plasma_store::Message],
    clear: bool,
    model: &str,
    thinking: &Thinking,
) -> Vec<Message> {
    let mut out = render(msgs, clear, model, thinking);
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

pub(crate) fn last_state_key(msgs: &[plasma_store::Message]) -> Option<Value> {
    msgs.iter().rev().find_map(State::of).map(|s| s.key)
}

pub(crate) fn last_date(msgs: &[plasma_store::Message]) -> Option<String> {
    msgs.iter()
        .rev()
        .flat_map(|m| &m.parts)
        .find(|p| p.id == DATE)
        .and_then(|p| p.data["text"].as_str())
        .map(str::to_owned)
}

fn cut(n: usize) -> usize {
    n.saturating_sub(KEEP) / BATCH * BATCH
}

fn note(name: &str, input: &Value) -> String {
    format!(
        "[output cleared: {name} {}; re-run if needed]",
        subject(input)
    )
}

fn render(
    msgs: &[plasma_store::Message],
    clear: bool,
    model: &str,
    thinking: &Thinking,
) -> Vec<Message> {
    let (summary, msgs) = since_summary(msgs);
    let dropped = msgs
        .iter()
        .rposition(|m| m.parts.iter().any(|p| p.id == THINKING_DROPPED));
    let n = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| clearable(p))
        .count();
    let cut = if clear { cut(n) } else { 0 };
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
    for (i, m) in msgs.iter().enumerate() {
        if m.data.get("denied").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let own = m.data.get("model").and_then(Value::as_str) == Some(model);
        let thinks = own
            && dropped.is_none_or(|at| i > at)
            && match thinking {
                Thinking::Own => true,
                Thinking::Prefix(id) => {
                    m.data["prefix"] == id.as_str() && (!clear || self::cut(seen) == cut)
                }
                Thinking::Omit => false,
            };
        let mut parts = Vec::new();
        let mut results = Vec::new();
        for p in &m.parts {
            let s = |k: &str| p.data.get(k).and_then(Value::as_str).map(str::to_owned);
            match p.kind.as_str() {
                "text" => {
                    let Some(text) = s("text").filter(|t| !t.is_empty()) else {
                        continue;
                    };
                    parts.push(Part::Text(text));
                    parts.extend(s("phase").filter(|_| own).map(Part::Phase));
                }
                "file" => parts.push(Part::Text(format!(
                    "<file path=\"{}\">\n{}\n</file>",
                    s("path").unwrap_or_default(),
                    s("text").unwrap_or_default()
                ))),
                "image" => parts.extend(
                    s("media_type")
                        .zip(s("data"))
                        .map(|(media_type, data)| Part::Image { media_type, data }),
                ),
                "reasoning" if !thinks => {}
                "reasoning" if s("redacted").is_some() => {
                    parts.extend(s("redacted").map(Part::Redacted));
                }
                "reasoning" if p.data["details"].is_array() => {
                    let details = p.data["details"].as_array().cloned();
                    parts.extend(details.map(Part::ReasoningDetails));
                }
                "reasoning" => parts.push(Part::Reasoning {
                    text: s("text").unwrap_or_default(),
                    signature: s("signature").filter(|x| !x.is_empty()),
                }),
                "tool" => {
                    let id = s("call_id").unwrap_or_default();
                    let name = s("name").unwrap_or_default();
                    let mut output = s("output").unwrap_or_else(|| "interrupted".to_owned());
                    let mut cleared = false;
                    if clearable(p) {
                        let note = note(&name, &p.data["input"]);
                        if seen < cut && output.len() > note.len() {
                            output = note;
                            cleared = true;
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
                        extra: p.data.get("extra").filter(|_| own).cloned(),
                    });
                    results.push(Part::ToolResult {
                        id,
                        output,
                        is_error: s("status").as_deref() != Some("completed"),
                    });
                    if !cleared && let Some(images) = p.data["metadata"]["images"].as_array() {
                        results.extend(images.iter().filter_map(|i| {
                            Some(Part::Image {
                                media_type: i["media_type"].as_str()?.to_owned(),
                                data: i["data"].as_str()?.to_owned(),
                            })
                        }));
                    }
                }
                _ => {}
            }
        }
        let role = if m.role == "assistant" {
            Role::Assistant
        } else {
            Role::User
        };
        if let Some(state) = State::of(m) {
            runtime_stats::attach(&mut out, &state);
        }
        push(&mut out, role, parts);
        push(&mut out, Role::User, results);
    }
    out
}

pub(crate) fn retained(msgs: &[Message]) -> u64 {
    msgs.iter()
        .flat_map(|m| &m.parts)
        .map(|part| match part {
            Part::Text(text) | Part::ToolResult { output: text, .. } => {
                crate::prompt::estimate(text) as u64
            }
            Part::ToolCall { name, input, .. } => {
                crate::prompt::estimate(name) as u64
                    + crate::prompt::estimate(&input.to_string()) as u64
            }
            Part::Image { .. } => 1600,
            Part::Reasoning { .. }
            | Part::Redacted(_)
            | Part::ReasoningDetails(_)
            | Part::Phase(_) => 0,
        })
        .sum()
}

fn tools(msgs: &[Message]) -> Vec<(&str, &Value, &str)> {
    let parts = || msgs.iter().flat_map(|m| &m.parts);
    let calls = parts().filter_map(|p| match p {
        Part::ToolCall { name, input, .. } => Some((name.as_str(), input)),
        _ => None,
    });
    let outs = parts().filter_map(|p| match p {
        Part::ToolResult { output, .. } => Some(output.as_str()),
        _ => None,
    });
    calls
        .zip(outs)
        .filter(|((name, _), _)| !KEPT_TOOLS.contains(name))
        .map(|((name, input), out)| (name, input, out))
        .collect()
}

pub(crate) fn growth(
    sent: &[Message],
    new: &[plasma_store::Message],
    clear: bool,
    model: &str,
    thinking: &Thinking,
) -> u64 {
    let added = render(new, false, model, thinking);
    let bridge = if sent.last().is_some_and(|m| m.role == Role::Assistant)
        && added.first().is_some_and(|m| m.role == Role::Assistant)
    {
        crate::prompt::estimate(BRIDGE) as u64
    } else {
        0
    };
    let mut grown = retained(&added) + bridge;
    if clear {
        let old = tools(sent);
        let all: Vec<_> = old.iter().copied().chain(tools(&added)).collect();
        for (name, input, out) in &all[cut(old.len())..cut(all.len())] {
            let note = note(name, input);
            if out.len() > note.len() {
                let saved = crate::prompt::estimate(out) - crate::prompt::estimate(&note);
                grown = grown.saturating_sub(saved as u64);
            }
        }
    }
    grown
}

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

pub(crate) fn read_before(tail: &[(i64, Value)], path: &str, text: &str) -> Option<i64> {
    for (ord, d) in tail.iter().rev() {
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
                return (out == text).then_some(*ord);
            }
            _ => {}
        }
    }
    None
}

fn clearable(p: &plasma_store::Part) -> bool {
    p.kind == "tool"
        && p.data["name"]
            .as_str()
            .is_some_and(|n| !KEPT_TOOLS.contains(&n))
}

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

pub(crate) fn bridge() -> Message {
    Message {
        role: Role::User,
        parts: vec![Part::Text(BRIDGE.to_owned())],
    }
}

pub(crate) fn push(out: &mut Vec<Message>, role: Role, parts: Vec<Part>) {
    if parts.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.role == role && role == Role::User => last.parts.extend(parts),
        Some(last) if last.role == Role::Assistant && role == Role::Assistant => {
            out.push(bridge());
            out.push(Message { role, parts });
        }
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
                    updated: 0,
                },
                plasma_store::Part {
                    id: "text".into(),
                    kind: "text".into(),
                    data: json!({ "text": "ok" }),
                    updated: 0,
                },
            ],
        }
    }

    #[test]
    fn reasoning_goes_back_only_to_the_model_that_wrote_it() {
        let msgs = [
            assistant("openai/gpt", "enc"),
            assistant("openrouter/claude", "sig"),
        ];
        let kept: Vec<_> = request(&msgs, false, "openrouter/claude", &Thinking::Own)
            .into_iter()
            .flat_map(|m| m.parts)
            .filter_map(|p| match p {
                Part::Reasoning { signature, .. } => signature,
                _ => None,
            })
            .collect();
        assert_eq!(kept, ["sig"]);
    }

    #[test]
    fn phase_goes_back_only_to_the_model_that_wrote_it() {
        let mut msg = assistant("openai/gpt", "enc");
        msg.parts[1].data["phase"] = json!("commentary");
        let sent = |model: &str| -> Vec<Part> {
            request(std::slice::from_ref(&msg), false, model, &Thinking::Omit)
                .into_iter()
                .filter(|m| m.role == Role::Assistant)
                .flat_map(|m| m.parts)
                .collect()
        };
        let text = Part::Text("ok".into());
        assert_eq!(
            sent("openai/gpt"),
            [text.clone(), Part::Phase("commentary".into())]
        );
        assert_eq!(sent("openrouter/claude"), [text]);
    }

    #[test]
    fn a_prefix_or_a_dropped_notice_decides_which_thinking_goes_back() {
        let from = |prefix: Option<&str>, sig: &str| {
            let mut msg = assistant("m", sig);
            msg.data["prefix"] = json!(prefix);
            msg
        };
        let mut msgs = vec![
            from(None, "old"),
            from(Some("a"), "a1"),
            from(Some("b"), "b1"),
            from(Some("a"), "a2"),
        ];
        let sent = |msgs: &[plasma_store::Message], thinking: &Thinking| -> Vec<String> {
            request(msgs, false, "m", thinking)
                .into_iter()
                .flat_map(|m| m.parts)
                .filter_map(|p| match p {
                    Part::Reasoning { signature, .. } => signature,
                    _ => None,
                })
                .collect()
        };
        let a = Thinking::Prefix("a".into());
        assert_eq!(sent(&msgs, &a), ["a1", "a2"]);
        assert_eq!(sent(&msgs, &Thinking::Own), ["old", "a1", "b1", "a2"]);
        assert!(sent(&msgs, &Thinking::Omit).is_empty());

        let mut notice = turn("user", 0, 0);
        notice.parts[0].id = THINKING_DROPPED.into();
        msgs.insert(3, notice);
        assert_eq!(sent(&msgs, &a), ["a2"]);
        assert_eq!(sent(&msgs, &Thinking::Own), ["a2"]);
    }

    fn turn(role: &str, i: usize, tools: usize) -> plasma_store::Message {
        let names = ["read", "shell", "agent", "grep", "question"];
        let mut parts = vec![plasma_store::Part {
            id: "text".into(),
            kind: "text".into(),
            data: json!({ "text": format!("step {i} {}", "t".repeat(i % 7 * 9)) }),
            updated: 0,
        }];
        parts.extend((0..tools).map(|j| {
            let name = names[(i + j) % names.len()];
            plasma_store::Part {
                id: format!("tool:{i}-{j}"),
                kind: "tool".into(),
                data: json!({
                    "call_id": format!("c{i}-{j}"),
                    "name": name,
                    "input": { "path": format!("src/file-{i}-{j}.rs"), "pattern": "p" },
                    "status": "completed",
                    "output": "o".repeat(30 + (i * 53 + j * 17) % 900),
                }),
                updated: 0,
            }
        }));
        plasma_store::Message {
            id: format!("m{i}"),
            session_id: "s".into(),
            role: role.into(),
            data: json!({}),
            created: 0,
            parts,
        }
    }

    #[test]
    fn tool_images_follow_their_result() {
        let mut msg = turn("assistant", 0, 1);
        msg.parts[1].data["metadata"] = json!({
            "images": [{ "media_type": "image/png", "data": "iVBORw0K" }]
        });
        let parts: Vec<_> = request(&[msg], false, "m", &Thinking::Own)
            .into_iter()
            .flat_map(|m| m.parts)
            .collect();
        let at = parts
            .iter()
            .position(|p| matches!(p, Part::ToolResult { .. }))
            .unwrap_or(usize::MAX);
        assert!(
            matches!(
                parts.get(at + 1),
                Some(Part::Image { media_type, data }) if media_type == "image/png" && data == "iVBORw0K"
            ),
            "{parts:?}"
        );
    }

    #[test]
    fn prompt_images_render_as_image_parts() {
        let mut msg = turn("user", 0, 0);
        msg.parts.push(plasma_store::Part {
            id: "image:0".into(),
            kind: "image".into(),
            data: json!({ "media_type": "image/png", "data": "iVBORw0K" }),
            updated: 0,
        });
        let parts: Vec<_> = request(&[msg], false, "m", &Thinking::Own)
            .into_iter()
            .flat_map(|m| m.parts)
            .collect();
        assert!(
            matches!(
                parts.last(),
                Some(Part::Image { media_type, data }) if media_type == "image/png" && data == "iVBORw0K"
            ),
            "{parts:?}"
        );
    }

    #[test]
    fn growth_is_the_difference_between_two_full_builds() {
        for clear in [false, true] {
            for old in [0, 1, 5, 11, 12, 13, 19, 20, 21, 27, 28, 29, 40] {
                for new in [1, 2, 3, 8, 9, 15, 25] {
                    let mut msgs = vec![turn("user", 0, 0)];
                    msgs.extend((1..=old).map(|i| turn("assistant", i, i % 4)));
                    let sent = request(&msgs, clear, "m", &Thinking::Own);
                    let added: Vec<_> = (old + 1..=old + new)
                        .map(|i| turn("assistant", i, i % 5))
                        .chain([turn("user", 99, 0)])
                        .collect();
                    msgs.extend(added.iter().cloned());
                    let want = retained(&request(&msgs, clear, "m", &Thinking::Own))
                        .saturating_sub(retained(&sent));
                    assert_eq!(
                        growth(&sent, &added, clear, "m", &Thinking::Own),
                        want,
                        "clear={clear} old={old} new={new}"
                    );
                }
            }
        }
    }

    #[test]
    fn growth_of_a_session_that_starts_from_a_summary_ignores_the_summary() {
        let mut msgs = vec![
            turn("user", 0, 0),
            plasma_store::Message {
                role: "compaction".into(),
                parts: vec![plasma_store::Part {
                    id: "summary".into(),
                    kind: "summary".into(),
                    data: json!({ "text": "so far" }),
                    updated: 0,
                }],
                ..turn("user", 1, 0)
            },
        ];
        msgs.extend((2..30).map(|i| turn("assistant", i, 2)));
        let sent = request(&msgs, true, "m", &Thinking::Own);
        for k in 1..=6 {
            let added: Vec<_> = (30..30 + k).map(|i| turn("assistant", i, 3)).collect();
            let all = [msgs.as_slice(), added.as_slice()].concat();
            let want =
                retained(&request(&all, true, "m", &Thinking::Own)).saturating_sub(retained(&sent));
            assert_eq!(
                growth(&sent, &added, true, "m", &Thinking::Own),
                want,
                "k={k}"
            );
        }
    }

    fn with_state(mut msg: plasma_store::Message, own_message: bool) -> plasma_store::Message {
        msg.data["state"] = json!({
            "key": { "model": msg.id },
            "text": format!("<plasma-state step={}/>", msg.id),
            "own_message": own_message,
        });
        msg
    }

    fn sent_for(msgs: &[plasma_store::Message], next: &plasma_store::Message) -> Vec<Message> {
        let mut sent = request(msgs, false, "m", &Thinking::Own);
        if let Some(state) = State::of(next) {
            runtime_stats::attach(&mut sent, &state);
        }
        sent
    }

    #[test]
    fn a_stored_state_replays_where_it_was_sent() {
        for own in [false, true] {
            let msgs = [
                turn("user", 0, 0),
                with_state(turn("assistant", 1, 1), own),
                with_state(turn("assistant", 2, 0), own),
                with_state(turn("assistant", 3, 1), own),
                turn("assistant", 4, 1),
            ];
            let full = request(&msgs, false, "m", &Thinking::Own);
            for n in 1..msgs.len() {
                let sent = sent_for(&msgs[..n], &msgs[n]);
                assert!(
                    full.starts_with(&sent),
                    "own={own} n={n}\n{sent:#?}\n{full:#?}"
                );
            }
        }
    }

    #[test]
    fn a_failed_step_without_parts_keeps_its_state() {
        let parts =
            |msgs: &[Message]| -> Vec<Part> { msgs.iter().flat_map(|m| m.parts.clone()).collect() };
        for own in [false, true] {
            let mut failed = with_state(turn("assistant", 1, 0), own);
            failed.parts.clear();
            let msgs = [turn("user", 0, 0), failed, turn("user", 2, 0)];
            let sent = sent_for(&msgs[..1], &msgs[1]);
            let full = request(&msgs, false, "m", &Thinking::Own);
            assert!(
                parts(&full).starts_with(&parts(&sent)),
                "own={own}\n{full:#?}"
            );
            assert_eq!(parts(&full).len(), parts(&sent).len() + 1);
        }
    }

    #[test]
    fn growth_does_not_count_the_state_already_sent() {
        for own in [false, true] {
            for before in [
                vec![turn("user", 0, 0)],
                vec![turn("user", 0, 0), turn("assistant", 1, 0)],
                vec![turn("user", 0, 0), turn("assistant", 1, 1)],
            ] {
                let step = with_state(turn("assistant", 2, 1), own);
                let sent = sent_for(&before, &step);
                let all = [before, vec![step.clone()]].concat();
                let want = retained(&request(&all, false, "m", &Thinking::Own)) - retained(&sent);
                assert_eq!(
                    growth(&sent, &[step], false, "m", &Thinking::Own),
                    want,
                    "own={own}"
                );
            }
        }
    }

    fn tool(name: &str, path: &str, range: Option<(&str, i64)>, output: &str) -> Value {
        let mut input = json!({ "path": path });
        if let Some((k, v)) = range {
            input[k] = json!(v);
        }
        json!({ "name": name, "input": input, "status": "completed", "output": output })
    }

    #[test]
    fn a_read_points_back_at_the_newest_full_read_of_the_same_output() {
        let found = |tail: Vec<Value>| {
            let tail: Vec<_> = tail
                .into_iter()
                .enumerate()
                .map(|(i, d)| (i as i64, d))
                .collect();
            read_before(&tail, "a.rs", "body")
        };
        let read = || tool("read", "a.rs", None, "body");
        assert_eq!(
            found(vec![read(), tool("grep", "b.rs", None, "x")]),
            Some(0)
        );
        assert_eq!(found(vec![read(), read()]), Some(1));
        let ranged = |k| tool("read", "a.rs", Some((k, 1)), "body");
        assert_eq!(found(vec![read(), ranged("offset")]), Some(0));
        assert_eq!(found(vec![read(), ranged("limit")]), Some(0));
        assert_eq!(found(vec![read(), tool("edit", "a.rs", None, "ok")]), None);
        assert_eq!(found(vec![read(), tool("write", "a.rs", None, "ok")]), None);
        assert_eq!(found(vec![tool("read", "a.rs", None, "other")]), None);
        assert_eq!(found(vec![tool("read", "b.rs", None, "body")]), None);
        let pointer = format!("{UNCHANGED} 1; refer to that output.");
        assert_eq!(found(vec![tool("read", "a.rs", None, &pointer)]), None);
        assert_eq!(
            found(vec![read(), tool("read", "a.rs", None, &pointer)]),
            Some(0)
        );
        let mut failed = read();
        failed["status"] = json!("error");
        assert_eq!(found(vec![failed]), None);
        assert_eq!(found(vec![]), None);
    }

    #[test]
    fn consecutive_assistant_messages_insert_user_bridge_instead_of_merging() {
        let msgs = [
            turn("user", 0, 0),
            assistant("anthropic/claude", "sig1"),
            assistant("anthropic/claude", "sig2"),
        ];
        let req = request(&msgs, false, "anthropic/claude", &Thinking::Own);
        assert_eq!(req.len(), 4);
        assert_eq!(req[0].role, Role::User);
        assert_eq!(req[1].role, Role::Assistant);
        assert_eq!(req[2].role, Role::User);
        assert_eq!(req[2].parts, vec![Part::Text("Continue.".into())]);
        assert_eq!(req[3].role, Role::Assistant);
        assert!(matches!(req[1].parts.first(), Some(Part::Reasoning { .. })));
        assert!(matches!(req[3].parts.first(), Some(Part::Reasoning { .. })));
    }
}
