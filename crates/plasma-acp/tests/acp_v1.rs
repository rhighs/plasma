mod common;

use std::sync::PoisonError;
use std::time::Duration;

use agent_client_protocol_schema::v1::{
    ContentBlock, InitializeResponse, LoadSessionResponse, NewSessionResponse, PromptResponse,
    SessionNotification, SessionUpdate, StopReason, ToolCallContent, ToolCallStatus,
};
use common::{AcpHarness, TestResult, chunk, script_hang, script_text, script_tool};
use serde_json::{Value, json};

type Reply = (Value, Vec<SessionUpdate>);

impl AcpHarness {
    async fn send(
        &mut self,
        id: i64,
        method: &str,
        params: Value,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.send_raw(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await
    }

    async fn next_update(&mut self) -> Result<SessionUpdate, Box<dyn std::error::Error>> {
        let msg = self.recv_raw().await?;
        assert_eq!(msg["method"], "session/update", "{msg}");
        parse_update(&msg)
    }

    async fn call(
        &mut self,
        id: i64,
        method: &str,
        params: Value,
    ) -> Result<Reply, Box<dyn std::error::Error>> {
        self.send(id, method, params).await?;
        let mut updates = Vec::new();
        loop {
            let msg = self.recv_raw().await?;
            if msg["method"] == "session/update" {
                updates.push(parse_update(&msg)?);
                continue;
            }
            assert_eq!(msg["id"], id, "{msg}");
            return Ok((msg, updates));
        }
    }

    async fn init_v1(&mut self) -> Result<InitializeResponse, Box<dyn std::error::Error>> {
        let (resp, _) = self
            .call(
                1,
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": { "session": { "notices": {} } }
                }),
            )
            .await?;
        Ok(serde_json::from_value(resp["result"].clone())?)
    }

    async fn prompt(
        &mut self,
        id: i64,
        sid: &str,
        text: &str,
    ) -> Result<(StopReason, Vec<SessionUpdate>), Box<dyn std::error::Error>> {
        let (resp, updates) = self.call(id, "session/prompt", prompt(sid, text)).await?;
        let done: PromptResponse = serde_json::from_value(resp["result"].clone())?;
        Ok((done.stop_reason, updates))
    }
}

fn parse_update(msg: &Value) -> Result<SessionUpdate, Box<dyn std::error::Error>> {
    let notif: SessionNotification = serde_json::from_value(msg["params"].clone())?;
    assert_eq!(serde_json::to_value(&notif)?, msg["params"]);
    Ok(notif.update)
}

fn prompt(sid: &str, text: &str) -> Value {
    json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] })
}

