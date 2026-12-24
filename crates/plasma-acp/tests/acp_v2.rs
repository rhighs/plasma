use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent_client_protocol_schema::v2::{
    AvailableCommand, ContentBlock, DiffChangeOperation, DiffPatchFormat, InitializeResponse,
    ListSessionsResponse, NewSessionResponse, PlanEntryStatus, PlanUpdateContent, PromptResponse,
    ResumeSessionResponse, SessionConfigOptionCategory, SessionUpdate,
    SetSessionConfigOptionResponse, StateUpdate, StopReason, ToolCallContent, ToolCallStatus,
    ToolKind, UpdateSessionNotification,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use plasma_kernel::{Config, Kernel};
use plasma_provider::{Auth, Effort, Model, Price, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

struct Script {
    chunks: Vec<String>,
    hang: bool,
}

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn script_text(text: &str) -> Script {
    Script {
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"content":text}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
            chunk(json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":8}})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn script_thought_and_tool(thought: &str, call_id: &str, name: &str, args: Value) -> Script {
    Script {
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"reasoning_content":thought}}]})),
            chunk(
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":call_id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]}}]}),
            ),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            chunk(json!({"choices":[],"usage":{"prompt_tokens":30,"completion_tokens":12}})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn script_tool(call_id: &str, name: &str, args: Value) -> Script {
    Script {
        chunks: vec![
            chunk(
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":call_id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]}}]}),
            ),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            chunk(json!({"choices":[],"usage":{"prompt_tokens":20,"completion_tokens":6}})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn script_hang(partial: &str) -> Script {
    Script {
        chunks: vec![chunk(
            json!({"choices":[{"index":0,"delta":{"content":partial}}]}),
        )],
        hang: true,
    }
}

type Bodies = Arc<Mutex<Vec<String>>>;

async fn start_replay(scripts: Vec<Script>) -> std::io::Result<(String, Bodies)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let mut queue = VecDeque::from(scripts);
    let bodies = Bodies::default();
    let seen = Arc::clone(&bodies);
    tokio::spawn(async move {
        while let Some(script) = queue.pop_front() {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                let Ok(n) = sock.read(&mut tmp).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&tmp[..n]);
                let text = String::from_utf8_lossy(&buf);
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if buf.len() >= end + 4 + len {
                        seen.lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push(String::from_utf8_lossy(&buf[end + 4..]).into_owned());
                        break;
                    }
                }
            }
            if sock.write_all(SSE_HEAD.as_bytes()).await.is_err() {
                return;
            }
            for c in script.chunks {
                if sock.write_all(c.as_bytes()).await.is_err() {
                    return;
                }
            }
            let _ = sock.flush().await;
            if script.hang {
                let mut sink = [0u8; 64];
                let _ = sock.read(&mut sink).await;
            }
        }
    });
    Ok((url, bodies))
}

fn test_provider(base_url: String) -> Provider {
    Provider {
        name: "replay".into(),
        wire: Wire::OpenaiChat,
        base_url,
        auth: Auth::None,
        headers: Vec::new(),
        reasoning: Reasoning::default(),
        models: vec![Model {
            id: "test-1".into(),
            price: Some(Price {
                input: 1.0,
                output: 2.0,
                ..Price::default()
            }),
            max_output: Some(4096),
            context: Some(128_000),
            effort: Some(Effort::HIGH),
            efforts: Some(vec![Effort::LOW, Effort::MEDIUM, Effort::HIGH]),
            default: Some(Effort::MEDIUM),
            mandatory: false,
            reasoning: Some(true),
            wire: None,
        }],
    }
}

struct AcpHarness {
    _data: tempfile::TempDir,
    bodies: Bodies,
    work: tempfile::TempDir,
    kernel: Kernel,
    cancel: CancellationToken,
    server_task: tokio::task::JoinHandle<Result<(), String>>,
    tx: tokio::io::WriteHalf<DuplexStream>,
    rx: BufReader<tokio::io::ReadHalf<DuplexStream>>,
}

impl AcpHarness {
    async fn start_with_dirs(
        data_path: &Path,
        work: tempfile::TempDir,
        scripts: Vec<Script>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let (url, bodies) = start_replay(scripts).await?;
        let mut cfg = Config::new(vec![test_provider(url)], data_path.join("creds"));
        cfg.model = Some("replay/test-1".into());
        cfg.effort = Effort::MEDIUM;
        cfg.activity = false;
        cfg.discover = false;
        let kernel = Kernel::open(data_path, cfg)?;

        let (client_io, server_io) = tokio::io::duplex(256 * 1024);
        let (server_r, server_w) = tokio::io::split(server_io);
        let (client_r, client_w) = tokio::io::split(client_io);

        let cancel = CancellationToken::new();
        let server_task = tokio::spawn(plasma_acp::serve_io(
            kernel.clone(),
            "0.2.0-test".into(),
            None,
            server_r,
            server_w,
            cancel.clone(),
        ));

        Ok(Self {
            _data: tempfile::tempdir()?,
            bodies,
            work,
            kernel,
            cancel,
            server_task,
            tx: client_w,
            rx: BufReader::new(client_r),
        })
    }

    async fn drain_all_until_idle(
        &mut self,
        session_id: &str,
    ) -> Result<(Vec<UpdateSessionNotification>, StopReason), Box<dyn std::error::Error>> {
        let mut collected = Vec::new();
        loop {
            let msg = self.recv_raw().await?;
            assert_eq!(
                msg.get("method").and_then(Value::as_str),
                Some("session/update"),
                "expected session/update notification, got {msg}"
            );
            let notif: UpdateSessionNotification = serde_json::from_value(msg["params"].clone())?;
            let done_reason = if notif.session_id.0.as_ref() == session_id {
                match &notif.update {
                    SessionUpdate::StateUpdate(StateUpdate::Idle(idle)) => {
                        Some(idle.stop_reason.clone().unwrap_or(StopReason::EndTurn))
                    }
                    _ => None,
                }
            } else {
                None
            };
            collected.push(notif);
            if let Some(reason) = done_reason {
                return Ok((collected, reason));
            }
        }
    }

    async fn start(scripts: Vec<Script>) -> Result<Self, Box<dyn std::error::Error>> {
        let data = tempfile::tempdir()?;
        let work = tempfile::tempdir()?;
        let (url, bodies) = start_replay(scripts).await?;
        let mut cfg = Config::new(vec![test_provider(url)], data.path().join("creds"));
        cfg.model = Some("replay/test-1".into());
        cfg.effort = Effort::MEDIUM;
        let kernel = Kernel::open(data.path(), cfg)?;

        let (client_io, server_io) = tokio::io::duplex(256 * 1024);
        let (server_r, server_w) = tokio::io::split(server_io);
        let (client_r, client_w) = tokio::io::split(client_io);

        let cancel = CancellationToken::new();
        let server_task = tokio::spawn(plasma_acp::serve_io(
            kernel.clone(),
            "0.2.0-test".into(),
            None,
            server_r,
            server_w,
            cancel.clone(),
        ));

        Ok(Self {
            _data: data,
            bodies,
            work,
            kernel,
            cancel,
            server_task,
            tx: client_w,
            rx: BufReader::new(client_r),
        })
    }

    fn cwd(&self) -> PathBuf {
        std::fs::canonicalize(self.work.path()).unwrap_or_else(|_| self.work.path().to_path_buf())
    }

    async fn send_raw(&mut self, value: &Value) -> Result<(), Box<dyn std::error::Error>> {
        let mut line = serde_json::to_string(value)?;
        line.push('\n');
        self.tx.write_all(line.as_bytes()).await?;
        self.tx.flush().await?;
        Ok(())
    }

    async fn recv_raw(&mut self) -> Result<Value, Box<dyn std::error::Error>> {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(15), self.rx.read_line(&mut line))
            .await
            .map_err(|_| "timed out waiting for ACP message")??;
        assert!(n > 0, "ACP stream closed unexpectedly");
        assert!(!line.contains("<plasma-state"), "{line}");
        Ok(serde_json::from_str(&line)?)
    }

    async fn call(
        &mut self,
        id: i64,
        method: &str,
        params: Value,
    ) -> Result<(Value, Vec<UpdateSessionNotification>), Box<dyn std::error::Error>> {
        self.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .await?;
        let mut updates = Vec::new();
        loop {
            let msg = self.recv_raw().await?;
            if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                let notif: UpdateSessionNotification =
                    serde_json::from_value(msg["params"].clone())?;
                updates.push(notif);
                continue;
            }
            if msg.get("id").and_then(Value::as_i64) == Some(id) {
                return Ok((msg, updates));
            }
            return Err(format!("unexpected message while waiting for id {id}: {msg}").into());
        }
    }

    async fn drain_until_idle(
        &mut self,
        session_id: &str,
    ) -> Result<Vec<SessionUpdate>, Box<dyn std::error::Error>> {
        let mut collected = Vec::new();
        loop {
            let msg = self.recv_raw().await?;
            assert_eq!(
                msg.get("method").and_then(Value::as_str),
                Some("session/update"),
                "expected session/update notification, got {msg}"
            );
            let notif: UpdateSessionNotification = serde_json::from_value(msg["params"].clone())?;
            if notif.session_id.0.as_ref() != session_id {
                continue;
            }
            let is_idle = matches!(
                notif.update,
                SessionUpdate::StateUpdate(StateUpdate::Idle(_))
            );
            collected.push(notif.update);
            if is_idle {
                return Ok(collected);
            }
        }
    }

    async fn init_v2(&mut self, id: i64) -> Result<InitializeResponse, Box<dyn std::error::Error>> {
        let (resp, _) = self
            .call(
                id,
                "initialize",
                json!({
                    "protocolVersion": 2,
                    "info": { "name": "test-client", "version": "1.0.0" },
                    "capabilities": {}
                }),
            )
            .await?;
        assert!(resp.get("error").is_none(), "initialize failed: {resp}");
        Ok(serde_json::from_value(resp["result"].clone())?)
    }

    async fn shutdown(self) {
        self.cancel.cancel();
        drop(self.tx);
        let _ = self.server_task.await;
        self.kernel.shutdown().await;
    }
}

