use plasma_agent::{Call, Event, Model, Stop, ToolOutput, Tools, run};
use plasma_provider::{
    Auth, Finish, Key, Message, ModelRequest, Part, Provider, Reasoning, Role, Wire,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;

const OK: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

/// Replays one Anthropic SSE body per connection, in order, and returns the
/// request bodies it read.
async fn replay(
    bodies: Vec<String>,
) -> std::io::Result<(
    String,
    tokio::task::JoinHandle<std::io::Result<Vec<String>>>,
)> {
    replay_heads(bodies.into_iter().map(|b| (OK, b)).collect()).await
}

/// Like `replay`, with the response head of each connection chosen.
async fn replay_heads(
    replies: Vec<(&'static str, String)>,
) -> std::io::Result<(
    String,
    tokio::task::JoinHandle<std::io::Result<Vec<String>>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let task = tokio::spawn(async move {
        let mut seen = Vec::new();
        for (head, body) in replies {
            let (mut sock, _) = listener.accept().await?;
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                let n = sock.read(&mut tmp).await?;
                buf.extend_from_slice(&tmp[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                let Some(end) = text.find("\r\n\r\n") else {
                    if n == 0 {
                        break;
                    }
                    continue;
                };
                let len = text[..end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if buf.len() >= end + 4 + len || n == 0 {
                    seen.push(text[end + 4..].to_string());
                    break;
                }
            }
            sock.write_all(head.as_bytes()).await?;
            sock.write_all(body.as_bytes()).await?;
            sock.shutdown().await?;
        }
        Ok(seen)
    });
    Ok((url, task))
}

fn sse(events: &[&str]) -> String {
    events
        .iter()
        .map(|e| format!("event: x\ndata: {e}\n\n"))
        .collect()
}

fn model(url: String, key: &str) -> Result<Model, plasma_provider::Error> {
    Model::new(
        Provider {
            name: "test".into(),
            wire: Wire::Anthropic,
            base_url: url,
            auth: Auth::Key {
                env: "PLASMA_TEST_UNSET_KEY".into(),
                header: None,
            },
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: Reasoning::default(),
        },
        Some(Key::new(key)),
    )
}

fn request(text: &str) -> ModelRequest {
    ModelRequest {
        model: "m".into(),
        system: None,
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Text(text.into())],
        }],
        tools: Vec::new(),
        max_tokens: None,
        effort: None,
        budget: None,
        clear: None,
        fast: false,
    }
}

struct Echo(Vec<Call>);

impl Tools for Echo {
    async fn call(&mut self, call: &Call) -> ToolOutput {
        self.0.push(call.clone());
        ToolOutput {
            output: format!("read {}", call.input()["path"].as_str().unwrap_or("?")),
            is_error: false,
        }
    }
}

#[tokio::test]
async fn runs_tools_until_the_model_stops() -> Test {
    let tool_step = sse(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":3}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call_1","name":"read"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"\"a.txt\"}"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}"#,
        r#"{"type":"message_stop"}"#,
    ]);
    let text_step = sse(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":9}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"done"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        r#"{"type":"message_stop"}"#,
    ]);
    let (url, server) = replay(vec![tool_step, text_step]).await?;
    let model = model(url, "k")?;
    let mut req = request("read a.txt");
    let mut tools = Echo(Vec::new());
    let mut steps = 0;
    let stop = run(
        &model,
        &mut req,
        &mut tools,
        5,
        &CancellationToken::new(),
        |e| {
            if matches!(e, Event::Step(_)) {
                steps += 1;
            }
        },
    )
    .await;
    assert!(matches!(stop, Stop::Done(Finish::Stop)), "{stop:?}");
    assert_eq!(steps, 2);
    assert_eq!(tools.0.len(), 1);
    assert_eq!(tools.0[0].id, "call_1");
    assert_eq!(req.messages.len(), 4);
    assert_eq!(
        req.messages[2].parts,
        vec![Part::ToolResult {
            id: "call_1".into(),
            output: "read a.txt".into(),
            is_error: false,
        }]
    );
    assert_eq!(req.messages[3].parts, vec![Part::Text("done".into())]);
    let seen = server.await??;
    assert!(seen[1].contains("read a.txt"), "{}", seen[1]);
    Ok(())
}

fn text_step() -> String {
    sse(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":1}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        r#"{"type":"message_stop"}"#,
    ])
}

#[tokio::test]
async fn a_gateway_timeout_is_retried_until_the_step_succeeds() -> Test {
    for head in [
        "HTTP/1.1 504 Gateway Timeout\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        "HTTP/1.1 408 Request Timeout\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        "HTTP/1.1 522 Origin\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
    ] {
        let (url, server) = replay_heads(vec![(head, String::new()), (OK, text_step())]).await?;
        let mut retries = 0;
        let stop = run(
            &model(url, "k")?,
            &mut request("hi"),
            &mut Echo(Vec::new()),
            1,
            &CancellationToken::new(),
            |e| {
                if matches!(e, Event::Retrying { .. }) {
                    retries += 1;
                }
            },
        )
        .await;
        assert!(matches!(stop, Stop::Done(Finish::Stop)), "{head}: {stop:?}");
        assert_eq!(retries, 1, "{head}");
        assert_eq!(server.await??.len(), 2, "{head}");
    }
    Ok(())
}

#[tokio::test]
async fn an_unbuildable_request_fails_on_the_first_attempt() -> Test {
    let (url, server) = replay(vec![text_step()]).await?;
    let mut retries = 0;
    let stop = run(
        &model(url, "bad\nkey")?,
        &mut request("hi"),
        &mut Echo(Vec::new()),
        1,
        &CancellationToken::new(),
        |e| {
            if matches!(e, Event::Retrying { .. }) {
                retries += 1;
            }
        },
    )
    .await;
    server.abort();
    assert!(
        matches!(stop, Stop::Failed(plasma_provider::Error::Request(_))),
        "{stop:?}"
    );
    assert_eq!(retries, 0);
    Ok(())
}
