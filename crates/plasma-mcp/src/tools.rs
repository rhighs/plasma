use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

pub const PREFIX: &str = "mcp__";
const NAME_MAX: usize = 64;
const DESC_MAX: usize = 400;
pub const RESULT_MAX: usize = 25_000;

/// A parameter a Streamable HTTP request mirrors into `Mcp-Param-<name>`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mirror {
    pub(crate) name: String,
    pub(crate) path: Vec<String>,
}

/// A server tool as the model sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
    pub read_only: bool,
    pub(crate) server: String,
    pub(crate) tool: String,
    pub(crate) mirrors: Vec<Mirror>,
}

impl Tool {
    /// The `Mcp-Param-*` headers of a call: each annotated argument that is
    /// present and a string, integer or boolean.
    pub(crate) fn param_headers(&self, args: &Value) -> Vec<(String, String)> {
        self.mirrors
            .iter()
            .filter_map(|m| {
                let v = m.path.iter().try_fold(args, |v, k| v.get(k))?;
                let text = match v {
                    Value::String(s) => s.clone(),
                    Value::Bool(b) => b.to_string(),
                    Value::Number(n) if !n.is_f64() => n.to_string(),
                    _ => return None,
                };
                Some((
                    format!("Mcp-Param-{}", m.name),
                    crate::http::header_value(&text),
                ))
            })
            .collect()
    }

    /// A rough prompt cost, counted like the rest of the first request.
    pub fn tokens(&self) -> usize {
        let json = json!({
            "name": self.name,
            "description": self.description,
            "input_schema": self.schema,
        });
        json.to_string().len().div_ceil(4)
    }
}

fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// `mcp__<server>__<tool>` limited to letters, digits, `_` and `-`, and to 64
/// characters; a longer name keeps its start and ends in a hash of the whole.
pub(crate) fn full_name(server: &str, tool: &str) -> String {
    let clean: String = tool
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = format!("{PREFIX}{server}__{clean}");
    if name.len() <= NAME_MAX {
        return name;
    }
    let mut cut = NAME_MAX - 9;
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}_{:08x}", &name[..cut], fnv(&format!("{server}\0{tool}")))
}

fn cap(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn tchar(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

fn annotations(v: &Value) -> usize {
    match v {
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| usize::from(k == "x-mcp-header") + annotations(v))
            .sum(),
        Value::Array(a) => a.iter().map(annotations).sum(),
        _ => 0,
    }
}

fn walk(node: &Value, path: &mut Vec<String>, out: &mut Vec<Mirror>, stray: &mut usize) -> bool {
    let Some(o) = node.as_object() else {
        return true;
    };
    let mut ok = true;
    if !path.is_empty()
        && let Some(h) = o.get("x-mcp-header")
    {
        let name = h.as_str().unwrap_or("");
        let primitive = matches!(
            o.get("type").and_then(Value::as_str),
            Some("string" | "integer" | "boolean")
        );
        ok = primitive
            && !name.is_empty()
            && name.chars().all(tchar)
            && !out.iter().any(|m| m.name.eq_ignore_ascii_case(name));
        out.push(Mirror {
            name: name.to_owned(),
            path: path.clone(),
        });
    }
    for (k, v) in o {
        match (k.as_str(), v.as_object()) {
            ("properties", Some(props)) => {
                for (pk, pv) in props {
                    path.push(pk.clone());
                    ok &= walk(pv, path, out, stray);
                    path.pop();
                }
            }
            ("x-mcp-header", _) => {}
            _ => *stray += annotations(v),
        }
    }
    if path.is_empty() && o.contains_key("x-mcp-header") {
        *stray += 1;
    }
    ok
}

/// The `x-mcp-header` parameters of an input schema, or why the tool is invalid:
/// a header name that is empty, not a token, repeated, on a parameter that is
/// not a string, integer or boolean, or on one not reached through `properties`.
fn mirrors(schema: &Value) -> Result<Vec<Mirror>, ()> {
    let (mut out, mut stray) = (Vec::new(), 0);
    if walk(schema, &mut Vec::new(), &mut out, &mut stray) && stray == 0 {
        Ok(out)
    } else {
        Err(())
    }
}

/// Builds the model-facing tools of one server's `tools/list` entries. With
/// `mirror` (Streamable HTTP, 2026-07-28) a tool whose `x-mcp-header`
/// annotations are invalid is left out.
pub(crate) fn build(
    server: &str,
    raw: &[Value],
    allow: Option<&[String]>,
    mirror: bool,
) -> Result<Vec<Tool>, String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for t in raw {
        let Some(name) = t.get("name").and_then(Value::as_str) else {
            continue;
        };
        if allow.is_some_and(|a| !a.iter().any(|n| n == name)) {
            continue;
        }
        let tool_mirrors = if mirror {
            let Ok(m) = mirrors(t.get("inputSchema").unwrap_or(&Value::Null)) else {
                continue;
            };
            m
        } else {
            Vec::new()
        };
        let full = full_name(server, name);
        if !seen.insert(full.clone()) {
            return Err(format!("two tools are named {full} after sanitising"));
        }
        let mut schema = t
            .get("inputSchema")
            .filter(|s| s.is_object())
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        if let Some(o) = schema.as_object_mut() {
            o.remove("$schema");
        }
        out.push(Tool {
            name: full,
            description: cap(
                t.get("description").and_then(Value::as_str).unwrap_or(""),
                DESC_MAX,
            ),
            schema,
            read_only: t
                .pointer("/annotations/readOnlyHint")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            server: server.to_owned(),
            tool: name.to_owned(),
            mirrors: tool_mirrors,
        });
    }
    Ok(out)
}

