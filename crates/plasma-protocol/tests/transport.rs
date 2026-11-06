//! Transport behaviour against a real socket: Basic auth, typed status errors,
//! plaintext policy, the SSE handshake and reconnect.

use plasma_protocol::client::{Client, Endpoint, Registration};
use plasma_protocol::error::Error;
use plasma_protocol::sse::{ConnectionState, EventClient, EventSource};
use plasma_protocol::{LocationInfo, LocationQuery};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

type Test = Result<(), Box<dyn std::error::Error>>;

struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl Server {
    async fn start(responses: Vec<String>) -> Result<Self, Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let requests = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&requests);
        let connections = responses.len();
        let handle = tokio::spawn(async move {
            for index in 0..connections {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buffer = Vec::new();
                let mut chunk = [0_u8; 1024];
                loop {
                    let Ok(read) = stream.read(&mut chunk).await else {
                        break;
                    };
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                if let (Ok(text), Ok(mut requests)) = (String::from_utf8(buffer), record.lock()) {
                    requests.push(text);
                }
                let response = responses.get(index).map(String::as_str).unwrap_or_default();
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
            }
        });
        Ok(Self {
            url: format!("http://{address}"),
            requests,
            handle,
        })
    }

    async fn finish(self) {
        let _ = self.handle.await;
    }

    fn request(&self, index: usize) -> Result<String, Box<dyn std::error::Error>> {
        let requests = self.requests.lock().map_err(|error| error.to_string())?;
        requests
            .get(index)
            .cloned()
            .ok_or_else(|| "missing recorded request".into())
    }
}

fn json_response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn sse_response(frames: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{frames}"
    )
}

fn connected(id: &str) -> String {
    format!(
        "data: {{\"id\":\"{id}\",\"type\":\"server.connected\",\"created\":1.0,\"data\":{{}}}}\n\n"
    )
}

fn delta(id: &str, text: &str) -> String {
    format!(
        "data: {{\"id\":\"{id}\",\"type\":\"session.text.delta\",\"created\":1.0,\"data\":{{\"text\":\"{text}\"}}}}\n\n"
    )
}

const SERVER_INFO: &str =
    r#"{"version":"0.2.0","pid":1,"urls":["http://127.0.0.1:4096"],"paths":{"tmp":"/tmp"}}"#;

fn registration_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "plasma-protocol-{}-{name}.json",
        std::process::id()
    ))
}

fn write_registration(
    path: &PathBuf,
    url: &str,
    password: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let document = serde_json::json!({ "url": url, "pid": 1, "password": password });
    std::fs::write(path, serde_json::to_string(&document)?)?;
    Ok(())
}

enum Expected {
    Unauthorized,
    NotFound,
    Conflict,
    Retryable,
}

#[test]
fn the_authorization_header_is_basic_over_plasma() -> Test {
    let endpoint = Endpoint::parse("http://127.0.0.1:4096")?.with_password("secret");
    assert_eq!(
        endpoint.authorization().as_deref(),
        Some("Basic cGxhc21hOnNlY3JldA==")
    );
    assert!(format!("{endpoint:?}").contains("<redacted>"));
    assert!(!format!("{endpoint:?}").contains("secret"));
    Ok(())
}

#[tokio::test]
async fn a_request_sends_credentials_only_in_the_header() -> Test {
    let server = Server::start(vec![json_response("200 OK", SERVER_INFO)]).await?;
    let endpoint = Endpoint::parse(&server.url)?.with_password("secret");
    let info = Client::new(endpoint)?.server_info().await?;
    assert_eq!(info.version, "0.2.0");
    let request = server.request(0)?;
    server.finish().await;
    assert!(request.contains("Basic cGxhc21hOnNlY3JldA=="));
    assert!(
        !request
            .lines()
            .next()
            .unwrap_or_default()
            .contains("secret")
    );
    assert!(!request.contains("?"));
    Ok(())
}