#[tokio::test]
async fn questions_stay_open_after_acp_reports_the_inbox() -> TestResult {
    for blocking in [false, true] {
        let mut h = AcpHarness::start(vec![
            script_tool(
                "call_q",
                "question",
                json!({"blocking": blocking, "questions": [{"question": "Which database?"}]}),
            ),
            script_text("Waiting for a choice."),
        ])
        .await?;
        h.init_v2(1).await?;
        let (created, _) = h.call(2, "session/new", json!({"cwd": h.cwd()})).await?;
        let sid = created["result"]["sessionId"]
            .as_str()
            .ok_or("no session")?;
        let (ack, early) = h
            .call(
                3,
                "session/prompt",
                json!({"sessionId": sid, "prompt": [{"type": "text", "text": "go"}]}),
            )
            .await?;
        assert!(ack.get("error").is_none(), "{ack}");
        let mut updates: Vec<_> = early.into_iter().map(|u| u.update).collect();
        if !updates
            .iter()
            .any(|u| matches!(u, SessionUpdate::StateUpdate(StateUpdate::Idle(_))))
        {
            updates.extend(h.drain_until_idle(sid).await?);
        }
        let qs = h.kernel.questions_for(sid).await?;
        assert_eq!(qs.len(), 1);
        let q = &qs[0].question;
        assert!(!q.blocking);
        let status = if blocking { "deferred" } else { "posted" };
        assert!(updates.iter().any(|u| matches!(u, SessionUpdate::Notice(n) if n.title.contains(status) && n.description.as_deref().is_some_and(|s| s.contains("/questions") && s.contains(&q.id)))));
        h.shutdown().await;
    }
    Ok(())
}

