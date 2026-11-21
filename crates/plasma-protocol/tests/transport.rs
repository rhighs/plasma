//! Transport behaviour against a real socket: Basic auth, typed status errors,
//! plaintext policy, the SSE handshake and reconnect.

use plasma_protocol::client::{Client, Endpoint};
use plasma_protocol::error::Error;
use plasma_protocol::sse::{EventClient, EventSource};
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
        let handle = tokio::spawn(async move {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buffer = Vec::new();
                let mut chunk = [0_u8; 1024];
                while let Ok(read) = stream.read(&mut chunk).await {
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
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        Ok(Self {
            url: format!("http://{address}"),
            requests,
            handle,
        })
    }

    async fn finish(self) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let _ = self.handle.await;
        let requests = self.requests.lock().map_err(|error| error.to_string())?;
        Ok(requests.clone())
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

fn write_registration(name: &str, url: &str, password: &str) -> std::io::Result<PathBuf> {
    let path = std::env::temp_dir().join(format!(
        "plasma-protocol-{}-{name}.toml",
        std::process::id()
    ));
    std::fs::write(
        &path,
        format!("url = {url:?}\npid = 1\npassword = {password:?}\n"),
    )?;
    Ok(path)
}

#[tokio::test]
async fn a_request_sends_credentials_only_in_the_header() -> Test {
    let endpoint = Endpoint::parse("http://127.0.0.1:4096")?.with_password("secret");
    assert!(!format!("{endpoint:?}").contains("secret"));
    let server = Server::start(vec![json_response("200 OK", SERVER_INFO)]).await?;
    let endpoint = Endpoint::parse(&server.url)?.with_password("secret");
    let info = Client::new(endpoint)?.server_info().await?;
    assert_eq!(info.version, "0.2.0");
    let request = server.finish().await?.remove(0);
    assert!(request.contains("Basic cGxhc21hOnNlY3JldA=="));
    assert!(
        !request
            .lines()
            .next()
            .unwrap_or_default()
            .contains("secret")
    );
    Ok(())
}

#[tokio::test]
async fn status_codes_map_to_typed_errors() -> Test {
    for (status, body, message) in [
        (
            "401 Unauthorized",
            r#"{"_tag":"UnauthorizedError","message":"bad password"}"#,
            "bad password",
        ),
        ("401 Unauthorized", "", "HTTP 401"),
        (
            "404 Not Found",
            r#"{"_tag":"SessionNotFoundError","message":"gone","sessionID":"ses_1"}"#,
            "gone",
        ),
        (
            "409 Conflict",
            r#"{"_tag":"ConflictError","message":"busy"}"#,
            "busy",
        ),
        (
            "500 Internal Server Error",
            r#"{"_tag":"UnknownError","message":"boom"}"#,
            "boom",
        ),
    ] {
        let server = Server::start(vec![json_response(status, body)]).await?;
        let client = Client::new(Endpoint::parse(&server.url)?)?;
        let Err(error) = client.server_info().await else {
            return Err(format!("{status} unexpectedly succeeded").into());
        };
        let kind_ok = match &status[..3] {
            "401" => matches!(&error, Error::Unauthorized(_)),
            "404" => matches!(&error, Error::NotFound(_)),
            "409" => matches!(&error, Error::Conflict(_)),
            _ => matches!(&error, Error::Retryable(_)),
        };
        assert!(kind_ok, "{status}: unexpected {error}");
        assert_eq!(error.message(), message);
        assert_eq!(error.is_retryable(), status.starts_with('5'), "{status}");
        server.finish().await?;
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
}

#[tokio::test]
async fn the_event_stream_must_start_with_server_connected() -> Test {
    let server = Server::start(vec![sse_response(&delta("evt_1", "early"))]).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&server.url)?))?;
    let Err(error) = events.subscribe().await else {
        return Err("a stream without server.connected was accepted".into());
    };
    assert!(matches!(&error, Error::Malformed(_)), "unexpected {error}");
    Ok(())
}

#[tokio::test]
async fn subscribe_skips_heartbeats_and_resets_on_undecodable_frames() -> Test {
    let frames = format!(
        ": heartbeat\n\n{}data: {{not an event}}\n\n{}",
        connected("evt_1"),
        delta("evt_2", "hello")
    );
    let server = Server::start(vec![sse_response(&frames)]).await?;
    let source = EventSource::Endpoint(Endpoint::parse(&server.url)?.with_password("secret"));
    let mut events = EventClient::new(source)?;
    events.subscribe().await?;
    assert_eq!(events.next().await?.event_type, "server.connected");
    let reset = events.next().await?;
    assert_eq!(
        reset.event_type, "stream.reset",
        "a dropped frame is a loss"
    );
    let second = events.next().await?;
    assert_eq!(second.id, "evt_2");
    assert_eq!(second.data["text"], "hello");
    assert_eq!(events.malformed_frames(), 1);
    assert!(events.live_frame_drops().malformed);
    assert!(!events.live_frame_drops().oversized);
    assert!(
        events.next().await.is_err(),
        "the closed stream should fail"
    );
    let request = server.finish().await?.remove(0).to_ascii_lowercase();
    assert!(request.contains("accept: text/event-stream"));
    assert!(request.contains("authorization: basic "));
    Ok(())
}

#[tokio::test]
async fn adjacent_bad_frames_share_one_reset_and_leading_ones_none() -> Test {
    let frames = format!(
        "data: junk\n\n{}data: junk\n\ndata: junk\n\n{}",
        connected("evt_1"),
        delta("evt_2", "hello")
    );
    let server = Server::start(vec![sse_response(&frames)]).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&server.url)?))?;
    events.subscribe().await?;
    assert_eq!(events.next().await?.event_type, "server.connected");
    assert_eq!(events.next().await?.event_type, "stream.reset");
    assert_eq!(events.next().await?.id, "evt_2");
    assert_eq!(events.malformed_frames(), 3);
    Ok(())
}