#[tokio::test]
async fn status_codes_map_to_typed_errors() -> Test {
    let cases = [
        (
            "401 Unauthorized",
            Expected::Unauthorized,
            r#"{"_tag":"UnauthorizedError","message":"bad password"}"#,
        ),
        (
            "404 Not Found",
            Expected::NotFound,
            r#"{"_tag":"SessionNotFoundError","message":"gone","sessionID":"ses_1"}"#,
        ),
        (
            "409 Conflict",
            Expected::Conflict,
            r#"{"_tag":"ConflictError","message":"busy"}"#,
        ),
        (
            "500 Internal Server Error",
            Expected::Retryable,
            r#"{"_tag":"UnknownError","message":"boom"}"#,
        ),
    ];
    for (status, expected, body) in cases {
        let server = Server::start(vec![json_response(status, body)]).await?;
        let client = Client::new(Endpoint::parse(&server.url)?.with_password("secret"))?;
        let error = match client.server_info().await {
            Ok(_) => return Err(format!("{status} unexpectedly succeeded").into()),
            Err(error) => error,
        };
        let retryable = match expected {
            Expected::Unauthorized => {
                assert!(
                    matches!(&error, Error::Unauthorized(_)),
                    "unexpected {error}"
                );
                assert_eq!(error.message(), "bad password");
                false
            }
            Expected::NotFound => {
                assert!(matches!(&error, Error::NotFound(_)), "unexpected {error}");
                assert_eq!(error.message(), "gone");
                false
            }
            Expected::Conflict => {
                assert!(matches!(&error, Error::Conflict(_)), "unexpected {error}");
                false
            }
            Expected::Retryable => {
                assert!(matches!(&error, Error::Retryable(_)), "unexpected {error}");
                true
            }
        };
        assert_eq!(error.is_retryable(), retryable, "{status}");
        server.finish().await;
    }
    Ok(())
}

#[test]
fn plaintext_is_rejected_outside_loopback_without_an_opt_in() {
    assert!(Endpoint::parse("http://example.com").is_err());
    assert!(Endpoint::parse_with("http://example.com", true).is_ok());
    assert!(Endpoint::parse("http://127.0.0.1:4096").is_ok());
    assert!(Endpoint::parse("http://localhost:4096").is_ok());
    assert!(Endpoint::parse("http://[::1]:4096").is_ok());
    assert!(Endpoint::parse("https://example.com").is_ok());
    assert!(Endpoint::parse("ftp://example.com").is_err());

    let Some(error) = Endpoint::parse("http://example.com").err() else {
        return;
    };
    assert!(matches!(&error, Error::Endpoint(_)));
    assert!(!error.is_retryable());
}

#[tokio::test]
async fn the_event_stream_must_start_with_server_connected() -> Test {
    let server = Server::start(vec![sse_response(&delta("evt_1", "early"))]).await?;
    let source = EventSource::Endpoint(Endpoint::parse(&server.url)?);
    let mut events = EventClient::new(source)?.with_retry_delay(Duration::ZERO);
    let error = match events.subscribe().await {
        Ok(()) => return Err("a stream without server.connected was accepted".into()),
        Err(error) => error,
    };
    assert!(matches!(&error, Error::Malformed(_)), "unexpected {error}");
    assert_eq!(events.state(), ConnectionState::Disconnected);
    server.finish().await;
    Ok(())
}

#[tokio::test]
async fn subscribe_delivers_connected_then_events() -> Test {
    let frames = format!(
        ": heartbeat\n\n{}{}",
        connected("evt_1"),
        delta("evt_2", "hello")
    );
    let server = Server::start(vec![sse_response(&frames)]).await?;
    let source = EventSource::Endpoint(Endpoint::parse(&server.url)?.with_password("secret"));
    let mut events = EventClient::new(source)?.with_retry_delay(Duration::ZERO);
    assert_eq!(events.state(), ConnectionState::Disconnected);
    events.subscribe().await?;
    assert_eq!(events.state(), ConnectionState::Connected);
    let first = events.next().await?;
    assert_eq!(first.id, "evt_1");
    assert_eq!(first.event_type, "server.connected");
    let second = events.next().await?;
    assert_eq!(second.id, "evt_2");
    assert_eq!(second.data["text"], "hello");
    let closed = events.next().await;
    assert!(closed.is_err(), "the closed stream should fail");
    assert_eq!(events.state(), ConnectionState::Disconnected);
    let request = server.request(0)?;
    server.finish().await;
    assert!(
        request
            .to_ascii_lowercase()
            .contains("accept: text/event-stream")
    );
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: basic ")
    );
    Ok(())
}