#[tokio::test]
async fn sessions_reject_additional_workspace_directories() -> TestResult {
    let mut h = AcpHarness::start(Vec::new()).await?;
    h.init_v2(1).await?;
    let cwd = h.cwd();
    let cwd_string = cwd.to_string_lossy().into_owned();

    let (new_resp, _) = h
        .call(
            2,
            "session/new",
            json!({
                "cwd": cwd_string.clone(),
                "additionalDirectories": [cwd_string.clone()]
            }),
        )
        .await?;
    assert_eq!(new_resp["error"]["code"], -32602);
    assert_eq!(
        new_resp["error"]["data"],
        "additionalDirectories are not supported by this agent"
    );

    let (created, _) = h
        .call(3, "session/new", json!({ "cwd": cwd_string }))
        .await?;
    let session_id = created["result"]["sessionId"].as_str().unwrap();
    let (resume_resp, _) = h
        .call(
            4,
            "session/resume",
            json!({
                "sessionId": session_id,
                "cwd": cwd_string,
                "additionalDirectories": [cwd_string]
            }),
        )
        .await?;
    assert_eq!(resume_resp["error"]["code"], -32602);
    assert_eq!(
        resume_resp["error"]["data"],
        "additionalDirectories are not supported by this agent"
    );

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn initialize_negotiates_v2_and_rejects_v1_and_batches() -> TestResult {
    let mut h = AcpHarness::start(Vec::new()).await?;

    h.send_raw(&json!([{"jsonrpc": "2.0", "id": 1, "method": "initialize"}]))
        .await?;
    let batch_err = h.recv_raw().await?;
    assert_eq!(batch_err["id"], Value::Null);
    assert_eq!(batch_err["error"]["code"], -32600);

    let (v1_resp, _) = h
        .call(
            2,
            "initialize",
            json!({
                "protocolVersion": 1,
                "info": { "name": "old-client", "version": "0.1.0" }
            }),
        )
        .await?;
    assert_eq!(v1_resp["error"]["code"], -32022);
    assert_eq!(v1_resp["error"]["data"]["requested"], 1);
    assert_eq!(v1_resp["error"]["data"]["supported"], json!([2]));

    let init = h.init_v2(3).await?;
    assert_eq!(init.protocol_version.as_u16(), 2);
    assert_eq!(init.info.name, "plasma");
    assert_eq!(init.info.title.as_deref(), Some("Plasma"));
    let sess_cap = init.capabilities.session.expect("session capability");
    assert!(sess_cap.delete.is_some());
    assert!(
        sess_cap
            .prompt
            .as_ref()
            .and_then(|p| p.embedded_context.as_ref())
            .is_some()
    );
    assert!(
        sess_cap
            .prompt
            .as_ref()
            .and_then(|p| p.image.as_ref())
            .is_some()
    );
    assert!(sess_cap.mcp.is_none());

    let (unsupported, _) = h
        .call(
            4,
            "session/new",
            json!({
                "cwd": h.cwd(),
                "mcpServers": [{
                    "type": "http",
                    "name": "unconfigured-test-server",
                    "url": "https://example.invalid/mcp"
                }]
            }),
        )
        .await?;
    assert_eq!(unsupported["error"]["code"], -32602);

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn prompt_lifecycle_streams_thoughts_diffs_terminals_plans_and_usage() -> TestResult {
    let write_script = script_thought_and_tool(
        "Let me create hello.txt first.",
        "call_write_1",
        "write",
        json!({ "path": "hello.txt", "content": "hello from acp v2\n" }),
    );
    let shell_script = script_tool(
        "call_shell_1",
        "shell",
        json!({ "command": "echo acp_v2_ok" }),
    );
    let todo_script = script_tool(
        "call_todo_1",
        "todo",
        json!({
            "action": "set",
            "steps": [
                { "id": "1", "title": "Write file", "status": "done" },
                { "id": "2", "title": "Verify output", "status": "in_progress" }
            ]
        }),
    );
    let final_script = script_text("All tasks completed.");

    let mut h =
        AcpHarness::start(vec![write_script, shell_script, todo_script, final_script]).await?;
    h.init_v2(1).await?;

    let cwd = h.cwd();
    let (new_resp, _) = h.call(2, "session/new", json!({ "cwd": cwd })).await?;
    let created: NewSessionResponse = serde_json::from_value(new_resp["result"].clone())?;
    let sid = created.session_id.0.to_string();

    assert!(
        created
            .config_options
            .iter()
            .any(|o| o.category == Some(SessionConfigOptionCategory::Model))
    );
    assert!(
        created
            .config_options
            .iter()
            .any(|o| o.category == Some(SessionConfigOptionCategory::ThoughtLevel))
    );
    assert!(
        created
            .available_commands
            .iter()
            .any(|c| matches!(c, AvailableCommand::Command(cmd) if cmd.name == "compact"))
    );

    let (prompt_resp, mut updates) = h
        .call(
            3,
            "session/prompt",
            json!({
                "sessionId": sid,
                "idempotencyKey": "idem-001",
                "prompt": [{ "type": "text", "text": "Create hello.txt and check it." }]
            }),
        )
        .await?;
    assert!(
        prompt_resp.get("error").is_none(),
        "prompt failed: {prompt_resp}"
    );
    let ack: PromptResponse = serde_json::from_value(prompt_resp["result"].clone())?;
    let msg_id = ack.message_id.0.to_string();

    let mut all_updates: Vec<SessionUpdate> = updates.drain(..).map(|n| n.update).collect();
    if !all_updates
        .iter()
        .any(|u| matches!(u, SessionUpdate::StateUpdate(StateUpdate::Idle(_))))
    {
        all_updates.extend(h.drain_until_idle(&sid).await?);
    }

    assert!(all_updates.iter().any(|u| matches!(
        u,
        SessionUpdate::UserMessage(m) if m.message_id.0.as_ref() == msg_id
    )));

    assert!(
        all_updates
            .iter()
            .any(|u| matches!(u, SessionUpdate::StateUpdate(StateUpdate::Running(_))))
    );
    assert!(all_updates.iter().any(|u| matches!(
        u,
        SessionUpdate::StateUpdate(StateUpdate::Idle(idle))
            if idle.stop_reason == Some(StopReason::EndTurn)
    )));

    assert!(all_updates.iter().any(|u| matches!(
        u,
        SessionUpdate::AgentThoughtChunk(c)
            if matches!(&c.content, ContentBlock::Text(t) if t.text.contains("hello.txt"))
    )));

    let abs_hello = cwd.join("hello.txt");
    let found_diff = all_updates.iter().any(|u| {
        let SessionUpdate::ToolCallUpdate(tc) = u else {
            return false;
        };
        if tc.tool_call_id.0.as_ref() != "call_write_1"
            || tc.status.value() != Some(&ToolCallStatus::Completed)
        {
            return false;
        }
        assert_eq!(tc.kind.value(), Some(&ToolKind::Edit));
        tc.content.value().is_some_and(|items| {
            items.iter().any(|item| {
                let ToolCallContent::Diff(diff) = item else {
                    return false;
                };
                let has_add = diff.changes.iter().any(|c| {
                    matches!(&c.operation, DiffChangeOperation::Add(p) if p.path.0 == abs_hello)
                });
                let has_git_patch = diff.patch.as_ref().is_some_and(|p| {
                    p.format == DiffPatchFormat::GitPatch
                        && p.text.starts_with("diff --git ")
                        && p.text.contains("+hello from acp v2")
                });
                has_add && has_git_patch
            })
        })
    });
    assert!(
        found_diff,
        "expected completed write ToolCallUpdate with ACP v2 Diff"
    );

    let found_terminal = all_updates.iter().any(|u| {
        let SessionUpdate::TerminalUpdate(term) = u else {
            return false;
        };
        if term.terminal_id.0.as_ref() != "term_call_shell_1" {
            return false;
        }
        let exit_ok = term.exit_status.value().and_then(|e| e.exit_code) == Some(0);
        let out_ok = term
            .output
            .value()
            .and_then(|o| BASE64.decode(&o.data).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .is_some_and(|s| s.contains("acp_v2_ok"));
        exit_ok && out_ok
    });
    assert!(
        found_terminal,
        "expected completed TerminalUpdate for shell tool"
    );

    let found_plan = all_updates.iter().any(|u| {
        let SessionUpdate::PlanUpdate(plan) = u else {
            return false;
        };
        let PlanUpdateContent::Items(items) = &plan.plan else {
            return false;
        };
        items.entries.len() == 2
            && items.entries[0].status == PlanEntryStatus::Completed
            && items.entries[1].status == PlanEntryStatus::InProgress
    });
    assert!(found_plan, "expected PlanUpdate from todo tool");

    let final_text: String = all_updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AgentMessageChunk(c) => match &c.content {
                ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(final_text.contains("All tasks completed."));
    assert!(all_updates.iter().any(|u| matches!(
        u,
        SessionUpdate::UsageUpdate(usage) if usage.used > 0 && usage.size == 128_000
    )));

    let (retry_resp, _) = h
        .call(
            4,
            "session/prompt",
            json!({
                "sessionId": sid,
                "idempotencyKey": "idem-001",
                "prompt": [{ "type": "text", "text": "Create hello.txt and check it." }]
            }),
        )
        .await?;
    let retry_ack: PromptResponse = serde_json::from_value(retry_resp["result"].clone())?;
    assert_eq!(retry_ack.message_id.0.as_ref(), msg_id);

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_cancel_ends_turn_with_cancelled_stop_reason() -> TestResult {
    let mut h = AcpHarness::start(vec![script_hang("working...")]).await?;
    h.init_v2(1).await?;

    let (new_resp, _) = h.call(2, "session/new", json!({ "cwd": h.cwd() })).await?;
    let created: NewSessionResponse = serde_json::from_value(new_resp["result"].clone())?;
    let sid = created.session_id.0.to_string();

    let (_, mut updates) = h
        .call(
            3,
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": "Start long task" }]
            }),
        )
        .await?;

    let mut saw_running = updates.drain(..).any(|n| {
        matches!(
            n.update,
            SessionUpdate::StateUpdate(StateUpdate::Running(_))
        )
    });
    while !saw_running {
        let msg = h.recv_raw().await?;
        if msg.get("method").and_then(Value::as_str) == Some("session/update") {
            let notif: UpdateSessionNotification = serde_json::from_value(msg["params"].clone())?;
            if matches!(
                notif.update,
                SessionUpdate::StateUpdate(StateUpdate::Running(_))
            ) {
                saw_running = true;
            }
        }
    }

    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": { "sessionId": sid }
    }))
    .await?;

    let tail = h.drain_until_idle(&sid).await?;
    assert!(tail.iter().any(|u| matches!(
        u,
        SessionUpdate::StateUpdate(StateUpdate::Idle(idle))
            if idle.stop_reason == Some(StopReason::Cancelled)
    )));

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn session_close_drains_admitted_and_active_turns() -> TestResult {
    let mut h = AcpHarness::start(vec![script_hang("first"), script_hang("second")]).await?;
    h.init_v2(1).await?;

    let mut session_ids = Vec::new();
    for id in [2, 4] {
        let (response, _) = h.call(id, "session/new", json!({ "cwd": h.cwd() })).await?;
        let created: NewSessionResponse = serde_json::from_value(response["result"].clone())?;
        session_ids.push(created.session_id.0.to_string());
    }

    let first_sid = &session_ids[0];
    h.call(
        3,
        "session/prompt",
        json!({ "sessionId": first_sid, "prompt": [{ "type": "text", "text": "start" }] }),
    )
    .await?;
    let (closed, _) = h
        .call(5, "session/close", json!({ "sessionId": first_sid }))
        .await?;
    assert!(closed.get("error").is_none(), "close failed: {closed}");

    let second_sid = &session_ids[1];
    let (_, mut updates) = h
        .call(
            6,
            "session/prompt",
            json!({ "sessionId": second_sid, "prompt": [{ "type": "text", "text": "start" }] }),
        )
        .await?;
    while !updates.iter().any(|n| {
        matches!(
            n.update,
            SessionUpdate::StateUpdate(StateUpdate::Running(_))
        )
    }) {
        let msg = h.recv_raw().await?;
        if msg.get("method").and_then(Value::as_str) == Some("session/update") {
            updates.push(serde_json::from_value(msg["params"].clone())?);
        }
    }
    let (closed, close_updates) = h
        .call(7, "session/close", json!({ "sessionId": second_sid }))
        .await?;
    assert!(closed.get("error").is_none(), "close failed: {closed}");
    assert!(close_updates.iter().any(|n| matches!(
        &n.update,
        SessionUpdate::StateUpdate(StateUpdate::Idle(idle))
            if idle.stop_reason == Some(StopReason::Cancelled)
    )));

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn list_config_resume_replay_close_and_delete_follow_v2_spec() -> TestResult {
    let mut h = AcpHarness::start(vec![script_text("Hello from Plasma!")]).await?;
    h.init_v2(1).await?;

    let cwd = h.cwd();
    let (new_resp, _) = h.call(2, "session/new", json!({ "cwd": cwd })).await?;
    let created: NewSessionResponse = serde_json::from_value(new_resp["result"].clone())?;
    let sid = created.session_id.0.to_string();

    let (cfg_resp, _) = h
        .call(
            3,
            "session/set_config_option",
            json!({
                "sessionId": sid,
                "configId": "thought_level",
                "type": "id",
                "value": "high"
            }),
        )
        .await?;
    let cfg_out: SetSessionConfigOptionResponse =
        serde_json::from_value(cfg_resp["result"].clone())?;
    assert!(cfg_out.config_options.iter().any(|o| {
        o.config_id.0.as_ref() == "thought_level"
            && serde_json::to_value(o)
                .ok()
                .and_then(|v| v["currentValue"].as_str().map(str::to_owned))
                .as_deref()
                == Some("high")
    }));

    let (bad_cfg, _) = h
        .call(
            4,
            "session/set_config_option",
            json!({
                "sessionId": sid,
                "configId": "nonexistent",
                "type": "id",
                "value": "x"
            }),
        )
        .await?;
    assert_eq!(bad_cfg["error"]["code"], -32602);

    let (p_resp, p_updates) = h
        .call(
            5,
            "session/prompt",
            json!({
                "sessionId": sid,
                "idempotencyKey": "turn-1",
                "prompt": [{ "type": "text", "text": "Say hi" }]
            }),
        )
        .await?;
    let ack: PromptResponse = serde_json::from_value(p_resp["result"].clone())?;
    if !p_updates
        .iter()
        .any(|n| matches!(n.update, SessionUpdate::StateUpdate(StateUpdate::Idle(_))))
    {
        let _ = h.drain_until_idle(&sid).await?;
    }

    let (close_resp, _) = h
        .call(6, "session/close", json!({ "sessionId": sid }))
        .await?;
    assert!(close_resp.get("error").is_none());

    let (list_resp, _) = h.call(7, "session/list", json!({ "cwd": cwd })).await?;
    let listed: ListSessionsResponse = serde_json::from_value(list_resp["result"].clone())?;
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.sessions[0].session_id.0.as_ref(), sid);
    assert!(
        listed.sessions[0]
            .updated_at
            .as_deref()
            .is_some_and(|t| t.ends_with('Z'))
    );

    let (bad_resume, _) = h
        .call(
            8,
            "session/resume",
            json!({
                "sessionId": sid,
                "cwd": cwd,
                "replayFrom": { "type": "_unsupported_cursor" }
            }),
        )
        .await?;
    assert_eq!(bad_resume["error"]["code"], -32602);

    let (resume_resp, replay_notifs) = h
        .call(
            9,
            "session/resume",
            json!({
                "sessionId": sid,
                "cwd": cwd,
                "replayFrom": { "type": "start" }
            }),
        )
        .await?;
    assert!(
        resume_resp.get("error").is_none(),
        "resume failed: {resume_resp}"
    );
    let _resumed: ResumeSessionResponse = serde_json::from_value(resume_resp["result"].clone())?;

    let replayed: Vec<SessionUpdate> = replay_notifs.into_iter().map(|n| n.update).collect();
    assert!(replayed.iter().any(|u| matches!(
        u,
        SessionUpdate::UserMessage(m) if m.message_id == ack.message_id
    )));
    assert!(replayed.iter().any(|u| matches!(
        u,
        SessionUpdate::AgentMessage(m)
            if m.content.value().is_some_and(|cs| cs.iter().any(|c| matches!(c, ContentBlock::Text(t) if t.text.contains("Hello from Plasma!"))))
    )));
    let replay_done_pos = replayed
        .iter()
        .position(|u| matches!(u, SessionUpdate::ReplayComplete(_)))
        .expect("ReplayComplete must be emitted");
    let state_pos = replayed
        .iter()
        .position(|u| matches!(u, SessionUpdate::StateUpdate(StateUpdate::Idle(_))))
        .expect(
            "StateUpdate must be emitted after ReplayComplete and before ResumeSessionResponse",
        );
    assert!(state_pos > replay_done_pos);

    let (del_resp, _) = h
        .call(10, "session/delete", json!({ "sessionId": sid }))
        .await?;
    assert!(del_resp.get("error").is_none());

    let (missing_resp, _) = h
        .call(
            11,
            "session/resume",
            json!({
                "sessionId": sid,
                "cwd": cwd
            }),
        )
        .await?;
    assert_eq!(missing_resp["error"]["code"], -32002);
    assert_eq!(missing_resp["error"]["data"]["sessionId"], sid);

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn restart_replays_original_blocks_and_accepts_new_keyless_prompts() -> TestResult {
    let data = tempfile::tempdir()?;
    let work1 = tempfile::tempdir()?;
    let work_path = std::fs::canonicalize(work1.path())?;
    let cwd = work_path.to_string_lossy().into_owned();

    let prompt = json!([
        { "type": "text", "text": "Review this note." },
        { "type": "resource", "resource": { "uri": "untitled:notes", "mimeType": "text/plain", "text": "hello" } },
        { "type": "text", "text": "End." },
        { "type": "resource_link", "uri": "untitled:other", "name": "Other note", "_meta": { "editor/line": 7 } }
    ]);
    let (sid, live) = {
        let mut h =
            AcpHarness::start_with_dirs(data.path(), work1, vec![script_text("First reply")])
                .await?;
        h.init_v2(1).await?;
        let (new_resp, _) = h.call(2, "session/new", json!({ "cwd": cwd })).await?;
        let sid = new_resp["result"]["sessionId"]
            .as_str()
            .ok_or("missing sessionId")?
            .to_owned();
        let (_, updates) = h
            .call(
                3,
                "session/prompt",
                json!({
                    "sessionId": sid,
                    "prompt": prompt
                }),
            )
            .await?;
        let (_, stop) = h.drain_all_until_idle(&sid).await?;
        assert_eq!(stop, StopReason::EndTurn);
        let live = updates
            .into_iter()
            .find_map(|n| match n.update {
                SessionUpdate::UserMessage(m) => Some(m),
                _ => None,
            })
            .ok_or("missing live user message")?;
        assert_eq!(serde_json::to_value(&live)?["content"], prompt);
        h.shutdown().await;
        (sid, live)
    };

    let work2 = tempfile::tempdir()?;
    std::fs::create_dir_all(&work_path)?;
    let mut h = AcpHarness::start_with_dirs(
        data.path(),
        work2,
        vec![script_text("Second reply after restart")],
    )
    .await?;
    h.init_v2(1).await?;
    let (res_resp, replay) = h
        .call(
            2,
            "session/resume",
            json!({
                "sessionId": sid,
                "cwd": cwd,
                "replayFrom": { "type": "start" }
            }),
        )
        .await?;
    assert!(res_resp.get("error").is_none(), "resume failed: {res_resp}");

    let replayed = replay
        .into_iter()
        .find_map(|n| match n.update {
            SessionUpdate::UserMessage(m) if m.message_id == live.message_id => Some(m),
            _ => None,
        })
        .ok_or("missing replayed user message")?;
    assert_eq!(live, replayed);

    let (_, mut upds) = h
        .call(
            3,
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": "second prompt" }]
            }),
        )
        .await?;
    let (more, stop) = h.drain_all_until_idle(&sid).await?;
    upds.extend(more);
    assert_eq!(stop, StopReason::EndTurn);
    let streamed: String = upds
        .iter()
        .filter_map(|n| match &n.update {
            SessionUpdate::AgentMessageChunk(c) => match &c.content {
                ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(
        streamed.contains("Second reply after restart"),
        "resumed keyless prompt was dropped: {streamed:?}"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn cancel_clears_queued_prompts() -> TestResult {
    let mut h = AcpHarness::start(vec![
        script_hang("Working..."),
        script_text("SHOULD NOT RUN"),
    ])
    .await?;
    h.init_v2(1).await?;
    let cwd = h.cwd();
    let (new_resp, _) = h.call(2, "session/new", json!({ "cwd": cwd })).await?;
    let sid = new_resp["result"]["sessionId"]
        .as_str()
        .ok_or("missing sessionId")?
        .to_owned();

    let (_, mut upds) = h
        .call(
            3,
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "first" }] }),
        )
        .await?;
    loop {
        if upds
            .iter()
            .any(|n| matches!(n.update, SessionUpdate::AgentMessageChunk(_)))
        {
            break;
        }
        let msg = h.recv_raw().await?;
        if msg.get("method").and_then(Value::as_str) == Some("session/update") {
            let notif: UpdateSessionNotification = serde_json::from_value(msg["params"].clone())?;
            upds.push(notif);
        }
    }
    let (_, more) = h
        .call(
            4,
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "queued second" }] }),
        )
        .await?;
    upds.extend(more);

    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": { "sessionId": sid }
    }))
    .await?;

    let (_, stop) = h.drain_all_until_idle(&sid).await?;
    assert_eq!(stop, StopReason::Cancelled);

    let mut line = String::new();
    let mut extra = Vec::new();
    while let Ok(Ok(n)) =
        tokio::time::timeout(Duration::from_millis(250), h.rx.read_line(&mut line)).await
    {
        if n == 0 {
            break;
        }
        if let Ok(msg) = serde_json::from_str::<Value>(&line)
            && msg.get("method").and_then(Value::as_str) == Some("session/update")
            && let Ok(notif) =
                serde_json::from_value::<UpdateSessionNotification>(msg["params"].clone())
        {
            extra.push(notif);
        }
        line.clear();
    }
    assert!(
        !extra.iter().any(|n| matches!(
            &n.update,
            SessionUpdate::AgentMessageChunk(_)
                | SessionUpdate::StateUpdate(StateUpdate::Running(_))
        )),
        "queued prompt started after session/cancel: {extra:?}"
    );
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn subagent_child_streams_updates_and_attaches_session_ref() -> TestResult {
    let parent_call = script_tool(
        "call_sub",
        "agent",
        json!({
            "description": "Check greeting",
            "prompt": "Reply with hello from child"
        }),
    );
    let child_reply = script_text("Hello from child subagent!");
    let parent_done = script_text("Parent finished.");

    let mut h = AcpHarness::start(vec![parent_call, child_reply, parent_done]).await?;
    h.init_v2(1).await?;
    let cwd = h.cwd();
    let (new_resp, _) = h.call(2, "session/new", json!({ "cwd": cwd })).await?;
    let sid = new_resp["result"]["sessionId"]
        .as_str()
        .ok_or("missing sessionId")?
        .to_owned();

    let (_, mut upds) = h
        .call(
            3,
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": "delegate to subagent" }]
            }),
        )
        .await?;
    let (more, stop) = h.drain_all_until_idle(&sid).await?;
    upds.extend(more);
    assert_eq!(stop, StopReason::EndTurn);

    let child_sid = upds
        .iter()
        .find_map(|n| match &n.update {
            SessionUpdate::SubagentUpdate(s) if n.session_id.0.as_ref() == sid => {
                Some(s.session_id.0.to_string())
            }
            _ => None,
        })
        .ok_or("expected SubagentUpdate on parent")?;

    assert!(
        upds.iter().any(|n| matches!(
            &n.update,
            SessionUpdate::ToolCallUpdate(tc)
                if tc.tool_call_id.0.as_ref() == "call_sub"
                    && tc.content.value().is_some_and(|cs| cs.iter().any(|c| matches!(
                        c,
                        ToolCallContent::Session(sr) if sr.session_id.0.as_ref() == child_sid
                    )))
        )),
        "expected ToolCallContent::Session referencing {child_sid}"
    );

    let child_text: String = upds
        .iter()
        .filter(|n| n.session_id.0.as_ref() == child_sid)
        .filter_map(|n| match &n.update {
            SessionUpdate::AgentMessageChunk(c) => match &c.content {
                ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            },
            SessionUpdate::AgentMessage(m) => m.content.value().and_then(|cs| {
                cs.iter().find_map(|c| match c {
                    ContentBlock::Text(t) => Some(t.text.as_str()),
                    _ => None,
                })
            }),
            _ => None,
        })
        .collect();
    assert!(
        child_text.contains("Hello from child subagent!"),
        "expected child session updates on {child_sid}, got {child_text:?}"
    );

    assert!(
        upds.iter().any(|n| matches!(
            &n.update,
            SessionUpdate::ToolCallUpdate(tc)
                if tc.tool_call_id.0.as_ref() == "call_sub"
                    && tc.status.value() == Some(&ToolCallStatus::Completed)
                    && tc.content.value().is_some_and(|cs| cs.iter().any(|c| matches!(
                        c,
                        ToolCallContent::Session(sr) if sr.session_id.0.as_ref() == child_sid
                    )))
        )),
        "completed agent ToolCallUpdate must preserve SessionReference to {child_sid}"
    );

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn explicit_default_model_overrides_persisted_model_selection() -> TestResult {
    use agent_client_protocol_schema::v2::SessionConfigKind;

    let data = tempfile::tempdir()?;
    let work = tempfile::tempdir()?;
    let (url, bodies) = start_replay(vec![]).await?;
    let mut provider = test_provider(url);
    let mut second = provider.models[0].clone();
    second.id = "test-2".into();
    provider.models.push(second);
    let mut cfg = Config::new(vec![provider], data.path().join("creds"));
    cfg.model = Some("replay/test-1".into());
    cfg.effort = Effort::MEDIUM;
    let kernel = Kernel::open(data.path(), cfg)?;
    kernel
        .select_model_for(None, Some("replay/test-1"), None)
        .await?;

    let (client_io, server_io) = tokio::io::duplex(256 * 1024);
    let (server_r, server_w) = tokio::io::split(server_io);
    let (client_r, client_w) = tokio::io::split(client_io);

    let cancel = CancellationToken::new();
    let server_task = tokio::spawn(plasma_acp::serve_io(
        kernel.clone(),
        "0.2.0-test".into(),
        Some("replay/test-2".into()),
        server_r,
        server_w,
        cancel.clone(),
    ));

    let mut h = AcpHarness {
        _data: data,
        bodies,
        work,
        kernel,
        cancel,
        server_task,
        tx: client_w,
        rx: BufReader::new(client_r),
    };
    h.init_v2(1).await?;
    let cwd = h.work.path().to_string_lossy().into_owned();
    let (resp, _) = h
        .call(2, "session/new", json!({ "cwd": cwd, "mcpServers": [] }))
        .await?;
    let new_resp: NewSessionResponse = serde_json::from_value(resp["result"].clone())?;
    let model_opt = new_resp
        .config_options
        .iter()
        .find(|o| o.config_id.0.as_ref() == "model")
        .ok_or("missing model config option")?;
    let current = match &model_opt.kind {
        SessionConfigKind::Select(sel) => sel.current_value.0.as_ref(),
        _ => "",
    };
    assert_eq!(current, "replay/test-2");

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn cancelled_tool_call_reports_cancelled_live_and_on_replay() -> TestResult {
    let mut h = AcpHarness::start(vec![script_tool(
        "call_sleep_cancel",
        "shell",
        json!({ "command": "sleep 30" }),
    )])
    .await?;
    h.init_v2(1).await?;

    let cwd = h.cwd();
    let (new_resp, _) = h.call(2, "session/new", json!({ "cwd": cwd })).await?;
    let created: NewSessionResponse = serde_json::from_value(new_resp["result"].clone())?;
    let sid = created.session_id.0.to_string();

    let (_, mut updates) = h
        .call(
            3,
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [{ "type": "text", "text": "run sleep" }]
            }),
        )
        .await?;

    while !updates.iter().any(|n| {
        matches!(
            &n.update,
            SessionUpdate::ToolCallUpdate(tc)
                if tc.tool_call_id.0.as_ref() == "call_sleep_cancel"
                    && tc.status.value() == Some(&ToolCallStatus::InProgress)
        )
    }) {
        let msg = h.recv_raw().await?;
        if msg.get("method").and_then(Value::as_str) == Some("session/update") {
            updates.push(serde_json::from_value(msg["params"].clone())?);
        }
    }

    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": { "sessionId": sid }
    }))
    .await?;

    let tail = h.drain_until_idle(&sid).await?;
    assert!(
        tail.iter().any(|u| matches!(
            u,
            SessionUpdate::ToolCallUpdate(tc)
                if tc.tool_call_id.0.as_ref() == "call_sleep_cancel"
                    && tc.status.value() == Some(&ToolCallStatus::Cancelled)
        )),
        "expected live ToolCallStatus::Cancelled, got {tail:?}"
    );
    assert!(tail.iter().any(|u| matches!(
        u,
        SessionUpdate::StateUpdate(StateUpdate::Idle(idle))
            if idle.stop_reason == Some(StopReason::Cancelled)
    )));

    let (close_resp, _) = h
        .call(4, "session/close", json!({ "sessionId": sid }))
        .await?;
    assert!(
        close_resp.get("error").is_none(),
        "close failed: {close_resp}"
    );

    let (resume_resp, replay_notifs) = h
        .call(
            5,
            "session/resume",
            json!({
                "sessionId": sid,
                "cwd": cwd,
                "replayFrom": { "type": "start" }
            }),
        )
        .await?;
    assert!(
        resume_resp.get("error").is_none(),
        "resume failed: {resume_resp}"
    );
    assert!(
        replay_notifs.iter().any(|n| matches!(
            &n.update,
            SessionUpdate::ToolCallUpdate(tc)
                if tc.tool_call_id.0.as_ref() == "call_sleep_cancel"
                    && tc.status.value() == Some(&ToolCallStatus::Cancelled)
        )),
        "expected replayed ToolCallStatus::Cancelled, got {replay_notifs:?}"
    );

    h.shutdown().await;
    Ok(())
}

