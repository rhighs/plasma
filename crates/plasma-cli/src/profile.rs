//! Profile a temporary store, server and replay provider, without loading CLI settings.

use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use plasma_kernel::{Config, Kernel};
use plasma_protocol::{
    Client, Endpoint, EventClient, EventSource, MessageListQuery, Order, PromptRequest,
    SessionCreateRequest, SessionListQuery, SessionMessage,
};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use plasma_store::{NewEvent, Store, kind};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

type Result<T> = std::result::Result<T, &'static str>;

const HISTORIES: [(&str, u32); 3] = [("short", 32), ("long", 1025), ("huge", 5000)];
const PAGE_SIZE: u32 = 64;
const SWITCH_SIZE: u32 = 200;
const TEXT: &str = "Synthetic history for a local profile. ";
pub(crate) const USAGE: &str = "plasma profile [--samples <1-30>] [--json]";
const MODEL: &str = "replay/replay";
const WAIT: Duration = Duration::from_secs(5);

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    plasma_version: &'static str,
    fixture: &'static str,
    page_size: u32,
    samples: Vec<Sample>,
}

#[derive(Serialize)]
struct Sample {
    store_open_us: u128,
    kernel_open_us: u128,
    server_ready_us: u128,
    session_list_us: u128,
    histories: Vec<History>,
    turn_first_event_us: u128,
    turn_first_text_us: u128,
}

#[derive(Serialize)]
struct History {
    name: &'static str,
    messages: u32,
    first_page_us: u128,
    switch_page_us: u128,
    page_walk_us: u128,
    pages: u32,
}

pub(crate) fn run(rt: Runtime, args: &[String]) -> std::result::Result<(), String> {
    let (count, as_json) = parse(args)?;
    let tmp = tempfile::Builder::new()
        .prefix("plasma-profile-")
        .tempdir()
        .map_err(|_| "profile: could not create a temporary directory")?;
    let samples = rt.block_on(async {
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            samples.push(sample(&tmp.path().join(i.to_string())).await?);
        }
        Ok::<_, &'static str>(samples)
    });
    // The server spawns connection and skill tasks. Drop the runtime before
    // deleting the databases so even those tasks have released their handles.
    drop(rt);
    let cleanup = tmp.close();
    let samples = samples?;
    cleanup.map_err(|_| "profile: could not remove the temporary directory")?;
    let report = Report {
        schema_version: 1,
        plasma_version: crate::VERSION,
        fixture: "local-history-v3",
        page_size: PAGE_SIZE,
        samples,
    };
    let mut out = io::stdout().lock();
    if as_json {
        serde_json::to_writer_pretty(&mut out, &report)
            .and_then(|()| out.write_all(b"\n").map_err(serde_json::Error::io))
    } else {
        out.write_all(table(&report).as_bytes())
            .map_err(serde_json::Error::io)
    }
    .map_err(|_| "profile: could not write the report".into())
}

fn table(report: &Report) -> String {
    let paint = crate::paint::Paint::stdout();
    let mut rows: Vec<(String, Vec<u128>)> = Vec::new();
    let mut row = |name: String, pick: &dyn Fn(&Sample) -> u128| {
        rows.push((name, report.samples.iter().map(pick).collect()));
    };
    row("store open".into(), &|s| s.store_open_us);
    row("kernel open".into(), &|s| s.kernel_open_us);
    row("server ready".into(), &|s| s.server_ready_us);
    row(format!("session list ({})", HISTORIES.len()), &|s| {
        s.session_list_us
    });
    for (i, (name, messages)) in HISTORIES.into_iter().enumerate() {
        let first = messages.min(PAGE_SIZE);
        row(format!("{name} first page ({first} of {messages})"), &|s| {
            s.histories[i].first_page_us
        });
        let switch = messages.min(SWITCH_SIZE);
        row(
            format!("{name} switch page ({switch} of {messages})"),
            &|s| s.histories[i].switch_page_us,
        );
        let pages = messages.div_ceil(PAGE_SIZE);
        let unit = if pages == 1 { "page" } else { "pages" };
        row(format!("{name} full load ({pages} {unit})"), &|s| {
            s.histories[i].page_walk_us
        });
    }
    row("turn first event".into(), &|s| s.turn_first_event_us);
    row("turn first text".into(), &|s| s.turn_first_text_us);
    let mut out = format!(
        "{} {}  samples: {}, temporary store, synthetic history, replay provider\n{}\n",
        paint.bold("plasma profile"),
        report.plasma_version,
        report.samples.len(),
        paint.dim(&format!(
            "{:<34}{:>10}{:>10}{:>10}",
            "ms", "median", "min", "max"
        )),
    );
    for (name, mut us) in rows {
        us.sort_unstable();
        let ms = |us: u128| format!("{}.{:02}", us / 1000, us % 1000 / 10);
        out.push_str(&format!(
            "{}{:>10}{:>10}{:>10}\n",
            paint.bold(&format!("{name:<34}")),
            ms(us[us.len() / 2]),
            ms(us[0]),
            ms(us[us.len() - 1]),
        ));
    }
    out
}