#[tokio::test]
async fn reconnect_rereads_the_registration_file() -> Test {
    let first = Server::start(vec![sse_response(&format!(
        "{}{}",
        connected("evt_a"),
        delta("evt_a_2", "from a")
    ))])
    .await?;
    let second = Server::start(vec![sse_response(&format!(
        "{}{}",
        connected("evt_b"),
        delta("evt_b_2", "from b")
    ))])
    .await?;

    let path = registration_path("reconnect");
    write_registration(&path, &first.url, "password-a")?;

    let mut events = EventClient::from_registration(&path, false)?.with_retry_delay(Duration::ZERO);
    events.subscribe().await?;
    assert_eq!(events.next().await?.event_type, "server.connected");
    assert_eq!(events.next().await?.id, "evt_a_2");
    assert!(events.next().await.is_err());

    write_registration(&path, &second.url, "password-b")?;
    events.reconnect().await?;
    assert_eq!(events.state(), ConnectionState::Connected);
    assert_eq!(events.next().await?.id, "evt_b");
    assert_eq!(events.next().await?.id, "evt_b_2");
    let _ = std::fs::remove_file(&path);

    let first_request = first.request(0)?;
    let second_request = second.request(0)?;
    first.finish().await;
    second.finish().await;
    assert!(first_request.contains("Basic cGxhc21hOnBhc3N3b3JkLWE="));
    assert!(second_request.contains("Basic cGxhc21hOnBhc3N3b3JkLWI="));
    Ok(())
}

#[tokio::test]
async fn reconnect_without_a_registration_file_fails_retryably() -> Test {
    let path = registration_path("missing");
    let _ = std::fs::remove_file(&path);
    let mut events = EventClient::from_registration(&path, false)?.with_retry_delay(Duration::ZERO);
    let error = match events.subscribe().await {
        Ok(()) => return Err("a missing registration file connected".into()),
        Err(error) => error,
    };
    assert!(
        matches!(&error, Error::Registration(_)),
        "unexpected {error}"
    );
    assert_eq!(events.state(), ConnectionState::Disconnected);
    Ok(())
}

#[test]
fn registration_decodes_the_service_file() -> Test {
    let path = registration_path("decode");
    write_registration(&path, "http://127.0.0.1:4096", "secret")?;
    let registration = Registration::read(&path)?;
    assert_eq!(registration.url, "http://127.0.0.1:4096");
    assert_eq!(registration.password.as_deref(), Some("secret"));
    let endpoint = registration.endpoint(false)?;
    assert_eq!(endpoint.url().as_str(), "http://127.0.0.1:4096/");
    let _ = std::fs::remove_file(&path);
    Ok(())
}

#[tokio::test]
async fn the_location_query_is_encoded_exactly_on_the_wire() -> Test {
    let body = r#"{"directory":"/tmp/app","project":{"id":"prj_1","directory":"/tmp/app","canonical":"/tmp/app"}}"#;
    let server = Server::start(vec![json_response("200 OK", body)]).await?;
    let client = Client::new(Endpoint::parse(&server.url)?)?;
    let location: LocationInfo = client
        .location(Some(&LocationQuery::directory("/tmp/app")))
        .await?;
    assert_eq!(location.directory, "/tmp/app");
    let request = server.request(0)?;
    server.finish().await;
    assert_eq!(
        request.lines().next().unwrap_or_default(),
        "GET /api/location?location[directory]=%2Ftmp%2Fapp HTTP/1.1"
    );
    Ok(())
}

#[tokio::test]
async fn no_location_sends_no_query() -> Test {
    let server = Server::start(vec![json_response("200 OK", "[]")]).await?;
    let client = Client::new(Endpoint::parse(&server.url)?)?;
    assert!(client.config(None).await?.is_empty());
    let request = server.request(0)?;
    server.finish().await;
    assert_eq!(
        request.lines().next().unwrap_or_default(),
        "GET /api/config HTTP/1.1"
    );
    Ok(())
}

#[tokio::test]
async fn a_no_content_post_sends_no_body() -> Test {
    let server = Server::start(vec![
        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string(),
    ])
    .await?;
    let client = Client::new(Endpoint::parse(&server.url)?)?;
    client.reload_location().await?;
    let request = server.request(0)?;
    server.finish().await;
    assert_eq!(
        request.lines().next().unwrap_or_default(),
        "POST /api/location/reload HTTP/1.1"
    );
    let lower = request.to_ascii_lowercase();
    assert!(!lower.contains("content-type:"));
    assert!(!lower.contains("content-length: 2"));
    Ok(())
}

