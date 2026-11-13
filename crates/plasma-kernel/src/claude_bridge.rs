use std::future::Future;
use std::io;

use plasma_provider::Tool;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub struct Bridge {
    tools: Vec<Tool>,
}

impl Bridge {
    pub fn new(tools: Vec<Tool>) -> Self {
        Self { tools }
    }

    pub async fn handle<F, Fut>(&self, message: Value, call: &F) -> Option<Value>
    where
        F: Fn(Value, String, Value) -> Fut,
        Fut: Future<Output = Result<String, String>>,
    {
        let id = message.get("id")?.clone();
        if !(id.is_string() || id.is_number()) || message["jsonrpc"] != "2.0" {
            return Some(error(Value::Null, -32600, "Invalid Request"));
        }
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Some(error(id, -32600, "Invalid Request"));
        };
        let params = &message["params"];
        let result = match method {
            "initialize" => {
                let requested = params.get("protocolVersion").and_then(Value::as_str);
                let version = match requested {
                    Some(v @ ("2024-11-05" | "2025-03-26" | "2025-06-18")) => v,
                    _ => "2025-06-18",
                };
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "plasma", "version": "0.1.0" }
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({ "tools": self.tools.iter().map(|tool| json!({
                "name": tool.name, "description": tool.description, "inputSchema": tool.schema
            })).collect::<Vec<_>>() }),
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(error(id, -32602, "Invalid params"));
                };
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !args.is_object() {
                    return Some(error(id, -32602, "Invalid params"));
                }
                let result = if self.tools.iter().any(|tool| tool.name == name) {
                    call(id.clone(), name.to_owned(), args).await
                } else {
                    Err(format!("unknown tool: {name}"))
                };
                let (text, is_error) = match result {
                    Ok(text) => (text, false),
                    Err(text) => (text, true),
                };
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    pub async fn serve<R, W, F, Fut>(&self, input: R, mut output: W, call: F) -> io::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
        F: Fn(Value, String, Value) -> Fut,
        Fut: Future<Output = Result<String, String>>,
    {
        let mut lines = input.lines();
        while let Some(line) = lines.next_line().await? {
            let response = match serde_json::from_str(&line) {
                Ok(message) => self.handle(message, &call).await,
                Err(_) => Some(error(Value::Null, -32700, "Parse error")),
            };
            if let Some(response) = response {
                output.write_all(response.to_string().as_bytes()).await?;
                output.write_all(b"\n").await?;
                output.flush().await?;
            }
        }
        Ok(())
    }
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stdio_exposes_tools_and_calls_host() {
        let bridge = Bridge::new(vec![Tool {
            name: "read".into(),
            description: "Read a file".into(),
            schema: json!({ "type": "object" }),
        }]);
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":\"call\",\"method\":\"tools/call\",\"params\":{\"name\":\"read\",\"arguments\":{\"path\":\"a\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"write\"}}\n",
            "not json\n"
        );
        let mut output = Vec::new();
        bridge
            .serve(input.as_bytes(), &mut output, |id, name, args| async move {
                assert_eq!(id, "call");
                assert_eq!(name, "read");
                assert_eq!(args, json!({ "path": "a" }));
                Ok("contents".into())
            })
            .await
            .unwrap();
        let messages: Vec<Value> = std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(messages[1]["result"]["tools"][0]["name"], "read");
        assert_eq!(messages[2]["result"]["content"][0]["text"], "contents");
        assert_eq!(messages[3]["result"]["isError"], true);
        assert_eq!(messages[4]["error"]["code"], -32700);
    }

    #[tokio::test]
    async fn reports_tool_failure_and_invalid_arguments() {
        let bridge = Bridge::new(vec![Tool {
            name: "read".into(),
            description: String::new(),
            schema: json!({}),
        }]);
        let call = |_, _, _| async { Err("denied".to_owned()) };
        let request = |args| json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "read", "arguments": args } });
        let response = bridge.handle(request(json!({})), &call).await.unwrap();
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(response["result"]["content"][0]["text"], "denied");
        let response = bridge.handle(request(json!([])), &call).await.unwrap();
        assert_eq!(response["error"]["code"], -32602);
    }
}
