use plasma_kernel::local::{Local, Opts};
use plasma_kernel::{Config, Kernel};
use plasma_protocol::{
    AssistantPart, Client, FinishReason, MessageListQuery, PromptRequest, SessionCreateRequest,
    SessionMessage,
};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use plasma_store::{Event, NewEvent, Reader, Store};
use plasma_tui::theme::Theme;
use plasma_tui::transcript::{Renderer, sequence, subagents};
use plasma_tui::wiring::{self, LaunchArgs};
use plasma_tui_core::{AppState, Effect, Msg, update};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
const TURNS: usize = 170;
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

fn start(root: &Path, address: std::net::SocketAddr) -> R<(Kernel, Local)> {
    let data = root.join("data");
    let mut config = Config::new(
        vec![Provider {
            name: "local".into(),
            wire: Wire::OpenaiChat,
            base_url: format!("http://{address}"),
            auth: Auth::None,
            headers: Vec::new(),
            models: vec![Model {
                id: "history-replay".into(),
                context: Some(1_000_000),
                ..Model::default()
            }],
            reasoning: Reasoning::default(),
        }],
        data.join("cred"),
    );
    config.model = Some("local/history-replay".into());
    config.skill_load = |work| plasma_kernel::skills::scan(&work.join("home"), work);
    let options = Opts {
        dir: root.display().to_string(),
        model: config.model.clone(),
        config: None,
    };
    let kernel = Kernel::open(&data, config)?;
    let local = Local::new(kernel.clone(), options);
    Ok((kernel, local))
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

async fn play(client: &Client, session: &str, turn: usize) -> R {
    client
        .prompt(
            session,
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
        if !client
            .active_sessions()
            .await?
            .iter()
            .any(|active| active == session)
        {
            let page = client
                .messages(session, &MessageListQuery::default())
                .await?;
            if page.data.iter().any(|message| {
                matches!(message, SessionMessage::Assistant(message)
                    if message.finish == Some(FinishReason::Stop)
                    && message.content.iter().any(|part| matches!(part,
                        AssistantPart::Text { text } if text.contains(&expected))))
            }) {
                return Ok(());
            }
        }
        assert!(Instant::now() < deadline, "turn {turn} did not finish");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn seed_copies(data: &Path, session: &str) -> R {
    let events = Reader::open(data)?.aggregate(session)?;
    let first = events
        .iter()
        .rposition(|event| event.kind == "prompt.queued")
        .ok_or("no turn to copy")?;
    let mut copies = Vec::new();
    for turn in 2..TURNS - 1 {
        for event in &events[first..] {
            copies.push(copy_for_turn(event, turn)?);
        }
    }
    Store::open(data)?.append(copies)?;
    Ok(())
}

fn copy_for_turn(event: &Event, turn: usize) -> R<NewEvent> {
    let mut text = serde_json::to_string(event)?;
    for id in ["\"ev_", "inbox_", "msg_", ":\"turn_"] {
        text = text.replace(id, &format!("{id}{turn:03}_"));
    }
    for marker in ["prompt", "call", "tool", "output", "final"] {
        text = text.replace(
            &format!("history-{marker}-001"),
            &format!("history-{marker}-{turn:03}"),
        );
    }
    let event: Event = serde_json::from_str(&text)?;
    Ok(NewEvent {
        id: event.id,
        aggregate_id: event.aggregate_id,
        kind: event.kind,
        version: event.version,
        data: event.data,
    })
}

#[tokio::test]
async fn history_survives_fresh_local_clients_and_kernel_restart() -> R {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path();
    std::fs::create_dir(root.join("home"))?;
    std::fs::write(
        root.join("AGENTS.md"),
        "This is an isolated history replay test.\n",
    )?;
    let replay = Replay::start()?;
    let (kernel, local) = start(root, replay.address)?;
    let client = local.client();
    let session = client
        .create_session(&SessionCreateRequest::default())
        .await?;
    for turn in 0..2 {
        play(&client, &session.id, turn).await?;
    }
    drop(client);
    drop(local);
    kernel.shutdown().await;
    drop(kernel);
    seed_copies(&root.join("data"), &session.id)?;

    let (kernel, local) = start(root, replay.address)?;
    let client = local.client();
    play(&client, &session.id, TURNS - 1).await?;
    let requests = 3 * 2 + 1;
    assert_eq!(replay.calls.load(Ordering::SeqCst), requests);
    let newest = newest_message(&client, &session.id).await?;
    check_resumed_history(&local.client(), &session.id).await?;
    assert_eq!(newest_message(&client, &session.id).await?, newest);
    drop(client);
    drop(local);
    kernel.shutdown().await;
    drop(kernel);

    let (kernel, local) = start(root, replay.address)?;
    let client = local.client();
    check_resumed_history(&client, &session.id).await?;
    assert_eq!(newest_message(&client, &session.id).await?, newest);
    assert_eq!(
        replay.calls.load(Ordering::SeqCst),
        requests,
        "resuming never sends a model request"
    );
    kernel.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_background_session_is_named_once_its_first_prompt_starts() -> R {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path();
    std::fs::create_dir(root.join("home"))?;
    let replay = Replay::start()?;
    let (kernel, local) = start(root, replay.address)?;
    let client = local.client();
    let mut state = AppState::default();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let session = client
            .create_session(&SessionCreateRequest::default())
            .await?;
        ids.push(session.id.clone());
        update(&mut state, Msg::SessionLoaded(Box::new(session)));
    }
    update(
        &mut state,
        Msg::SelectSession {
            session_id: ids[0].clone(),
        },
    );
    let mut events = local.events();
    events.subscribe().await?;
    client
        .prompt(
            &ids[1],
            &PromptRequest {
                text: "history-prompt-001".into(),
                files: Vec::new(),
                id: None,
                delivery: None,
            },
        )
        .await?;
    let mut updated = None;
    let mut named = None;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), events.next()).await??;
        let kind = event.event_type.clone();
        if kind == "session.updated" {
            updated = Some(event.created);
        }
        update(&mut state, Msg::Event(Box::new(event)));
        if kind == "session.execution.started" {
            let session = state.sessions.get(&ids[1]).ok_or("no session")?;
            let rows = plasma_tui_core::home::home(&state).now.rows;
            named = Some((
                session.title.clone(),
                Some(session.updated),
                rows.into_iter().map(|row| row.name).collect::<Vec<_>>(),
            ));
        }
        if kind == "session.idle" {
            break;
        }
    }
    kernel.shutdown().await;
    assert_eq!(
        named,
        Some((
            Some("history-prompt-001".into()),
            updated,
            vec!["history-prompt-001".into()]
        ))
    );
    Ok(())
}