#[tokio::test]
async fn malformed_frames_before_handshake_do_not_set_live_loss_flags() -> Test {
    let frames = format!(
        "data: junk\n\n{}{}",
        connected("evt_1"),
        delta("evt_2", "hello")
    );
    let server = Server::start(vec![sse_response(&frames)]).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&server.url)?))?;
    events.subscribe().await?;
    assert_eq!(events.next().await?.event_type, "server.connected");
    assert_eq!(events.next().await?.id, "evt_2");
    assert_eq!(events.malformed_frames(), 1);
    assert!(!events.live_frame_drops().malformed);
    assert!(!events.live_frame_drops().oversized);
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

    let path = write_registration("reconnect", &first.url, "password-a")?;
    let mut events = EventClient::from_registration(&path, false)?;
    events.subscribe().await?;
    assert_eq!(events.next().await?.event_type, "server.connected");
    assert_eq!(events.next().await?.id, "evt_a_2");
    assert!(events.next().await.is_err());

    write_registration("reconnect", &second.url, "password-b")?;
    events.subscribe().await?;
    assert_eq!(events.next().await?.id, "evt_b");
    assert_eq!(events.next().await?.id, "evt_b_2");
    let _ = std::fs::remove_file(&path);

    assert!(first.finish().await?[0].contains("Basic cGxhc21hOnBhc3N3b3JkLWE="));
    assert!(second.finish().await?[0].contains("Basic cGxhc21hOnBhc3N3b3JkLWI="));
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
    assert_eq!(
        server.finish().await?[0].lines().next().unwrap_or_default(),
        "GET /api/location?location[directory]=%2Ftmp%2Fapp HTTP/1.1"
    );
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
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    Ok((format!("http://{address}"), handle))
}

#[tokio::test]
async fn silent_streams_and_requests_fail_retryably() -> Test {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{}",
        connected("evt_1")
    );
    let (url, handle) = silent_server(head).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&url)?))?
        .with_idle_timeout(Duration::from_millis(100));
    events.subscribe().await?;
    assert_eq!(events.next().await?.id, "evt_1");
    let Err(error) = events.next().await else {
        return Err("a silent stream yielded an event".into());
    };
    assert!(error.is_retryable(), "{error}");
    handle.abort();

    let (url, handle) = silent_server(String::new()).await?;
    let client = Client::new(Endpoint::parse(&url)?)?.with_timeout(Duration::from_millis(100));
    let Err(error) = client.server_info().await else {
        return Err("a silent server answered".into());
    };
    assert!(error.is_retryable(), "{error}");
    handle.abort();
    Ok(())
}

#[tokio::test]
async fn an_event_stream_that_never_answers_fails_retryably() -> Test {
    let (url, handle) = silent_server(String::new()).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&url)?))?
        .with_idle_timeout(Duration::from_millis(100));
    let res = tokio::time::timeout(Duration::from_secs(5), events.subscribe())
        .await
        .map_err(|_| "subscribe waited past the idle timeout for response headers")?;
    let Err(error) = res else {
        return Err("a silent server opened a stream".into());
    };
    assert!(error.is_retryable(), "{error}");
    handle.abort();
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
    });
    let client = Client::new(Endpoint::parse(&format!("http://{address}"))?)?
        .with_timeout(Duration::from_millis(100));
    client.shell("ses_1", "sleep 1").await?;
    handle.await?;
    Ok(())
}

#[tokio::test]
async fn stream_failures_get_a_label_without_body_text() -> Test {
    let secret = "Authorization: Basic c3ludGhldGljOnNlY3JldA==";
    for (status, want) in [
        ("401 Unauthorized", "http_401"),
        ("403 Forbidden", "http_403"),
        ("503 Service Unavailable", "http_5xx"),
    ] {
        let body = format!(r#"{{"message":"{secret}"}}"#);
        let server = Server::start(vec![json_response(status, &body)]).await?;
        let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&server.url)?))?;
        let Err(error) = events.subscribe().await else {
            return Err(format!("{status} subscribed").into());
        };
        let cause = plasma_protocol::sse::cause(&error);
        assert_eq!(cause, want);
        assert!(!cause.contains("Basic"));
    }

    let server = Server::start(vec![sse_response(&connected("evt_1"))]).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&server.url)?))?;
    events.subscribe().await?;
    assert_eq!(events.next().await?.id, "evt_1");
    let Err(error) = events.next().await else {
        return Err("a closed stream yielded an event".into());
    };
    assert_eq!(plasma_protocol::sse::cause(&error), "eof");

    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{}",
        connected("evt_1")
    );
    let (url, handle) = silent_server(head).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&url)?))?
        .with_idle_timeout(Duration::from_millis(100));
    events.subscribe().await?;
    events.next().await?;
    let Err(error) = events.next().await else {
        return Err("a silent stream yielded an event".into());
    };
    assert_eq!(plasma_protocol::sse::cause(&error), "timeout");
    handle.abort();

    let server = Server::start(vec![sse_response(&delta("evt_1", "early"))]).await?;
    let mut events = EventClient::new(EventSource::Endpoint(Endpoint::parse(&server.url)?))?;
    let Err(error) = events.subscribe().await else {
        return Err("a stream without server.connected was accepted".into());
    };
    assert_eq!(plasma_protocol::sse::cause(&error), "malformed");
    Ok(())
}
