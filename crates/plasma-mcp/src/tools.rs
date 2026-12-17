use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Value, json};

use crate::CallError;

pub const PREFIX: &str = "mcp__";
const NAME_MAX: usize = 64;
const DESC_MAX: usize = 400;
const INSTR_MAX: usize = 2000;
pub const RESULT_MAX: usize = 25_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mirror {
    pub(crate) name: String,
    pub(crate) path: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
    pub read_only: bool,
    pub(crate) tool: String,
    pub(crate) mirrors: Vec<Mirror>,
}

impl Tool {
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

pub(crate) fn instructions(res: &Value) -> Option<String> {
    let text = res.get("instructions").and_then(Value::as_str)?.trim();
    (!text.is_empty()).then(|| cap(text, INSTR_MAX))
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

fn mirrors(schema: &Value) -> Result<Vec<Mirror>, ()> {
    let (mut out, mut stray) = (Vec::new(), 0);
    if walk(schema, &mut Vec::new(), &mut out, &mut stray) && stray == 0 {
        Ok(out)
    } else {
        Err(())
    }
}

pub(crate) fn build(
    server: &str,
    raw: &[Value],
    allow: Option<&[String]>,
    mirror: bool,
) -> Vec<Tool> {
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
        let base = full_name(server, name);
        let full = unique(&base, &seen);
        seen.insert(full.clone());
        let desc = t.get("description").and_then(Value::as_str).unwrap_or("");
        let desc = if full == base {
            desc.to_owned()
        } else {
            format!("[name: {name}] {desc}")
        };
        let mut schema = t
            .get("inputSchema")
            .filter(|s| s.is_object())
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        if let Some(o) = schema.as_object_mut() {
            o.remove("$schema");
            if o.get("type").and_then(Value::as_str) != Some("object") {
                o.insert("type".to_owned(), json!("object"));
            }
            if !o.get("properties").is_some_and(Value::is_object) {
                o.insert("properties".to_owned(), json!({}));
            }
        }
        out.push(Tool {
            name: full,
            description: cap(&desc, DESC_MAX),
            schema,
            read_only: t
                .pointer("/annotations/readOnlyHint")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            tool: name.to_owned(),
            mirrors: tool_mirrors,
        });
    }
    out
}

fn unique(base: &str, seen: &HashSet<String>) -> String {
    let mut name = base.to_owned();
    let mut n = 2;
    while seen.contains(&name) {
        let suffix = format!("_{n}");
        let mut cut = base.len().min(NAME_MAX - suffix.len());
        while !base.is_char_boundary(cut) {
            cut -= 1;
        }
        name = format!("{}{suffix}", &base[..cut]);
        n += 1;
    }
    name
}

fn input_required(res: &Value, modern: bool) -> CallError {
    if !modern {
        return CallError::Failed(
            "invalid MCP result: input_required is not part of the negotiated legacy protocol"
                .into(),
        );
    }
    let invalid = || {
        CallError::Failed(
            "invalid MCP input_required result; check the server's multi-round-trip implementation"
                .into(),
        )
    };
    if res.get("requestState").is_some_and(|s| !s.is_string()) {
        return invalid();
    }
    let mut kinds = BTreeSet::new();
    if let Some(requests) = res.get("inputRequests") {
        let Some(requests) = requests.as_object() else {
            return invalid();
        };
        for r in requests.values() {
            let kind = match r.get("method").and_then(Value::as_str) {
                Some("elicitation/create") => match r.pointer("/params/mode") {
                    None => "form elicitation",
                    Some(v) if v == "form" => "form elicitation",
                    Some(v) if v == "url" => "URL elicitation",
                    _ => return invalid(),
                },
                Some("roots/list") => "roots",
                Some("sampling/createMessage") => "sampling",
                _ => return invalid(),
            };
            kinds.insert(kind);
        }
    }
    if kinds.is_empty() {
        if res.get("inputRequests").is_none() && res.get("requestState").is_none() {
            return invalid();
        }
        return CallError::InputRequired("MCP server requested a continuation without asking for input. Plasma did not retry. Check the original call's effects before using a client that supports multi-round-trip calls.".into());
    }
    let kinds = kinds.into_iter().collect::<Vec<_>>().join(", ");
    missing_capability(&kinds)
}

pub(crate) fn missing_capability(kinds: &str) -> CallError {
    CallError::InputRequired(format!(
        "MCP client capability missing: {kinds}. Plasma sent no follow-up. Check the original call's effects before using another tool or a client with the requested capability."
    ))
}

pub(crate) fn render(res: &Value, modern: bool) -> Result<String, CallError> {
    if res.get("resultType").and_then(Value::as_str) == Some("input_required") {
        return Err(input_required(res, modern));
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
            "resource_link" => match b.get("readError").and_then(Value::as_str) {
                Some(err) => format!(
                    "[resource link: {} ({}); read failed: {err}]",
                    s("uri"),
                    s("name")
                ),
                None => format!("[resource link: {} ({})]", s("uri"), s("name")),
            },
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
        return Err(CallError::Failed(if text.is_empty() {
            "the tool reported an error".to_owned()
        } else {
            text
        }));
    }
    Ok(text)
}

const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const IMAGE_MAX: usize = 5 * 1024 * 1024;

pub(crate) fn images(res: &Value) -> Vec<Value> {
    res.get("content")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("image"))
        .filter_map(|b| {
            let mime = b.get("mimeType").and_then(Value::as_str)?;
            let data = b.get("data").and_then(Value::as_str)?;
            (IMAGE_TYPES.contains(&mime) && !data.is_empty() && data.len() <= IMAGE_MAX)
                .then(|| json!({ "media_type": mime, "data": data }))
        })
        .collect()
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
    fn tools_whose_names_sanitise_alike_get_distinct_names() {
        let raw = [
            json!({ "name": "get-file", "description": "dash" }),
            json!({ "name": "get_file", "description": "under" }),
            json!({ "name": "get file", "description": "space" }),
        ];
        let tools = build("fs", &raw, None, false);
        let got: Vec<(&str, &str, &str)> = tools
            .iter()
            .map(|t| (t.name.as_str(), t.tool.as_str(), t.description.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("mcp__fs__get-file", "get-file", "dash"),
                ("mcp__fs__get_file", "get_file", "under"),
                ("mcp__fs__get_file_2", "get file", "[name: get file] space"),
            ]
        );

        let long = "t".repeat(54);
        let raw = [
            json!({ "name": format!("{long}!") }),
            json!({ "name": format!("{long}?") }),
        ];
        let tools = build("gh", &raw, None, false);
        assert_eq!(tools[0].name.len(), NAME_MAX);
        assert_eq!(tools[1].name, format!("mcp__gh__{}_2", &long[..53]));
        assert_eq!(tools[1].tool, format!("{long}?"));
    }

