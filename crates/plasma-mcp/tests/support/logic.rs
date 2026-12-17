use serde_json::{Value, json};

#[derive(Clone, Default)]
pub struct Scenario {
    pub version: Option<String>,
    pub page: usize,
    pub count: usize,
    pub dup: bool,
    pub modern: bool,
    pub versions: Option<Vec<String>>,
    pub mirror: bool,
    pub bad_mirror: bool,
    pub listen_id: Option<Value>,
    pub instructions: Option<String>,
    pub links: bool,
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

fn tool(name: &str, sc: &Scenario) -> Value {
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
        if sc.mirror {
            t["inputSchema"]["properties"]["text"]["x-mcp-header"] = json!("Text");
            t["inputSchema"]["properties"]["ms"]["x-mcp-header"] = json!("Ms");
        }
    }
    if name == "structured" {
        t["outputSchema"] = json!({
            "type": "object",
            "properties": { "n": { "type": "string" } },
            "required": ["n"]
        });
    }
    if name == "image" && sc.bad_mirror {
        t["inputSchema"]["properties"]["ms"] = json!({ "type": "number", "x-mcp-header": "Ms" });
    }
    t
}

const SUBSCRIPTION: &str = "io.modelcontextprotocol/subscriptionId";

fn text(s: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": s }] })
}

fn finish(modern_req: bool, mut result: Value) -> Value {
    if modern_req {
        result["resultType"] = json!("complete");
    }
    result
}

fn versions(sc: &Scenario) -> Vec<String> {
    sc.versions
        .clone()
        .unwrap_or_else(|| vec!["2026-07-28".to_owned()])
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
    let err = |code: i64, message: &str, data: Value| json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message, "data": data } });
    let meta = &msg["params"]["_meta"];
    let modern_req = meta["io.modelcontextprotocol/protocolVersion"].is_string();
    if sc.modern && id.is_some() && method != "initialize" && modern_req {
        let want = meta["io.modelcontextprotocol/protocolVersion"]
            .as_str()
            .unwrap_or("");
        let sup = versions(sc);
        if !sup.iter().any(|v| v == want) {
            out.send.push(err(
                -32022,
                "Unsupported protocol version",
                json!({ "supported": sup, "requested": want }),
            ));
            return out;
        }
        if !meta["io.modelcontextprotocol/clientCapabilities"].is_object() {
            out.send
                .push(err(-32602, "missing clientCapabilities", Value::Null));
            return out;
        }
    }
    if sc.modern && id.is_some() && method != "initialize" && !modern_req {
        out.send.push(err(-32602, "missing _meta", Value::Null));
        return out;
    }
    match method {
        "server/discover" if sc.modern => {
            let sup = versions(sc);
            let mut r = json!({
                "resultType": "complete",
                "supportedVersions": sup,
                "capabilities": { "tools": { "listChanged": true } },
                "_meta": { "io.modelcontextprotocol/serverInfo": { "name": "fake", "version": "0" } },
                "ttlMs": 0,
                "cacheScope": "public"
            });
            if let Some(i) = &sc.instructions {
                r["instructions"] = json!(i);
            }
            out.send.push(reply(r));
        }
        "initialize" if sc.modern => out.send.push(err(
            -32601,
            "method not found: this server speaks MCP 2026-07-28",
            Value::Null,
        )),
        "subscriptions/listen" if sc.modern => {
            sc.listen_id = id.cloned();
            out.send.push(json!({
                "jsonrpc": "2.0",
                "method": "notifications/subscriptions/acknowledged",
                "params": {
                    "_meta": { SUBSCRIPTION: id },
                    "notifications": { "toolsListChanged": true }
                }
            }));
        }
        "initialize" => {
            let v = sc.version.clone().unwrap_or_else(|| {
                msg["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or("2025-11-25")
                    .to_owned()
            });
            let mut r = json!({
                "protocolVersion": v,
                "capabilities": { "tools": { "listChanged": true } },
                "serverInfo": { "name": "fake", "version": "0" }
            });
            if let Some(i) = &sc.instructions {
                r["instructions"] = json!(i);
            }
            out.send.push(reply(r));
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
            if sc.links {
                names.push("linked");
            }
            let all = names.len();
            let size = if sc.page == 0 { all } else { sc.page };
            let end = (from + size).min(all);
            let mut page = json!({ "tools": names[from..end].iter().map(|n| tool(n, sc)).collect::<Vec<_>>() });
            if end < all {
                page["nextCursor"] = json!(end.to_string());
            }
            if modern_req {
                page["ttlMs"] = json!(0);
                page["cacheScope"] = json!("public");
            }
            out.send.push(reply(finish(modern_req, page)));
        }
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = &msg["params"]["arguments"];
            match name {
                "echo" => {
                    let said = args["text"].as_str().unwrap_or("");
                    if said == "shrink" || said == "dropsub" {
                        sc.count = if said == "shrink" { 2 } else { 3 };
                    }
                    if said == "shrink" {
                        let mut note = json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/tools/list_changed"
                        });
                        if modern_req {
                            note["params"] = json!({ "_meta": { SUBSCRIPTION: sc.listen_id } });
                        }
                        out.send.push(note);
                    }
                    if said == "dropsub"
                        && let Some(lid) = sc.listen_id.take()
                    {
                        out.send.push(json!({
                            "jsonrpc": "2.0", "id": lid,
                            "result": { "resultType": "complete", "_meta": { SUBSCRIPTION: lid } }
                        }));
                    }
                    out.send
                        .push(reply(finish(modern_req, text(&format!("echo:{said}")))));
                }
                "big" => {
                    let size = args["size"].as_u64().map_or(30_000, |n| n as usize);
                    out.send
                        .push(reply(finish(modern_req, text(&"y".repeat(size)))));
                }
                "image" => out.send.push(reply(finish(
                    modern_req,
                    json!({ "content": [
                    { "type": "text", "text": "a chart" },
                    { "type": "image", "mimeType": "image/png", "data": "A".repeat(400) }
                ] }),
                ))),
                "structured" => out.send.push(reply(finish(
                    modern_req,
                    json!({ "content": [], "structuredContent": { "n": 3 } }),
                ))),
                "fail" => out.send.push(reply(finish(
                    modern_req,
                    json!({ "content": [{ "type": "text", "text": "boom" }], "isError": true }),
                ))),
                "slow" => {
                    out.delay_ms = args["ms"].as_u64().unwrap_or(0);
                    out.send.push(reply(finish(modern_req, text("slept"))));
                }
                "crash" => out.exit = true,
                "odd name!" => out.send.push(reply(finish(modern_req, text("odd")))),
                "odd_name_" => out.send.push(reply(finish(modern_req, text("odd_")))),
                "linked" => out.send.push(reply(finish(
                    modern_req,
                    json!({ "content": [
                        { "type": "text", "text": "see" },
                        { "type": "resource_link", "uri": "file:///ok.txt", "name": "ok" },
                        { "type": "resource_link", "uri": "file:///gone.txt", "name": "gone" }
                    ] }),
                ))),
                _ => out.send.push(json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32602, "message": format!("unknown tool {name}") }
                })),
            }
        }
        "resources/read" => {
            let uri = msg["params"]["uri"].as_str().unwrap_or("");
            if uri == "file:///ok.txt" {
                out.send.push(reply(finish(
                    modern_req,
                    json!({ "contents": [{ "uri": uri, "mimeType": "text/plain", "text": "resource body" }] }),
                )));
            } else {
                out.send.push(err(
                    -32002,
                    &format!("resource not found: {uri}"),
                    Value::Null,
                ));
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