fn script_refusal() -> Script {
    Script {
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"content":"I can't help"}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"content_filter"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

async fn new_session(h: &mut AcpHarness) -> Result<String, Box<dyn std::error::Error>> {
    h.init_v2(1).await?;
    let (resp, _) = h.call(2, "session/new", json!({ "cwd": h.cwd() })).await?;
    Ok(resp["result"]["sessionId"]
        .as_str()
        .ok_or("missing sessionId")?
        .to_owned())
}

#[tokio::test]
async fn a_provider_refusal_ends_the_prompt_with_refusal() -> TestResult {
    let mut h = AcpHarness::start(vec![script_refusal()]).await?;
    let sid = new_session(&mut h).await?;
    h.call(
        3,
        "session/prompt",
        json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "do it" }] }),
    )
    .await?;
    let (_, stop) = h.drain_all_until_idle(&sid).await?;
    assert_eq!(stop, StopReason::Refusal);
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_skill_command_keeps_its_attachments_on_the_user_message() -> TestResult {
    let mut h = AcpHarness::start(vec![script_text("reviewed")]).await?;
    let dir = h.work.path().join(".plasma/skills/review");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("SKILL.md"),
        "---\ndescription: Review\n---\nReview $ARGUMENTS.",
    )?;
    let sid = new_session(&mut h).await?;
    let (resp, _) = h
        .call(
            3,
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [
                    { "type": "text", "text": "/review this" },
                    { "type": "resource", "resource": { "uri": "untitled:notes", "mimeType": "text/plain", "text": "hello" } }
                ]
            }),
        )
        .await?;
    assert!(resp.get("error").is_none(), "prompt failed: {resp}");
    let (_, stop) = h.drain_all_until_idle(&sid).await?;
    assert_eq!(stop, StopReason::EndTurn);
    let msgs = h.kernel.reader().await?.messages(&sid)?.val;
    let user = msgs
        .iter()
        .find(|m| m.role == "user")
        .ok_or("missing user message")?;
    let file = user
        .parts
        .iter()
        .find(|p| p.kind == "file")
        .ok_or("command dropped its attachment")?;
    assert_eq!(file.data["text"], "hello");
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_resumed_session_replays_the_compact_prompt_before_the_compaction() -> TestResult {
    let mut h = AcpHarness::start(vec![script_text("First reply"), script_text("Summary")]).await?;
    let sid = new_session(&mut h).await?;
    h.call(
        3,
        "session/prompt",
        json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "hi" }] }),
    )
    .await?;
    h.drain_all_until_idle(&sid).await?;
    let (_, live) = h
        .call(
            4,
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "/compact" }] }),
        )
        .await?;
    let (more, stop) = h.drain_all_until_idle(&sid).await?;
    assert_eq!(stop, StopReason::EndTurn);
    let live = live
        .into_iter()
        .chain(more)
        .find_map(|n| match n.update {
            SessionUpdate::UserMessage(m) => Some(m),
            _ => None,
        })
        .ok_or("missing live /compact message")?;

    let (resp, replay) = h
        .call(
            5,
            "session/resume",
            json!({ "sessionId": sid, "cwd": h.cwd(), "replayFrom": { "type": "start" } }),
        )
        .await?;
    assert!(resp.get("error").is_none(), "resume failed: {resp}");
    let updates: Vec<SessionUpdate> = replay.into_iter().map(|n| n.update).collect();
    let user = updates
        .iter()
        .position(|u| matches!(u, SessionUpdate::UserMessage(m) if *m == live))
        .ok_or("the /compact prompt was not replayed")?;
    let compaction = updates
        .iter()
        .position(|u| matches!(u, SessionUpdate::CompactionUpdate(_)))
        .ok_or("missing compaction update")?;
    assert_eq!(compaction, user + 1);
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_failed_delete_keeps_the_session_attached() -> TestResult {
    let mut h = AcpHarness::start(Vec::new()).await?;
    let sid = new_session(&mut h).await?;
    h.kernel.shutdown().await;

    let (del_resp, _) = h
        .call(3, "session/delete", json!({ "sessionId": sid }))
        .await?;
    assert!(del_resp.get("error").is_some(), "{del_resp}");
    assert_ne!(del_resp["error"]["code"], -32002);

    let (prompt_resp, _) = h
        .call(
            4,
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "hi" }] }),
        )
        .await?;
    assert_ne!(prompt_resp["error"]["code"], -32002, "{prompt_resp}");

    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_image_prompt_block_reaches_the_provider_as_an_image() -> TestResult {
    let mut h = AcpHarness::start(vec![script_text("a red pixel")]).await?;
    let sid = new_session(&mut h).await?;
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";
    let (resp, _) = h
        .call(
            3,
            "session/prompt",
            json!({
                "sessionId": sid,
                "prompt": [
                    { "type": "text", "text": "what is this?" },
                    { "type": "image", "mimeType": "image/png", "data": png }
                ]
            }),
        )
        .await?;
    assert!(resp.get("error").is_none(), "prompt failed: {resp}");
    let (_, stop) = h.drain_all_until_idle(&sid).await?;
    assert_eq!(stop, StopReason::EndTurn);

    let msgs = h.kernel.reader().await?.messages(&sid)?.val;
    let user = msgs
        .iter()
        .find(|m| m.role == "user")
        .ok_or("missing user message")?;
    let image = user
        .parts
        .iter()
        .find(|p| p.kind == "image")
        .ok_or("image part not persisted")?;
    assert_eq!(image.data["media_type"], "image/png");
    assert_eq!(image.data["data"], png);

    let bodies = h
        .bodies
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let req: Value = serde_json::from_str(bodies.first().ok_or("no provider request")?)?;
    let want = format!("data:image/png;base64,{png}");
    let sent = req["messages"]
        .as_array()
        .ok_or("no messages")?
        .iter()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_array())
        .flatten()
        .any(|c| c["type"] == "image_url" && c["image_url"]["url"] == want.as_str());
    assert!(sent, "provider request lacks the image: {req}");
    h.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_stops_reading_gets_the_whole_reply_after_a_burst() -> TestResult {
    let parts: Vec<String> = (0..12_000).map(|i| format!("[{i}]")).collect();
    let mut burst = script_text("");
    burst.chunks[0] = parts
        .iter()
        .map(|t| chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})))
        .collect();
    let mut h = AcpHarness::start(vec![burst, script_text("still here")]).await?;
    let sid = new_session(&mut h).await?;

    for (id, expected) in [(3, parts.concat()), (4, "still here".to_owned())] {
        let (_, mut updates) = h
            .call(
                id,
                "session/prompt",
                json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "go" }] }),
            )
            .await?;
        tokio::time::timeout(Duration::from_secs(60), async {
            while h.kernel.running(&sid) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await?;
        let (rest, stop) = h.drain_all_until_idle(&sid).await?;
        assert_eq!(stop, StopReason::EndTurn);
        updates.extend(rest);

        let mut reply = String::new();
        for n in &updates {
            match &n.update {
                SessionUpdate::AgentMessageChunk(c) => {
                    if let ContentBlock::Text(t) = &c.content {
                        reply.push_str(&t.text);
                    }
                }
                SessionUpdate::AgentMessage(m) => {
                    reply = m
                        .content
                        .value()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| match c {
                            ContentBlock::Text(t) => Some(t.text.as_str()),
                            _ => None,
                        })
                        .collect();
                }
                _ => {}
            }
        }
        assert!(
            reply == expected,
            "got {} bytes, expected {}",
            reply.len(),
            expected.len()
        );
    }
    h.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_archived_session_is_unlisted_and_still_resumes_by_id() -> TestResult {
    let mut h = AcpHarness::start(Vec::new()).await?;
    let archived = new_session(&mut h).await?;
    let cwd = h.cwd();
    let (resp, _) = h.call(3, "session/new", json!({ "cwd": cwd })).await?;
    let open: NewSessionResponse = serde_json::from_value(resp["result"].clone())?;
    h.kernel
        .set_metadata(&archived, json!({ "archived": true }))
        .await?;

    let (resp, _) = h.call(4, "session/list", json!({ "cwd": cwd })).await?;
    let listed: ListSessionsResponse = serde_json::from_value(resp["result"].clone())?;
    let ids: Vec<_> = listed.sessions.iter().map(|s| &s.session_id).collect();
    assert_eq!(ids, [&open.session_id]);

    let (resp, _) = h
        .call(
            5,
            "session/resume",
            json!({ "sessionId": archived, "cwd": cwd }),
        )
        .await?;
    assert!(resp.get("error").is_none(), "{resp}");
    h.shutdown().await;
    Ok(())
}
