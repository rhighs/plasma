use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::timeout;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn record(
    listener: TcpListener,
    session: Option<&'static str>,
    stalled: mpsc::UnboundedSender<TcpStream>,
    deletes: mpsc::UnboundedSender<Option<String>>,
) -> Result {
    loop {
        let (socket, _) = listener.accept().await?;
        let mut socket = BufReader::new(socket);
        let mut line = String::new();
        socket.read_line(&mut line).await?;
        let (method, rest) = line.trim_end().split_once(' ').ok_or("bad request line")?;
        assert_eq!(rest, "/mcp HTTP/1.1");
        let method = method.to_owned();
        let mut content_len = 0;
        let mut request_session = None;
        let mut accept = None;
        loop {
            line.clear();
            if socket.read_line(&mut line).await? == 0 {
                return Err("request ended before headers".into());
            }
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.split_once(':').ok_or("bad header")?;
            match name.to_ascii_lowercase().as_str() {
                "content-length" => content_len = value.trim().parse::<usize>()?,
                "mcp-session-id" => request_session = Some(value.trim().to_owned()),
                "accept" => accept = Some(value.trim().to_owned()),
                _ => {}
            }
        }
        let mut body = vec![0; content_len];
        socket.read_exact(&mut body).await?;
        let mut socket = socket.into_inner();

        let mut extra = "";
        let (status, body) = match method.as_str() {
            "GET" => {
                assert!(body.is_empty());
                assert_eq!(accept.as_deref(), Some("text/event-stream"));
                assert_eq!(request_session.as_deref(), session);
                // The test controls whether the open socket sends response headers.
                stalled.send(socket)?;
                continue;
            }
            "DELETE" => {
                deletes.send(request_session)?;
                ("500 Internal Server Error", String::new())
            }
            "POST" => {
                let request: Value = serde_json::from_slice(&body)?;
                let result = match request["method"].as_str() {
                    // A non-modern result selects the legacy initialize handshake.
                    Some("server/discover") => json!({}),
                    Some("initialize") => {
                        if session.is_some() {
                            extra = "mcp-session-id: sess-1\r\n";
                        }
                        json!({"protocolVersion": LEGACY[0], "capabilities": {}})
                    }
                    Some("notifications/initialized") => {
                        socket
                            .write_all(b"HTTP/1.1 202 Accepted\r\nconnection: close\r\ncontent-length: 0\r\n\r\n")
                            .await?;
                        continue;
                    }
                    Some("tools/list") => json!({"tools": []}),
                    other => return Err(format!("unexpected RPC: {other:?}").into()),
                };
                (
                    "200 OK",
                    json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string(),
                )
            }
            other => return Err(format!("unexpected HTTP method: {other}").into()),
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await?;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn disconnect_joins_http_reader_stalled_before_headers() -> Result {
    disconnect_with_stalled_http_reader(false).await
}

#[tokio::test(flavor = "current_thread")]
async fn disconnect_joins_http_reader_stalled_in_body() -> Result {
    disconnect_with_stalled_http_reader(true).await
}

async fn disconnect_with_stalled_http_reader(send_headers: bool) -> Result {
    let deadline = Duration::from_secs(5);
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder().no_proxy().http1_only().build()?;
    for session in [None, Some("sess-1")] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/mcp", listener.local_addr()?);
        let (stalled, mut gets) = mpsc::unbounded_channel();
        let (deletes, mut deleted) = mpsc::unbounded_channel();
        let mut recorder = JoinSet::new();
        recorder.spawn(record(listener, session, stalled, deletes));
        let servers = Servers::start(
            vec![ServerCfg {
                name: "web".into(),
                transport: Transport::Http {
                    url,
                    headers: Vec::new(),
                },
                tools: None,
                timeout: deadline,
            }],
            &client,
            std::env::temp_dir(),
        );

        for attempt in 0..3 {
            if attempt != 0 {
                assert!(servers.connect("web"));
            }
            let mut peer = timeout(deadline, gets.recv()).await?.ok_or("missing GET")?;
            servers.settled(deadline).await;
            assert_eq!(servers.status()[0].state, "ready");
            let (reader, body_pending) = {
                let entry = servers.entry("web").ok_or("missing entry")?;
                let link = entry.link.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(Wire::Http(http)) = link.as_ref().map(|link| &link.wire) else {
                    return Err("missing HTTP link".into());
                };
                let reader = http
                    .reader_abort_handle()
                    .ok_or("missing GET reader task")?;
                (
                    reader,
                    send_headers.then(|| http.watch_reader_body_pending()),
                )
            };

            if let Some(body_pending) = body_pending {
                // Advertise a body without sending its byte.
                timeout(
                    deadline,
                    peer.write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: 1\r\n\r\n",
                    ),
                )
                .await??;
                timeout(deadline, body_pending)
                    .await
                    .map_err(|_| "GET body poll never returned Pending")??;
            }

            assert!(
                !reader.is_finished(),
                "GET reader finished before disconnect"
            );
            let disconnected = timeout(deadline, servers.disconnect("web")).await?;
            // No yield, socket operation, or peer teardown before this observation.
            assert!(
                reader.is_finished(),
                "disconnect returned before GET reader completion: {session:?}, attempt {attempt}"
            );
            assert!(disconnected);
            drop(peer);

            if let Some(session) = session {
                assert_eq!(deleted.try_recv()?.as_deref(), Some(session));
            }
            assert!(matches!(
                deleted.try_recv(),
                Err(mpsc::error::TryRecvError::Empty)
            ));
        }
        recorder.abort_all();
        let result = recorder.join_next().await.ok_or("missing recorder task")?;
        assert!(result.is_err_and(|err| err.is_cancelled()));
    }
    Ok(())
}