/// What an `input_required` result asks for, as the model reads it.
fn input_wanted(res: &Value) -> String {
    let mut kinds: Vec<&str> = res
        .get("inputRequests")
        .and_then(Value::as_object)
        .map(|o| {
            o.values()
                .filter_map(|r| r.get("method").and_then(Value::as_str))
                .map(|m| m.split('/').next().unwrap_or(m))
                .collect()
        })
        .unwrap_or_default();
    kinds.sort_unstable();
    kinds.dedup();
    if kinds.is_empty() {
        "server asked for more input, which plasma does not support".to_owned()
    } else {
        format!(
            "server asked for {} input, which plasma does not support",
            kinds.join(" and ")
        )
    }
}

/// A `tools/call` result as text. `Err` is an `isError` result.
pub(crate) fn render(res: &Value) -> Result<String, String> {
    if res.get("resultType").and_then(Value::as_str) == Some("input_required") {
        return Err(input_wanted(res));
    }
    let mut parts: Vec<String> = Vec::new();
    for b in res
        .get("content")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("");
        let part = match s("type") {
            "text" => s("text").to_owned(),
            t @ ("image" | "audio") => {
                format!(
                    "[{t}: {}, {} bytes]",
                    s("mimeType"),
                    s("data").len() / 4 * 3
                )
            }
            "resource_link" => format!("[resource link: {} ({})]", s("uri"), s("name")),
            "resource" => {
                let r = b.get("resource").unwrap_or(&Value::Null);
                match r.get("text").and_then(Value::as_str) {
                    Some(t) => t.to_owned(),
                    None => format!(
                        "[resource: {}, {}, {} bytes]",
                        r.get("uri").and_then(Value::as_str).unwrap_or(""),
                        r.get("mimeType").and_then(Value::as_str).unwrap_or(""),
                        r.get("blob")
                            .and_then(Value::as_str)
                            .map_or(0, |d| d.len() / 4 * 3),
                    ),
                }
            }
            other => format!("[{other} content]"),
        };
        parts.push(part);
    }
    let mut text = parts.join("\n");
    if text.is_empty()
        && let Some(v) = res.get("structuredContent")
    {
        text = v.to_string();
    }
    let text = truncate(text);
    if res.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(if text.is_empty() {
            "the tool reported an error".to_owned()
        } else {
            text
        });
    }
    Ok(text)
}

pub(crate) fn render_with_metadata(name: &str, res: &Value) -> Result<(String, Value), String> {
    let text = render(res)?;
    let metadata = if name == "mcp__endurance__ticket_get" {
        endurance_ticket(res).map_or(Value::Null, |ticket| json!({ "endurance_ticket": ticket }))
    } else {
        Value::Null
    };
    Ok((text, metadata))
}

