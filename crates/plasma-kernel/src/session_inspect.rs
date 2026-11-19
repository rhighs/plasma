use plasma_provider::Tool;
use serde_json::json;

pub(crate) const NAME: &str = "session_inspect";

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.to_owned(),
        description: "Inspect the current session: model, context usage, tools visible to the model \
            with their source and permission, and MCP server state."
            .to_owned(),
        schema: json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false,
        }),
    }
}

/// Classifies a tool name the way `prefix()` assembles them: session tools,
/// stems, then MCP tools by prefix; everything else is a builtin.
pub(crate) fn classify(name: &str) -> &'static str {
    if name.starts_with(plasma_mcp::PREFIX) {
        "mcp"
    } else if name.starts_with("stem_") {
        "stems"
    } else if matches!(
        name,
        super::session_errors::NAME | super::session_resume::NAME | NAME
    ) {
        "session"
    } else {
        "builtin"
    }
}
