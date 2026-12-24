#![cfg(unix)]

use plasma_kernel::local::{Local, Opts};
use plasma_kernel::{Config, Kernel};
use plasma_protocol::{Client, EventClient, SessionCreateRequest};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use plasma_tui::wiring;
use plasma_tui_core::transcript::{BlockId, BlockKind, ToolCall, ToolStatus};
use plasma_tui_core::{AppState, Effect, Mode, Msg, update};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, timeout_at};

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const WAIT_FOR_GO: &str = "until [ -f go ]; do sleep 0.02; done; echo went";

fn provider() -> R<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    std::thread::spawn(move || {
        for connection in listener.incoming().flatten() {
            let _ = reply(connection);
        }
    });
    Ok(address)
}

fn reply(mut connection: TcpStream) -> R {
    connection.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut request = BufReader::new(&mut connection);
    let mut length = 0;
    let mut line = String::new();
    while request.read_line(&mut line)? > 0 && line != "\r\n" {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse()?;
        }
        line.clear();
    }
    let mut body = vec![0; length];
    request.read_exact(&mut body)?;
    let body: Value = serde_json::from_slice(&body)?;
    let messages = body["messages"].as_array().ok_or("missing messages")?;
    let last = messages.last().ok_or("empty request")?;
    let text = last["content"].to_string();
    let commands: &[&str] = match last["role"].as_str() {
        Some("user") if text.contains("finish both") => {
            &["sleep 0.3; echo ok", "sleep 0.3; echo bad; exit 3"]
        }
        Some("user") if text.contains("hold on") => &["touch held; sleep 60", "echo never"],
        Some("user") if text.contains("wait for go") => &[WAIT_FOR_GO],
        _ => &[],
    };
    let calls: Vec<Value> = commands
        .iter()
        .enumerate()
        .map(|(i, command)| {
            json!({
                "index": i, "id": format!("call_{}_{i}", messages.len()), "type": "function",
                "function": {
                    "name": "shell",
                    "arguments": json!({ "command": command, "description": "step" }).to_string(),
                }
            })
        })
        .collect();
    let (delta, finish) = if calls.is_empty() {
        (json!({ "content": "all done" }), "stop")
    } else {
        (json!({ "tool_calls": calls }), "tool_calls")
    };
    write!(
        connection,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
    )?;
    for chunk in [
        json!({ "choices": [{ "index": 0, "delta": delta }] }),
        json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": finish }] }),
        json!({ "choices": [], "usage": { "prompt_tokens": 10, "completion_tokens": 12 } }),
    ] {
        write!(connection, "data: {chunk}\n\n")?;
    }
    connection.write_all(b"data: [DONE]\n\n")?;
    Ok(())
}

fn start(root: &Path) -> R<(Kernel, Local)> {
    let data = root.join("data");
    std::fs::create_dir(root.join("home"))?;
    let mut cfg = Config::new(
        vec![Provider {
            name: "local".into(),
            wire: Wire::OpenaiChat,
            base_url: format!("http://{}", provider()?),
            auth: Auth::None,
            headers: Vec::new(),
            models: vec![Model {
                id: "reload-replay".into(),
                context: Some(1_000_000),
                ..Model::default()
            }],
            reasoning: Reasoning::default(),
        }],
        data.join("cred"),
    );
    cfg.model = Some("local/reload-replay".into());
    cfg.skill_load = |work| plasma_kernel::skills::scan(&work.join("home"), work);
    let opts = Opts {
        dir: root.display().to_string(),
        model: cfg.model.clone(),
        config: None,
    };
    let kernel = Kernel::open(&data, cfg)?;
    let local = Local::new(kernel.clone(), opts);
    Ok((kernel, local))
}

struct Live {
    state: AppState,
    session: String,
    client: Arc<Client>,
    events: EventClient,
    tx: UnboundedSender<Msg>,
    rx: UnboundedReceiver<Msg>,
}

impl Live {
    async fn open(local: &Local) -> R<Self> {
        let client = Arc::new(local.client());
        let session = client
            .create_session(&SessionCreateRequest::default())
            .await?
            .id;
        let mut events = local.events();
        events.subscribe().await?;
        let (tx, rx) = unbounded_channel();
        Ok(Self {
            state: loaded(&client, &session).await?,
            session,
            client,
            events,
            tx,
            rx,
        })
    }

    fn send(&mut self, msg: Msg) {
        for effect in update(&mut self.state, msg) {
            let (client, tx) = (Arc::clone(&self.client), self.tx.clone());
            tokio::spawn(async move {
                let _ = tx.send(wiring::execute(&client, None, effect).await);
            });
        }
    }