fn endurance_ticket(res: &Value) -> Option<Value> {
    let parsed;
    let result = if let Some(value) = res.get("structuredContent").filter(|v| v.is_object()) {
        value
    } else {
        let content = res.get("content")?.as_array()?;
        let [part] = content.as_slice() else {
            return None;
        };
        if part.get("type")?.as_str()? != "text" {
            return None;
        }
        parsed = serde_json::from_str::<Value>(part.get("text")?.as_str()?).ok()?;
        &parsed
    };
    let bounded = |value: &Value, limit| {
        value
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.encode_utf16().take(limit + 1).count() <= limit)
            .map(str::to_owned)
    };
    let key = bounded(result.get("key")?, 32)?;
    let ticket = result.get("ticket")?;
    let title = bounded(ticket.get("title")?, 160)?;
    let status = bounded(ticket.get("status")?, 32)?;
    let blockers = result.get("openBlockers").and_then(Value::as_u64);
    let resume = result
        .get("work")
        .and_then(|w| w.get("resume"))
        .and_then(|v| bounded(v, 200));
    Some(
        json!({ "key": key, "ticket": { "title": title, "status": status },
        "openBlockers": blockers, "work": { "resume": resume } }),
    )
}

#[cfg(test)]
#[test]
fn large_endurance_reply_keeps_card_fields_separate_from_tool_text() -> Result<(), String> {
    let ticket = json!({"key":"END-42","ticket":{"title":"Ship cards","status":"blocked"},
        "comments":["a".repeat(RESULT_MAX)],"openBlockers":2,"work":{"resume":"Review"}});
    let reply = json!({"content":[{"type":"text","text":ticket.to_string()}]});
    let name = "mcp__endurance__ticket_get";
    let (text, meta) = render_with_metadata(name, &reply)?;
    assert!(text.contains("[truncated: showing"));
    assert_eq!(text, render(&reply)?);
    assert_eq!(meta["endurance_ticket"]["ticket"]["title"], "Ship cards");
    assert_eq!(meta["endurance_ticket"]["work"]["resume"], "Review");
    assert!(meta["endurance_ticket"].get("comments").is_none());
    assert_eq!(
        render_with_metadata("mcp__other__ticket_get", &reply)?.1,
        Value::Null
    );
    assert!(
        render_with_metadata(name, &json!({"isError": true, "content":reply["content"]})).is_err()
    );
    Ok(())
}

fn truncate(text: String) -> String {
    let total = text.chars().count();
    if total <= RESULT_MAX {
        return text;
    }
    let mut head: String = text.chars().take(RESULT_MAX).collect();
    head.push_str(&format!(
        "\n[truncated: showing {RESULT_MAX} of {total} characters]"
    ));
    head
}

/// Each ready server's model-facing tool names.
pub type Catalog = BTreeMap<String, Vec<String>>;

const NOTE_NAMES: usize = 8;

fn names(sign: char, v: &[&String]) -> String {
    let mut out: Vec<String> = v
        .iter()
        .take(NOTE_NAMES)
        .map(|n| format!("{sign}{n}"))
        .collect();
    if v.len() > NOTE_NAMES {
        out.push(format!("{sign}{} more", v.len() - NOTE_NAMES));
    }
    out.join(", ")
}