async fn check_resumed_history(client: &Client, session: &str) -> R {
    let session = session.to_owned();
    let mut state = AppState::default();
    let args = LaunchArgs {
        directory: Some(std::env::current_dir()?.display().to_string()),
        session_id: Some(session.clone()),
        ..LaunchArgs::default()
    };
    assert_eq!(
        wiring::initial_session(client, &args).await?,
        Some(session.clone())
    );
    let resumed = LaunchArgs {
        session_id: None,
        continue_session: true,
        ..args.clone()
    };
    assert_eq!(
        wiring::initial_session(client, &resumed).await?,
        Some(session.clone()),
        "-c picks the root session even though its child ran last"
    );
    let _ = update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
            "id": "evt_ready",
            "type": "kernel.ready",
            "created": 0.0,
            "data": {}
        }))?)),
    );
    let fetch = update(
        &mut state,
        Msg::SelectSession {
            session_id: session.clone(),
        },
    );
    for effect in fetch {
        let msg = wiring::execute(client, None, effect).await;
        let _ = update(&mut state, msg);
    }
    let previous_count = state.transcript.messages(&session).len();
    assert_eq!(previous_count, TURNS * 3, "the whole session opens at once");
    let tasks = wiring::execute(
        client,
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
    assert!(
        update(&mut state, Msg::LoadOlder).is_empty(),
        "nothing older is left to page in"
    );
    let messages = state.transcript.messages(&session);
    let ids: BTreeSet<_> = messages.iter().map(|message| &message.id).collect();
    assert_eq!(ids.len(), messages.len(), "duplicate history message");
    let blocks = state.blocks();
    let agents = subagents(&state.tasks, state.active_session());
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
        "fresh client: {previous_count} messages; every prompt, final reply and tool output rendered once in fullscreen/inline at widths 100/47"
    );
    Ok(())
}