    fn submit(&mut self, mode: Mode, text: &str) {
        self.state.composer.editor_mut().set_mode(mode);
        self.state.composer.set_draft(text);
        self.send(Msg::SubmitPrompt);
    }

    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) -> R {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            let msg = timeout_at(deadline, async {
                tokio::select! {
                    Some(msg) = self.rx.recv() => Ok(msg),
                    event = self.events.next() => event.map(|event| Msg::Event(Box::new(event))),
                }
            })
            .await
            .map_err(|_| format!("timed out: {what}: {:#?}", self.blocks()))??;
            self.send(msg);
        }
        Ok(())
    }

    async fn idle(&mut self, calls: usize) -> R {
        self.until("the turn ends", |live| {
            live.calls().len() == calls
                && live.calls().iter().all(|call| call.completed.is_some())
                && !live.state.sessions.is_running(&live.session)
        })
        .await
    }

    fn blocks(&self) -> Vec<(BlockId, BlockKind)> {
        blocks(&self.state, &self.session)
    }

    fn calls(&self) -> Vec<ToolCall> {
        calls(&self.state, &self.session)
    }

    fn pending(&self) -> Vec<(String, String)> {
        self.state
            .pending_prompts()
            .into_iter()
            .map(|row| (row.text, row.label))
            .collect()
    }

    async fn assert_reloads_the_same(&self) -> R {
        let fresh = loaded(&self.client, &self.session).await?;
        assert_eq!(self.blocks(), blocks(&fresh, &self.session));
        Ok(())
    }
}

async fn loaded(client: &Client, session: &str) -> R<AppState> {
    let mut state = AppState::default();
    let ready = json!({ "id": "evt_ready", "type": "kernel.ready", "created": 0.0, "data": {} });
    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(ready)?)),
    );
    let select = Msg::SelectSession {
        session_id: session.to_owned(),
    };
    for effect in update(&mut state, select) {
        if matches!(effect, Effect::FetchMessages { .. }) {
            let msg = wiring::execute(client, None, effect).await;
            update(&mut state, msg);
        }
    }
    Ok(state)
}

fn blocks(state: &AppState, session: &str) -> Vec<(BlockId, BlockKind)> {
    state
        .transcript
        .blocks(session, true)
        .iter()
        .map(|block| (block.id.clone(), block.kind.clone()))
        .collect()
}

fn calls(state: &AppState, session: &str) -> Vec<ToolCall> {
    blocks(state, session)
        .into_iter()
        .filter_map(|(_, kind)| match kind {
            BlockKind::ToolRun(run) => Some(run.calls),
            _ => None,
        })
        .flatten()
        .collect()
}

fn spent(call: &ToolCall) -> Option<f64> {
    Some(call.completed? - call.started?)
}

#[tokio::test]
async fn tool_times_are_the_same_live_and_reloaded() -> R {
    let root = tempfile::tempdir()?;
    let (kernel, local) = start(root.path())?;
    let mut live = Live::open(&local).await?;

    live.submit(Mode::Prompt, "finish both");
    live.idle(2).await?;
    let done = live.calls();
    assert_eq!(done[0].status, ToolStatus::Completed);
    assert_eq!(done[1].status, ToolStatus::Error);
    assert!(
        done.iter()
            .all(|call| spent(call).is_some_and(|ms| ms >= 250.0)),
        "{done:?}"
    );
    live.assert_reloads_the_same().await?;

    live.submit(Mode::Prompt, "hold on");
    let held = root.path().join("held");
    live.until("both calls are open", |live| live.calls().len() == 4)
        .await?;
    while !held.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let started = |state: &AppState, session: &str| -> Vec<_> {
        calls(state, session)[2..]
            .iter()
            .map(|call| (call.status, call.started, call.completed))
            .collect()
    };
    let open = loaded(&live.client, &live.session).await?;
    let open = started(&open, &live.session);
    live.until("the running call starts", |live| {
        started(&live.state, &live.session) == open
    })
    .await?;
    assert!(
        open.iter()
            .all(|(status, _, end)| *status == ToolStatus::Running && end.is_none()),
        "{open:?}"
    );

    live.send(Msg::Interrupt);
    live.idle(4).await?;
    let stopped = live.calls();
    assert!(
        stopped[2..]
            .iter()
            .all(|call| call.status == ToolStatus::Error)
    );
    assert!(spent(&stopped[2]).is_some_and(|ms| ms > 0.0), "{stopped:?}");
    assert_eq!(spent(&stopped[3]), Some(0.0), "{stopped:?}");
    live.assert_reloads_the_same().await?;
    kernel.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_shell_command_shows_once_live_and_reloaded() -> R {
    let root = tempfile::tempdir()?;
    let (kernel, local) = start(root.path())?;
    let mut live = Live::open(&local).await?;

    live.submit(Mode::Shell, "sleep 0.3; echo idle");
    assert!(live.pending().is_empty());
    assert!(live.blocks().is_empty());
    live.idle(1).await?;
    assert_eq!(live.blocks().len(), 1);
    assert!(spent(&live.calls()[0]).is_some_and(|ms| ms >= 250.0));
    live.assert_reloads_the_same().await?;

    live.submit(Mode::Prompt, "wait for go");
    live.until("the turn runs its tool", |live| live.calls().len() == 2)
        .await?;
    live.submit(Mode::Shell, "echo busy");
    assert_eq!(
        live.pending(),
        [("$ echo busy".to_string(), "queued next turn".to_string())]
    );
    std::fs::write(root.path().join("go"), "")?;
    live.until("the queued command starts", |live| {
        live.calls()
            .get(2)
            .is_some_and(|call| call.status != ToolStatus::Streaming)
    })
    .await?;
    assert!(live.pending().is_empty());
    live.idle(3).await?;
    live.assert_reloads_the_same().await?;
    kernel.shutdown().await;
    Ok(())
}