fn parse(mut args: &[String]) -> Result<(usize, bool)> {
    let mut count = 3;
    let mut as_json = false;
    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match arg.as_str() {
            "--json" => as_json = true,
            "--samples" => {
                let Some((value, rest)) = args.split_first() else {
                    return Err("profile: --samples needs an integer from 1 to 30");
                };
                args = rest;
                count = value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=30).contains(n))
                    .ok_or("profile: --samples needs an integer from 1 to 30")?;
            }
            _ => return Err(USAGE),
        }
    }
    Ok((count, as_json))
}

async fn sample(dir: &Path) -> Result<Sample> {
    std::fs::create_dir(dir).map_err(|_| "profile: could not create a sample directory")?;
    seed(dir)?;
    let start = Instant::now();
    let store = Store::open(dir).map_err(|_| "profile: could not reopen the temporary store")?;
    let store_open = start.elapsed();
    drop(store);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| "profile: could not bind the replay provider")?;
    let provider = Provider {
        name: "replay".into(),
        wire: Wire::OpenaiChat,
        base_url: format!(
            "http://{}/v1",
            listener
                .local_addr()
                .map_err(|_| "profile: could not read the replay provider address")?
        ),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "replay".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let replay_task = tokio::spawn(replay(listener));
    let mut config = Config::new(vec![provider], dir.join("credentials"));
    config.model = Some(MODEL.into());
    config.skills.enabled = false;
    let start = Instant::now();
    let kernel = Kernel::open(dir, config).map_err(|_| "profile: kernel open failed")?;
    let open = start.elapsed();
    let result = serve(&kernel, dir, open).await;
    kernel.shutdown().await;
    replay_task.abort();
    result.map(|sample| Sample {
        store_open_us: store_open.as_micros(),
        ..sample
    })
}

