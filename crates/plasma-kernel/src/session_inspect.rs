use plasma_provider::Tool;
use serde_json::json;

pub(crate) const NAME: &str = "session_inspect";

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.to_owned(),
        description: "Inspect this session: model, context use, visible tools, MCP state."
            .to_owned(),
        schema: json!({ "type": "object" }),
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
