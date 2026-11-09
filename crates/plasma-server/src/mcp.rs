use plasma_kernel::McpStatus;
use serde_json::{Value, json};

use crate::{ApiErr, App, Res, missing};

const NAMES: usize = 20;

fn row(s: &McpStatus) -> Value {
    let status = match s.state {
        "ready" => json!({ "status": "connected" }),
        "connecting" => json!({ "status": "pending" }),
        "failed" => json!({ "status": "failed", "error": s.error }),
        "off" => json!({ "status": "disabled", "error": "disconnected here; enter connects it" }),
        _ => json!({ "status": "disabled", "error": s.error }),
    };
    let mut v = json!({
        "name": s.name,
        "status": status,
        "tools": s.tools,
        "tokens": s.tokens,
        "toolNames": s.tool_names.iter().take(NAMES).collect::<Vec<_>>(),
    });
    if !s.transport.is_empty() {
        v["transport"] = json!(s.transport);
    }
    v
}

pub async fn handle(app: &App, op: &str, p: &[String], dir: &str) -> Res {
    let name = p.first().map_or("", String::as_str);
    match op {
        "mcp.list" => Ok(json!({
            "location": { "directory": dir },
            "data": app.k.mcp_status().iter().map(row).collect::<Vec<_>>(),
        })),
        "experimental.mcp.connect" | "experimental.mcp.disconnect" => {
            if !app.k.mcp_status().iter().any(|s| s.name == name) {
                return Err(missing(&format!("no mcp server named {name}")));
            }
            let res = if op == "experimental.mcp.connect" {
                app.k.mcp_connect(name)
            } else {
                app.k.mcp_disconnect(name).await
            };
            res.map_err(ApiErr::from)?;
            Ok(Value::Null)
        }
        o => Err(missing(&format!("{o} is not available in this build"))),
    }
}