/// Answers every chat completion with one short text reply.
async fn replay(listener: TcpListener) {
    let chunks = [
        json!({"choices":[{"index":0,"delta":{"content":"ok"}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
        json!({"choices":[],"usage":{"prompt_tokens":1,"completion_tokens":1}}),
    ];
    let mut reply =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
            .to_owned();
    for chunk in chunks {
        reply.push_str(&format!("data: {chunk}\n\n"));
    }
    reply.push_str("data: [DONE]\n\n");
    while let Ok((mut sock, _)) = listener.accept().await {
        if read_request(&mut sock).await.is_some() {
            let _ = sock.write_all(reply.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    }
}

async fn read_request(sock: &mut TcpStream) -> Option<()> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = sock.read(&mut tmp).await.ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&tmp[..n]);
        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let len = String::from_utf8_lossy(&buf[..end])
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .and_then(|v| v.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        if buf.len() >= end + 4 + len {
            return Some(());
        }
    }
}

async fn serve(kernel: &Kernel, dir: &Path, open: Duration) -> Result<Sample> {
    let password = crate::password().map_err(|_| "profile: could not generate a local password")?;
    let start = Instant::now();
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| "profile: could not bind the loopback listener")?;
    let addr = listener
        .local_addr()
        .map_err(|_| "profile: could not read the loopback address")?;
    let endpoint = Endpoint::parse(&format!("http://{addr}/"))
        .map_err(|_| "profile: invalid loopback endpoint")?
        .with_password(&password);
    let events = EventClient::new(EventSource::Endpoint(endpoint.clone()))
        .map_err(|_| "profile: could not create the event client")?;
    let client = Client::new(endpoint)
        .map_err(|_| "profile: could not create the API client")?
        .with_timeout(WAIT);
    let opts = plasma_server::Opts {
        dir: dir.to_string_lossy().into_owned(),
        password,
        version: crate::VERSION.into(),
        model: Some(MODEL.into()),
        config: None,
        providers: dir.join("cells"),
        oauth: Default::default(),
        clients: watch::channel(0).0,
    };
    let stop = CancellationToken::new();
    let server = tokio::spawn(plasma_server::serve(
        kernel.clone(),
        listener,
        opts,
        stop.clone(),
    ));
    let result = measure(&client, events, open, start).await;
    drop(client);
    stop.cancel();
    server
        .await
        .map_err(|_| "profile: isolated server task failed")?
        .map_err(|_| "profile: isolated server failed")?;
    result
}

async fn measure(
    client: &Client,
    events: EventClient,
    open: Duration,
    start: Instant,
) -> Result<Sample> {
    let info = client
        .server_info()
        .await
        .map_err(|_| "profile: isolated server did not answer the readiness request")?;
    let ready = start.elapsed();
    if info.pid != std::process::id() || info.version != crate::VERSION {
        return Err("profile: readiness response did not identify this process");
    }
    let start = Instant::now();
    let sessions = client
        .sessions(&SessionListQuery {
            order: Some(Order::Desc),
            tree: true,
            ..SessionListQuery::default()
        })
        .await
        .map_err(|_| "profile: session list request failed")?;
    let session_list = start.elapsed();
    if sessions.data.len() != HISTORIES.len() {
        return Err("profile: unexpected session list");
    }
    let mut histories = Vec::with_capacity(HISTORIES.len());
    for (name, messages) in HISTORIES {
        histories.push(page_walk(client, name, messages).await?);
    }
    let (first_event, first_text) = tokio::time::timeout(WAIT, turn(client, events))
        .await
        .map_err(|_| "profile: the replayed turn produced no text in time")??;
    Ok(Sample {
        store_open_us: 0,
        kernel_open_us: open.as_micros(),
        server_ready_us: ready.as_micros(),
        session_list_us: session_list.as_micros(),
        histories,
        turn_first_event_us: first_event.as_micros(),
        turn_first_text_us: first_text.as_micros(),
    })
}

async fn turn(client: &Client, mut events: EventClient) -> Result<(Duration, Duration)> {
    let session = client
        .create_session(&SessionCreateRequest {
            location: None,
            agent: None,
            model: None,
        })
        .await
        .map_err(|_| "profile: could not create the turn session")?
        .id;
    events
        .subscribe()
        .await
        .map_err(|_| "profile: could not subscribe to events")?;
    let request = PromptRequest {
        text: "hello".into(),
        files: Vec::new(),
        id: None,
        delivery: None,
    };
    let start = Instant::now();
    client
        .prompt(&session, &request)
        .await
        .map_err(|_| "profile: prompt request failed")?;
    let mut first_event = None;
    loop {
        let event = events
            .next()
            .await
            .map_err(|_| "profile: event stream failed")?;
        if event.event_type == "server.connected" {
            continue;
        }
        let elapsed = start.elapsed();
        let first_event = *first_event.get_or_insert(elapsed);
        if event.event_type == "session.text.delta" {
            return Ok((first_event, elapsed));
        }
    }
}

/// The newest page a session switch asks for (the TUI's message window).
async fn switch_page(client: &Client, name: &str, messages: u32) -> Result<Duration> {
    let query = MessageListQuery {
        limit: Some(SWITCH_SIZE),
        order: Some(Order::Desc),
        cursor: None,
    };
    let start = Instant::now();
    let page = client
        .messages(name, &query)
        .await
        .map_err(|_| "profile: switch page request failed")?;
    let elapsed = start.elapsed();
    if page.data.len() != messages.min(SWITCH_SIZE) as usize {
        return Err("profile: unexpected switch page size");
    }
    Ok(elapsed)
}

async fn page_walk(client: &Client, name: &'static str, messages: u32) -> Result<History> {
    let switch_page = switch_page(client, name, messages).await?;
    let mut query = MessageListQuery {
        limit: Some(PAGE_SIZE),
        order: Some(Order::Desc),
        cursor: None,
    };
    let mut first_page = Duration::ZERO;
    let mut total = Duration::ZERO;
    let mut remaining = messages;
    let pages = messages.div_ceil(PAGE_SIZE);
    for i in 0..pages {
        let start = Instant::now();
        let page = client
            .messages(name, &query)
            .await
            .map_err(|_| "profile: history page request failed")?;
        let elapsed = start.elapsed();
        if i == 0 {
            first_page = elapsed;
        }
        total += elapsed;
        if page.data.len() != remaining.min(PAGE_SIZE) as usize {
            return Err("profile: unexpected history page size");
        }
        for message in page.data {
            remaining -= 1;
            let id = match message {
                SessionMessage::User(message) => message.id,
                SessionMessage::Assistant(message) => message.id,
                _ => return Err("profile: unexpected history message type"),
            };
            if id != message_id(name, remaining) {
                return Err("profile: history page was out of order");
            }
        }
        query.cursor = page.cursor.next;
        if query.cursor.is_some() != (remaining > 0) {
            return Err("profile: unexpected history cursor");
        }
    }
    Ok(History {
        name,
        messages,
        first_page_us: first_page.as_micros(),
        switch_page_us: switch_page.as_micros(),
        page_walk_us: total.as_micros(),
        pages,
    })
}

fn message_id(name: &str, i: u32) -> String {
    format!("{name}-message-{i}")
}

fn seed(dir: &Path) -> Result<()> {
    let text = TEXT.repeat(16);
    let mut events = Vec::new();
    for (name, count) in HISTORIES {
        let event = |id: String, kind: &str, data: Value| NewEvent {
            id,
            aggregate_id: name.into(),
            kind: kind.into(),
            version: 1,
            data,
        };
        events.push(event(
            format!("{name}-session"),
            kind::SESSION_CREATED,
            json!({"title": name, "directory": dir, "status": "idle"}),
        ));
        for i in 0..count {
            let id = message_id(name, i);
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            events.push(event(
                id.clone(),
                kind::MESSAGE_CREATED,
                json!({"id": id, "role": role, "model": "fixture/fixture"}),
            ));
            events.push(event(
                format!("{id}-part"),
                kind::MESSAGE_PART_UPDATED,
                json!({"message_id": id, "id": "text", "kind": "text", "data": {"text": text}}),
            ));
        }
    }
    let mut store = Store::open(dir).map_err(|_| "profile: could not open the temporary store")?;
    store
        .append(events)
        .map_err(|_| "profile: could not seed the history")?;
    Ok(())
}