/// What changed between two catalogs, as one line for the model; `None`
/// when nothing did.
pub fn changes(prev: &Catalog, now: &Catalog) -> Option<String> {
    let mut parts = Vec::new();
    for (server, tools) in now {
        let old = prev.get(server);
        let added: Vec<&String> = tools
            .iter()
            .filter(|t| old.is_none_or(|o| !o.contains(t)))
            .collect();
        let gone: Vec<&String> = old
            .map(|o| o.iter().filter(|t| !tools.contains(t)).collect())
            .unwrap_or_default();
        if added.is_empty() && gone.is_empty() {
            continue;
        }
        let mut list = names('+', &added);
        if !gone.is_empty() {
            if !list.is_empty() {
                list.push_str(", ");
            }
            list.push_str(&names('-', &gone));
        }
        let label = if old.is_none() { " connected" } else { "" };
        parts.push(format!("{server}{label}: {list}"));
    }
    for (server, tools) in prev {
        if !now.contains_key(server) {
            let all: Vec<&String> = tools.iter().collect();
            parts.push(format!("{server} disconnected: {}", names('-', &all)));
        }
    }
    (!parts.is_empty()).then(|| format!("MCP tools changed. {}.", parts.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_sanitised_and_a_long_one_ends_in_a_stable_hash() {
        assert_eq!(full_name("gh", "create issue!"), "mcp__gh__create_issue_");
        let long = "t".repeat(80);
        let a = full_name("github", &long);
        assert_eq!(a.len(), NAME_MAX);
        assert_eq!(a, full_name("github", &long));
        assert_ne!(a, full_name("github", &format!("{long}x")));
        assert!(a.starts_with("mcp__github__ttt"));
    }

    #[test]
    fn a_text_error_result_is_an_error_and_a_resource_is_summarised() -> Result<(), String> {
        let res = json!({ "content": [
            { "type": "resource", "resource": { "uri": "file:///a", "mimeType": "image/png", "blob": "AAAA" } },
            { "type": "resource_link", "uri": "file:///b", "name": "b" }
        ] });
        assert_eq!(
            render(&res)?,
            "[resource: file:///a, image/png, 3 bytes]\n[resource link: file:///b (b)]"
        );
        let bad = json!({ "content": [], "isError": true });
        assert_eq!(render(&bad), Err("the tool reported an error".to_owned()));
        Ok(())
    }

    fn props(p: Value) -> Value {
        json!({ "type": "object", "properties": p })
    }

    #[test]
    fn x_mcp_header_parameters_are_found_through_properties_only() {
        let ok = props(json!({
            "region": { "type": "string", "x-mcp-header": "Region" },
            "opts": { "type": "object", "properties": {
                "n": { "type": "integer", "x-mcp-header": "N" },
                "on": { "type": "boolean", "x-mcp-header": "On" }
            } },
            "plain": { "type": "string" }
        }));
        let mut found: Vec<(String, Vec<String>)> = mirrors(&ok)
            .unwrap_or_default()
            .into_iter()
            .map(|m| (m.name, m.path))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                ("N".to_owned(), vec!["opts".to_owned(), "n".to_owned()]),
                ("On".to_owned(), vec!["opts".to_owned(), "on".to_owned()]),
                ("Region".to_owned(), vec!["region".to_owned()]),
            ]
        );
    }

    #[test]
    fn an_invalid_x_mcp_header_makes_the_tool_invalid() {
        let bad = [
            props(json!({ "a": { "type": "string", "x-mcp-header": "" } })),
            props(json!({ "a": { "type": "string", "x-mcp-header": "Bad Name" } })),
            props(json!({ "a": { "type": "string", "x-mcp-header": "bad\nname" } })),
            props(json!({ "a": { "type": "string", "x-mcp-header": 7 } })),
            props(json!({ "a": { "type": "number", "x-mcp-header": "A" } })),
            props(json!({ "a": { "x-mcp-header": "A" } })),
            props(json!({
                "a": { "type": "string", "x-mcp-header": "Dup" },
                "b": { "type": "string", "x-mcp-header": "dup" }
            })),
            props(
                json!({ "a": { "type": "array", "items": { "type": "string", "x-mcp-header": "A" } } }),
            ),
            props(json!({ "a": { "oneOf": [{ "type": "string", "x-mcp-header": "A" }] } })),
            props(json!({ "a": { "$ref": "#/$defs/x", "x-mcp-header": "A" } })),
            json!({ "type": "object", "x-mcp-header": "Root" }),
            json!({ "type": "object", "$defs": { "x": { "type": "string", "x-mcp-header": "D" } } }),
        ];
        for (i, schema) in bad.iter().enumerate() {
            assert!(mirrors(schema).is_err(), "case {i}: {schema}");
        }
    }

    #[test]
    fn an_input_required_result_names_what_it_asks_for() {
        let res = json!({ "resultType": "input_required", "inputRequests": {
            "a": { "method": "roots/list" },
            "b": { "method": "sampling/createMessage" },
            "c": { "method": "sampling/createMessage" }
        } });
        assert_eq!(
            render(&res),
            Err(
                "server asked for roots and sampling input, which plasma does not support"
                    .to_owned()
            )
        );
        let state_only = json!({ "resultType": "input_required", "requestState": "x" });
        assert_eq!(
            render(&state_only),
            Err("server asked for more input, which plasma does not support".to_owned())
        );
    }
}