    #[test]
    fn a_text_error_result_is_an_error_and_a_resource_is_summarised() -> Result<(), CallError> {
        let res = json!({ "content": [
            { "type": "resource", "resource": { "uri": "file:///a", "mimeType": "image/png", "blob": "AAAA" } },
            { "type": "resource_link", "uri": "file:///b", "name": "b" }
        ] });
        assert_eq!(
            render(&res, true)?,
            "[resource: file:///a, image/png, 3 bytes]\n[resource link: file:///b (b)]"
        );
        let bad = json!({ "content": [], "isError": true });
        assert_eq!(
            render(&bad, true),
            Err(CallError::Failed("the tool reported an error".to_owned()))
        );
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
    fn only_known_client_capabilities_are_reported() {
        let res = json!({ "resultType": "input_required", "inputRequests": {
            "a": { "method": "roots/list" },
            "b": { "method": "sampling/createMessage" },
            "c": { "method": "sampling/createMessage" },
            "d": { "method": "elicitation/create", "params": { "mode": "url", "url": "secret" } }
        } });
        let Err(CallError::InputRequired(msg)) = render(&res, true) else {
            panic!("expected a capability error")
        };
        assert!(msg.contains("URL elicitation, roots, sampling."));
        assert!(!msg.contains("secret"));
        assert!(matches!(render(&res, false), Err(CallError::Failed(_))));
        for extra in [
            json!({}),
            json!({ "requestState": 12 }),
            json!({ "inputRequests": [] }),
            json!({ "inputRequests": { "x": { "method": "secret" } } }),
        ] {
            let mut res = extra;
            res["resultType"] = json!("input_required");
            assert!(
                matches!(render(&res, true), Err(CallError::Failed(msg)) if !msg.contains("secret"))
            );
        }
        let res = json!({ "resultType": "input_required", "requestState": "secret" });
        assert!(
            matches!(render(&res, true), Err(CallError::InputRequired(msg)) if msg.contains("without asking for input") && !msg.contains("secret"))
        );
    }
}