#[tokio::test]
async fn an_empty_body_still_maps_a_401() -> Test {
    let server = Server::start(vec![
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
    ])
    .await?;
    let client = Client::new(Endpoint::parse(&server.url)?)?;
    let error = match client.server_info().await {
        Ok(_) => return Err("expected an unauthorized error".into()),
        Err(error) => error,
    };
    assert!(
        matches!(&error, Error::Unauthorized(_)),
        "unexpected {error}"
    );
    assert_eq!(error.message(), "HTTP 401");
    server.finish().await;
    Ok(())
}

/// A server that answers one connection with `head` and then keeps the socket
/// open without writing, like a half-open connection.
async fn silent_server(
    head: String,
) -> Result<(String, JoinHandle<()>), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let handle = tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut chunk = [0_u8; 1024];
        let _ = stream.read(&mut chunk).await;
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.flush().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    Ok((format!("http://{address}"), handle))
}

#[tokio::test]
async fn an_undecodable_frame_is_skipped_without_dropping_the_stream() -> Test {
    let frames = format!(
        "{}data: {{not an event}}\n\n{}",
        connected("evt_1"),
        delta("evt_2", "after")
    );
    let server = Server::start(vec![sse_response(&frames)]).await?;
    let source = EventSource::Endpoint(Endpoint::parse(&server.url)?);
    let mut events = EventClient::new(source)?.with_retry_delay(Duration::ZERO);
    events.subscribe().await?;
    assert_eq!(events.next().await?.id, "evt_1");
    assert_eq!(events.next().await?.id, "evt_2");
    assert_eq!(events.malformed_frames(), 1);
    server.finish().await;
    Ok(())
}

#[tokio::test]
async fn a_silent_event_stream_fails_retryably() -> Test {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{}",
        connected("evt_1")
    );
    let (url, handle) = silent_server(head).await?;
    let source = EventSource::Endpoint(Endpoint::parse(&url)?);
    let mut events = EventClient::new(source)?
        .with_retry_delay(Duration::ZERO)
        .with_idle_timeout(Duration::from_millis(100));
    events.subscribe().await?;
    assert_eq!(events.next().await?.id, "evt_1");
    let error = match events.next().await {
        Ok(event) => return Err(format!("a silent stream yielded {event:?}").into()),
        Err(error) => error,
    };
    assert!(error.is_retryable(), "{error}");
    assert_eq!(events.state(), ConnectionState::Disconnected);
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn a_request_with_no_answer_times_out_retryably() -> Test {
    let (url, handle) = silent_server(String::new()).await?;
    let client = Client::new(Endpoint::parse(&url)?)?.with_timeout(Duration::from_millis(100));
    let error = match client.server_info().await {
        Ok(info) => return Err(format!("a silent server answered {info:?}").into()),
        Err(error) => error,
    };
    assert!(error.is_retryable(), "{error}");
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn a_request_follows_a_moved_registration() -> Test {
    let old = Server::start(vec![json_response(
        "401 Unauthorized",
        r#"{"message":"bad credential"}"#,
    )])
    .await?;
    let new = Server::start(vec![
        json_response("200 OK", SERVER_INFO),
        json_response("200 OK", SERVER_INFO),
    ])
    .await?;
    let path = registration_path("moved");
    write_registration(&path, &new.url, "password-b")?;
    let client = Client::new(Endpoint::parse(&old.url)?.with_password("password-a"))?
        .with_registration(&path, false);
    client.server_info().await?;
    client.server_info().await?;
    let _ = std::fs::remove_file(&path);
    assert_eq!(client.endpoint().url().as_str(), format!("{}/", new.url));
    let first = new.request(0)?;
    let second = new.request(1)?;
    old.finish().await;
    new.finish().await;
    assert!(first.contains("Basic cGxhc21hOnBhc3N3b3JkLWI="));
    assert!(second.contains("Basic cGxhc21hOnBhc3N3b3JkLWI="));
    Ok(())
}

#[tokio::test]
async fn a_shell_command_outlives_the_request_deadline() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let handle = tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut chunk = [0_u8; 4096];
        let _ = stream.read(&mut chunk).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = stream
            .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
            .await;
        let _ = stream.flush().await;
    });
    let client = Client::new(Endpoint::parse(&format!("http://{address}"))?)?
        .with_timeout(Duration::from_millis(100));
    client.shell("ses_1", "sleep 1").await?;
    handle.await?;
    Ok(())
}