fn agent_text(updates: &[SessionUpdate]) -> String {
    updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AgentMessageChunk(c) => match &c.content {
                ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn finished_call(
    updates: &[SessionUpdate],
    call_id: &str,
) -> Result<Vec<ToolCallContent>, Box<dyn std::error::Error>> {
    let mut calls = updates.iter().filter_map(|u| match u {
        SessionUpdate::ToolCall(c) if c.tool_call_id.0.as_ref() == call_id => {
            Some((true, Some(c.status), Some(c.content.clone())))
        }
        SessionUpdate::ToolCallUpdate(c) if c.tool_call_id.0.as_ref() == call_id => {
            Some((false, c.fields.status, c.fields.content.clone()))
        }
        _ => None,
    });
    let first = calls.next().ok_or("the tool call is not reported")?;
    assert!(first.0, "the first report of {call_id} is not a tool_call");
    let mut last = first;
    for next in calls {
        assert!(!next.0, "{call_id} is reported twice as a new tool_call");
        last = next;
    }
    assert_eq!(last.1, Some(ToolCallStatus::Completed));
    Ok(last.2.unwrap_or_default())
}

fn assert_tool_calls(updates: &[SessionUpdate], h: &AcpHarness) -> TestResult {
    let written = finished_call(updates, "call_write")?;
    assert!(
        matches!(
            &written[..],
            [ToolCallContent::Diff(d)] if d.path == h.cwd().join("hello.txt")
                && d.old_text.is_none()
                && d.new_text == "hello from acp v1\n"
        ),
        "{written:?}"
    );
    let ran = finished_call(updates, "call_shell")?;
    assert!(
        matches!(
            &ran[..],
            [ToolCallContent::Content(c)]
                if matches!(&c.content, ContentBlock::Text(t) if t.text.contains("acp_v1_ok"))
        ),
        "{ran:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_v1_client_prompts_loads_the_session_and_prompts_again() -> TestResult {
    let mut h = AcpHarness::start(vec![
        script_tool(
            "call_write",
            "write",
            json!({ "path": "hello.txt", "content": "hello from acp v1\n" }),
        ),
        script_tool(
            "call_shell",
            "shell",
            json!({ "command": "echo acp_v1_ok" }),
        ),
        script_text("All done."),
        script_text("Still here."),
    ])
    .await?;

    let init = h.init_v1().await?;
    assert_eq!(init.protocol_version.as_u16(), 1);
    let caps = init.agent_capabilities;
    assert!(caps.load_session && caps.prompt_capabilities.image);
    assert!(caps.prompt_capabilities.embedded_context);
    assert!(caps.session_capabilities.list.is_some());

    let servers = json!([{ "name": "files", "command": "/usr/bin/false", "args": [], "env": [] }]);
    let (resp, early) = h
        .call(
            2,
            "session/new",
            json!({ "cwd": h.cwd(), "mcpServers": servers }),
        )
        .await?;
    assert!(early.is_empty(), "{early:?}");
    let created: NewSessionResponse = serde_json::from_value(resp["result"].clone())?;
    let sid = created.session_id.0.to_string();
    let options = created.config_options.unwrap_or_default();
    assert!(options.iter().any(|o| o.id.0.as_ref() == "model"));
    assert!(matches!(
        h.next_update().await?,
        SessionUpdate::AvailableCommandsUpdate(u)
            if u.available_commands.iter().any(|c| c.name == "compact")
    ));
    assert!(matches!(
        h.next_update().await?,
        SessionUpdate::Notice(n) if n.title.contains("MCP servers")
    ));

    let (stop, updates) = h.prompt(3, &sid, "Create hello.txt").await?;
    assert_eq!(stop, StopReason::EndTurn);
    assert_tool_calls(&updates, &h)?;
    assert_eq!(agent_text(&updates), "All done.");
    assert!(
        !updates
            .iter()
            .any(|u| matches!(u, SessionUpdate::UserMessageChunk(_)))
    );

    let (resp, replayed) = h
        .call(
            4,
            "session/load",
            json!({ "sessionId": sid, "cwd": h.cwd(), "mcpServers": [] }),
        )
        .await?;
    let _: LoadSessionResponse = serde_json::from_value(resp["result"].clone())?;
    assert!(resp["result"]["configOptions"].is_array(), "{resp}");
    let user = replayed.iter().find_map(|u| match u {
        SessionUpdate::UserMessageChunk(c) => Some(&c.content),
        _ => None,
    });
    assert_eq!(user, Some(&ContentBlock::from("Create hello.txt")));
    assert_tool_calls(&replayed, &h)?;
    assert_eq!(agent_text(&replayed), "All done.");
    assert!(matches!(
        h.next_update().await?,
        SessionUpdate::AvailableCommandsUpdate(_)
    ));

    let (resp, _) = h
        .call(
            5,
            "session/set_config_option",
            json!({ "sessionId": sid, "configId": "thought_level", "value": "high" }),
        )
        .await?;
    let options = resp["result"]["configOptions"]
        .as_array()
        .ok_or("no config options")?;
    assert!(
        options
            .iter()
            .any(|o| o["id"] == "thought_level" && o["currentValue"] == "high"),
        "{resp}"
    );

    let (stop, updates) = h.prompt(6, &sid, "Are you there?").await?;
    assert_eq!(stop, StopReason::EndTurn);
    assert_eq!(agent_text(&updates), "Still here.");

    let (resp, _) = h.call(7, "session/set_mode", json!({})).await?;
    assert_eq!(resp["error"]["code"], -32601);

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_v1_cancel_answers_the_running_and_the_queued_prompt() -> TestResult {
    let mut h =
        AcpHarness::start(vec![script_hang("working"), script_text("SHOULD NOT RUN")]).await?;
    h.init_v1().await?;
    let (resp, _) = h
        .call(
            2,
            "session/new",
            json!({ "cwd": h.cwd(), "mcpServers": [] }),
        )
        .await?;
    let sid = resp["result"]["sessionId"].as_str().ok_or("no session")?;

    h.send(3, "session/prompt", prompt(sid, "first")).await?;
    while !matches!(h.next_update().await?, SessionUpdate::AgentMessageChunk(_)) {}
    h.send(4, "session/prompt", prompt(sid, "second")).await?;
    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": { "sessionId": sid }
    }))
    .await?;

    let mut answered = Vec::new();
    while answered.len() < 2 {
        let msg = h.recv_raw().await?;
        if msg["method"] == "session/update" {
            parse_update(&msg)?;
            continue;
        }
        assert_eq!(msg["result"]["stopReason"], "cancelled", "{msg}");
        answered.push(msg["id"].as_i64());
    }
    answered.sort_unstable();
    assert_eq!(answered, [Some(3), Some(4)]);
    let requests = h
        .bodies
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .len();
    assert_eq!(requests, 1);

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_v1_prompt_is_answered_after_the_client_falls_behind() -> TestResult {
    let parts: Vec<String> = (0..12_000).map(|i| format!("[{i}]")).collect();
    let mut burst = script_text("");
    burst.chunks[0] = parts
        .iter()
        .map(|t| chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})))
        .collect();
    let mut h = AcpHarness::start(vec![burst]).await?;
    h.init_v1().await?;
    let (resp, _) = h.call(2, "session/new", json!({ "cwd": h.cwd() })).await?;
    let sid = resp["result"]["sessionId"].as_str().ok_or("no session")?;

    h.send(3, "session/prompt", prompt(sid, "go")).await?;
    while !matches!(h.next_update().await?, SessionUpdate::AgentMessageChunk(_)) {}
    tokio::time::timeout(Duration::from_secs(60), async {
        while h.kernel.running(sid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;

    let mut updates = Vec::new();
    let done = loop {
        let msg = h.recv_raw().await?;
        if msg["method"] != "session/update" {
            break msg;
        }
        updates.push(parse_update(&msg)?);
    };
    assert_eq!(done["id"], 3);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert!(agent_text(&updates).ends_with(&parts.concat()));

    h.shutdown().await;
    Ok(())
}
