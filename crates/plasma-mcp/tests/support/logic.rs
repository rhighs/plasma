use serde_json::{Value, json};

/// How the fake server behaves, set per test.
#[derive(Clone, Default)]
pub struct Scenario {
    pub version: Option<String>,
    pub page: usize,
    pub roots_probe: bool,
    pub no_tools_cap: bool,
    pub count: usize,
    pub dup: bool,
}

pub struct Out {
    pub send: Vec<Value>,
    pub delay_ms: u64,
    pub exit: bool,
}

const NAMES: [&str; 8] = [
    "echo",
    "big",
    "image",
    "structured",
    "fail",
    "slow",
    "crash",
    "odd name!",
];

fn tool(name: &str) -> Value {
    let mut t = json!({
        "name": name,
        "description": format!("the {name} tool"),
        "inputSchema": {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": { "text": { "type": "string" }, "ms": { "type": "integer" } }
        }
    });
    if name == "echo" {
        t["annotations"] = json!({ "readOnlyHint": true });
        t["description"] = json!("x".repeat(900));
    }
    t
}

fn text(s: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": s }] })
}

pub fn handle(sc: &mut Scenario, msg: &Value) -> Out {
    let mut out = Out {
        send: Vec::new(),
        delay_ms: 0,
        exit: false,
    };
    let (Some(method), id) = (msg.get("method").and_then(Value::as_str), msg.get("id")) else {
        return out;
    };
    let reply = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
    match method {
        "initialize" => {
            let v = sc.version.clone().unwrap_or_else(|| {
                msg["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or("2025-11-25")
                    .to_owned()
            });
            let caps = if sc.no_tools_cap {
                json!({})
            } else {
                json!({ "tools": { "listChanged": true } })
            };
            out.send.push(reply(json!({
                "protocolVersion": v,
                "capabilities": caps,
                "serverInfo": { "name": "fake", "version": "0" }
            })));
        }
        "notifications/initialized" if sc.roots_probe => {
            out.send
                .push(json!({ "jsonrpc": "2.0", "id": 900, "method": "roots/list" }));
        }
        "tools/list" => {
            let from: usize = msg["params"]["cursor"]
                .as_str()
                .and_then(|c| c.parse().ok())
                .unwrap_or(0);
            let mut names: Vec<&str> =
                NAMES[..if sc.count == 0 { NAMES.len() } else { sc.count }].to_vec();
            if sc.dup {
                names.push("odd_name_");
            }
            let all = names.len();
            let size = if sc.page == 0 { all } else { sc.page };
            let end = (from + size).min(all);
            let mut page =
                json!({ "tools": names[from..end].iter().map(|n| tool(n)).collect::<Vec<_>>() });
            if end < all {
                page["nextCursor"] = json!(end.to_string());
            }
            out.send.push(reply(page));
        }
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = &msg["params"]["arguments"];
            match name {
                "echo" => {
                    let said = args["text"].as_str().unwrap_or("");
                    if said == "shrink" {
                        sc.count = 2;
                        out.send.push(json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/tools/list_changed"
                        }));
                    }
                    out.send.push(reply(text(&format!("echo:{said}"))));
                }
                "big" => out.send.push(reply(text(&"y".repeat(30_000)))),
                "image" => out.send.push(reply(json!({ "content": [
                    { "type": "text", "text": "a chart" },
                    { "type": "image", "mimeType": "image/png", "data": "A".repeat(400) }
                ] }))),
                "structured" => out.send.push(reply(
                    json!({ "content": [], "structuredContent": { "n": 3 } }),
                )),
                "fail" => out.send.push(reply(
                    json!({ "content": [{ "type": "text", "text": "boom" }], "isError": true }),
                )),
                "slow" => {
                    out.delay_ms = args["ms"].as_u64().unwrap_or(0);
                    out.send.push(reply(text("slept")));
                }
                "crash" => out.exit = true,
                "odd name!" => out.send.push(reply(text("odd"))),
                _ => out.send.push(json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32602, "message": format!("unknown tool {name}") }
                })),
            }
        }
        "ping" => out.send.push(reply(json!({}))),
        _ if id.is_some() => out.send.push(json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": -32601, "message": "method not found" }
        })),
        _ => {}
    }
    out
}
