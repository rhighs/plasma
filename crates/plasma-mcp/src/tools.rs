use std::collections::HashSet;

use serde_json::{Value, json};

pub const PREFIX: &str = "mcp__";
const NAME_MAX: usize = 64;
const DESC_MAX: usize = 400;
pub const RESULT_MAX: usize = 25_000;

/// A server tool as the model sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
    pub read_only: bool,
    pub(crate) server: String,
    pub(crate) tool: String,
}

impl Tool {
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

/// Builds the model-facing tools of one server's `tools/list` entries.
pub(crate) fn build(
    server: &str,
    raw: &[Value],
    allow: Option<&[String]>,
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
        });
    }
    Ok(out)
}

/// A `tools/call` result as text. `Err` is an `isError` result.
pub(crate) fn render(res: &Value) -> Result<String, String> {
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
}
