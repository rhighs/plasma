use plasma_protocol::{
    AssistantPart, Client, Endpoint, FinishReason, MessageListQuery, PromptRequest,
    SessionCreateRequest, SessionMessage, ToolContent, ToolState,
};
use plasma_tui::theme::Theme;
use plasma_tui::transcript::{Renderer, sequence, subagents};
use plasma_tui::wiring::{self, HandshakeArgs};
use plasma_tui_core::{AppState, Effect, Msg, update};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
const TURNS: usize = 170;
const CHILD_URL: &str = "PLASMA_HISTORY_TEST_URL";
const CHILD_SESSION: &str = "PLASMA_HISTORY_TEST_SESSION";
const CHILD_TASK: &str = "history-child-task";
const CHILD_RESULT: &str = "history-output-child result from the subagent";

struct Replay {
    address: std::net::SocketAddr,
    stopped: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
    thread: Option<JoinHandle<R>>,
}

impl Replay {
    fn start() -> R<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let stopped = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let stop = Arc::clone(&stopped);
        let count = Arc::clone(&calls);
        let thread = std::thread::spawn(move || {
            for connection in listener.incoming() {
                let mut connection = connection?;
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                replay(&mut connection, &count)?;
            }
            Ok(())
        });
        Ok(Self {
            address,
            stopped,
            calls,
            thread: Some(thread),
        })
    }
}

impl Drop for Replay {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
        if let Some(thread) = self.thread.take() {
            let result = thread.join();
            if !std::thread::panicking() {
                assert!(matches!(result, Ok(Ok(()))), "replay thread failed");
            }
        }
    }
}

fn replay(connection: &mut TcpStream, calls: &AtomicUsize) -> R {
    connection.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut request = BufReader::new(&mut *connection);
    let mut line = String::new();
    request.read_line(&mut line)?;
    if line.starts_with("GET /models ") {
        let body = json!({"data":[{"id":"history-replay","object":"model"}]}).to_string();
        write!(
            connection,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )?;
        return Ok(());
    }
    assert!(line.starts_with("POST /chat/completions "), "{line}");
    calls.fetch_add(1, Ordering::SeqCst);
    let mut length = 0;
    loop {
        line.clear();
        if request.read_line(&mut line)? == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse()?;
        }
    }
    let mut body = vec![0; length];
    request.read_exact(&mut body)?;
    let body: serde_json::Value = serde_json::from_slice(&body)?;
    assert_eq!(body["model"], "history-replay");
    let messages = body["messages"].as_array().ok_or("missing messages")?;
    let text_of = |message: &serde_json::Value| match &message["content"] {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    let last = messages.last().ok_or("empty request")?;
    let prompt = messages
        .iter()
        .rev()
        .filter(|message| message["role"] == "user")
        .map(text_of)
        .find(|text| text.contains("history-prompt-") || text.contains(CHILD_TASK))
        .ok_or("no history prompt")?;
    let turn: usize = prompt
        .split_once("history-prompt-")
        .and_then(|(_, rest)| rest.get(..3))
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0);
    let (delta, finish) = if prompt.contains(CHILD_TASK) {
        (json!({"content": CHILD_RESULT}), "stop")
    } else if last["role"] == "tool" {
        (
            json!({"content":format!("history-final-{turn:03}\n\nThis final reply was saved after its tool completed.")}),
            "stop",
        )
    } else if turn == 0 {
        let arguments = json!({"description": "history child", "prompt": CHILD_TASK}).to_string();
        (
            json!({"tool_calls":[{"index":0,"id":"history-call-000",
                "type":"function","function":{"name":"agent","arguments":arguments}}]}),
            "tool_calls",
        )
    } else {
        let arguments = json!({
            "command": format!("printf 'history-%s-%03d\\n' output {turn}"),
            "description": format!("history-tool-{turn:03}")
        })
        .to_string();
        (
            json!({"tool_calls":[{"index":0,"id":format!("history-call-{turn:03}"),
                "type":"function","function":{"name":"shell","arguments":arguments}}]}),
            "tool_calls",
        )
    };
    write!(
        connection,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
    )?;
    for chunk in [
        json!({"choices":[{"index":0,"delta":delta}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":finish}]}),
        json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":12}}),
    ] {
        write!(connection, "data: {chunk}\n\n")?;
    }
    connection.write_all(b"data: [DONE]\n\n")?;
    Ok(())
}

struct Server {
    child: Child,
    endpoint: Endpoint,
    password: String,
}

impl Server {
    fn start(root: &Path) -> R<Self> {
        let binary = std::env::var_os("PLASMA_HISTORY_TEST_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var_os("CARGO_TARGET_DIR")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
                    .join("debug/plasma")
            });
        assert!(
            binary.is_file(),
            "build first: cargo build -p plasma-cli -p plasma-tui"
        );
        let child = Command::new(binary)
            .args(["serve", "--port", "0", "--yolo"])
            .current_dir(root)
            .env("HOME", root.join("home"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("PLASMA_STATE", root.join("state/plasma"))
            .env_remove("PLASMA_AUTH")
            .env_remove("PLASMA_MODEL")
            .env_remove("PLASMA_CONFIG_HOME")
            .env_remove("PLASMA_CONFIG_FILE")
            .env_remove("PLASMA_CONFIG_CONTENT")
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(root.join("server.stderr"))?)
            .spawn()?;
        let mut server = Self {
            child,
            endpoint: Endpoint::parse("http://127.0.0.1:1")?,
            password: String::new(),
        };
        let stdout = server.child.stdout.take().ok_or("missing server stdout")?;
        let mut line = String::new();
        if BufReader::new(stdout).read_line(&mut line)? == 0 {
            let status = server.child.wait()?;
            let stderr = std::fs::read_to_string(root.join("server.stderr"))?;
            return Err(format!("server exited with {status}: {stderr}").into());
        }
        let started: serde_json::Value = serde_json::from_str(&line)?;
        let registration = std::fs::read_to_string(
            started["registration"]
                .as_str()
                .ok_or("missing registration")?,
        )?;
        let password: String = serde_json::from_str(
            registration
                .lines()
                .find_map(|line| line.strip_prefix("password = "))
                .ok_or("missing password")?,
        )?;
        let url = started["url"].as_str().ok_or("missing server URL")?;
        assert!(url.starts_with("http://127.0.0.1:"));
        server.endpoint = Endpoint::parse(url)?.with_password(password.clone());
        server.password = password;
        Ok(server)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn resume_process(root: &Path, server: &Server, session: &str) -> R {
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", "history_resume_client_process", "--nocapture"])
        .current_dir(root)
        .env(CHILD_URL, server.endpoint.url().as_str())
        .env("PLASMA_HISTORY_TEST_PASSWORD", &server.password)
        .env(CHILD_SESSION, session)
        .output()?;
    assert!(
        output.status.success(),
        "fresh client failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    print!("{}", String::from_utf8_lossy(&output.stdout));
    Ok(())
}

async fn newest_message(client: &Client, session: &str) -> R<String> {
    let page = client
        .messages(session, &MessageListQuery::default())
        .await?;
    Ok(match page.data.first().ok_or("empty history")? {
        SessionMessage::User(message) => message.id.clone(),
        SessionMessage::Assistant(message) => message.id.clone(),
        other => format!("{other:?}"),
    })
}

#[tokio::test]
async fn real_server_history_survives_fresh_clients_and_restart() -> R {
    let root = std::env::temp_dir().join(format!(
        "plasma-history-resume-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("home"))?;
    std::fs::create_dir_all(root.join("home/.plasma"))?;
    std::fs::create_dir_all(root.join("config/plasma/cells/local"))?;
    std::fs::write(
        root.join("AGENTS.md"),
        "This is an isolated history replay test.\n",
    )?;
    let replay = Replay::start()?;
    std::fs::write(
        root.join("home/.plasma/config.toml"),
        "model = 'local/history-replay'\n[web.search]\nprovider = 'none'\n[resources]\nenabled = false\n",
    )?;
    std::fs::write(
        root.join("config/plasma/cells/local/cell.toml"),
        format!(
            "kind = 'provider'\nwire = 'openai-chat'\ndiscovery = 'none'\nbase_url = 'http://{}'\n\n\
             [[models]]\nid = 'history-replay'\ncontext = 1000000\n",
            replay.address
        ),
    )?;
    let server = Server::start(&root)?;
    let client = Client::new(server.endpoint.clone())?;
    let session = client
        .create_session(&SessionCreateRequest::default())
        .await?;
    for turn in 0..TURNS {
        client
            .prompt(
                &session.id,
                &PromptRequest {
                    text: format!("history-prompt-{turn:03}"),
                    files: Vec::new(),
                    id: None,
                    delivery: None,
                },
            )
            .await?;
        let deadline = Instant::now() + Duration::from_secs(20);
        let expected = format!("history-final-{turn:03}");
        loop {
            if !client.active_sessions().await?.contains(&session.id) {
                let page = client
                    .messages(&session.id, &MessageListQuery::default())
                    .await?;
                if page.data.iter().any(|message| {
                    matches!(message, SessionMessage::Assistant(message)
                        if message.finish == Some(FinishReason::Stop)
                        && message.content.iter().any(|part| matches!(part,
                            AssistantPart::Text { text } if text.contains(&expected))))
                }) {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "turn {turn} did not finish; {root:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    let requests = TURNS * 2 + 1;
    assert_eq!(replay.calls.load(Ordering::SeqCst), requests);
    let newest = newest_message(&client, &session.id).await?;
    resume_process(&root, &server, &session.id)?;
    assert_eq!(newest_message(&client, &session.id).await?, newest);
    drop(server);
    let server = Server::start(&root)?;
    resume_process(&root, &server, &session.id)?;
    let client = Client::new(server.endpoint.clone())?;
    assert_eq!(newest_message(&client, &session.id).await?, newest);
    assert_eq!(
        replay.calls.load(Ordering::SeqCst),
        requests,
        "resuming never sends a model request"
    );
    drop(server);
    drop(replay);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn history_resume_client_process() -> R {
    let Ok(url) = std::env::var(CHILD_URL) else {
        return Ok(());
    };
    let session = std::env::var(CHILD_SESSION)?;
    let client = Client::new(
        Endpoint::parse(&url)?.with_password(std::env::var("PLASMA_HISTORY_TEST_PASSWORD")?),
    )?;
    let mut state = AppState::default();
    let args = HandshakeArgs {
        directory: Some(std::env::current_dir()?.display().to_string()),
        session_id: Some(session.clone()),
        ..HandshakeArgs::default()
    };
    assert_eq!(
        wiring::initial_session(&client, &args, None).await?,
        Some(session.clone())
    );
    let resumed = HandshakeArgs {
        session_id: None,
        continue_session: true,
        ..args.clone()
    };
    assert_eq!(
        wiring::initial_session(&client, &resumed, None).await?,
        Some(session.clone()),
        "-c picks the root session even though its child ran last"
    );
    let _ = update(
        &mut state,
        Msg::Connection {
            status: plasma_tui_core::ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    let fetch = update(
        &mut state,
        Msg::SelectSession {
            session_id: session.clone(),
        },
    );
    for effect in fetch {
        let msg = wiring::execute(&client, None, effect).await;
        let _ = update(&mut state, msg);
    }
    let mut previous_count = state.transcript.messages(&session).len();
    assert_eq!(previous_count, plasma_tui_core::transcript::MESSAGE_WINDOW);
    let tasks = wiring::execute(
        &client,
        None,
        Effect::FetchTasks {
            session_id: session.clone(),
        },
    )
    .await;
    assert!(matches!(&tasks, Msg::TasksLoaded { tasks, .. } if tasks.len() == 1));
    let _ = update(&mut state, tasks);
    let mut renderer = Renderer::new(Theme::default());
    renderer.set_expand_all(true);
    let mut pages = 0;
    loop {
        let effects = update(&mut state, Msg::LoadOlder);
        if effects.is_empty() {
            break;
        }
        assert_eq!(effects.len(), 1);
        assert!(matches!(
            &effects[0],
            Effect::FetchMessages {
                cursor: Some(_),
                ..
            }
        ));
        let completed = wiring::execute(&client, None, effects[0].clone()).await;
        let messages = match &completed {
            Msg::OlderMessagesLoaded { messages, .. } => messages,
            other => return Err(format!("unexpected page result: {other:?}").into()),
        };
        for message in messages {
            if let SessionMessage::Assistant(message) = message {
                for part in &message.content {
                    if let AssistantPart::Tool { state, .. } = part {
                        assert!(matches!(state, ToolState::Completed { content, .. }
                            if content.iter().any(|part| matches!(part,
                                ToolContent::Text { text } if text.contains("history-output-")))));
                    }
                }
            }
        }
        let _ = update(&mut state, completed);
        let messages = state.transcript.messages(&session);
        assert!(
            messages.len() > previous_count,
            "page did not grow retained history"
        );
        let ids: BTreeSet<_> = messages.iter().map(|message| &message.id).collect();
        assert_eq!(ids.len(), messages.len(), "duplicate history message");
        previous_count = messages.len();
        pages += 1;
        assert!(pages < 20, "paging did not reach the beginning");
    }
    assert!(pages > 1);
    assert_eq!(previous_count, TURNS * 3);
    let blocks = state.blocks();
    let agents = subagents(&state.workflow, state.active_session());
    let items = sequence(&blocks, &agents);
    for width in [100, 47] {
        let count = renderer.measure(&items, 0.0, width);
        let full = renderer.rows(&items, 0..count);
        renderer.reset();
        let plan = renderer.plan(&blocks, &agents, false, 0.0, width);
        let inline: Vec<_> = plan
            .commit
            .into_iter()
            .chain(plan.tail)
            .flat_map(|item| item.lines)
            .collect();
        for lines in [&full, &inline] {
            let text = lines
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let mut order = Vec::new();
            for turn in 0..TURNS {
                let output = if turn == 0 {
                    "history-output-child".to_string()
                } else {
                    format!("history-output-{turn:03}")
                };
                for marker in [
                    format!("history-prompt-{turn:03}"),
                    output,
                    format!("history-final-{turn:03}"),
                ] {
                    let count = text.matches(&marker).count();
                    assert!(
                        count == 1 || turn == 0 && count >= 1,
                        "{marker} at width {width}: {count}"
                    );
                    order.push(text.find(&marker).ok_or("missing marker")?);
                }
            }
            assert!(
                order.windows(2).all(|pair| pair[0] < pair[1]),
                "prompts, tool results and final replies keep their order at width {width}"
            );
        }
    }
    println!(
        "fresh client: {previous_count} messages, {pages} older pages; every prompt, final reply and tool output rendered once in fullscreen/inline at widths 100/47"
    );
    Ok(())
}
