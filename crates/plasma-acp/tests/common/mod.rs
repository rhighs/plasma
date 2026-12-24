use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use plasma_kernel::{Config, Kernel};
use plasma_provider::{Auth, Effort, Model, Price, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

pub type TestResult = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

pub struct Script {
    pub chunks: Vec<String>,
    pub hang: bool,
}

pub fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

pub fn script_text(text: &str) -> Script {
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

pub fn script_tool(call_id: &str, name: &str, args: Value) -> Script {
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

pub fn script_hang(partial: &str) -> Script {
    Script {
        chunks: vec![chunk(
            json!({"choices":[{"index":0,"delta":{"content":partial}}]}),
        )],
        hang: true,
    }
}

pub type Bodies = Arc<Mutex<Vec<String>>>;

pub async fn start_replay(scripts: Vec<Script>) -> std::io::Result<(String, Bodies)> {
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

pub fn test_provider(base_url: String) -> Provider {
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

pub struct AcpHarness {
    pub _data: tempfile::TempDir,
    pub bodies: Bodies,
    pub work: tempfile::TempDir,
    pub kernel: Kernel,
    pub cancel: CancellationToken,
    pub server_task: tokio::task::JoinHandle<Result<(), String>>,
    pub tx: tokio::io::WriteHalf<DuplexStream>,
    pub rx: BufReader<tokio::io::ReadHalf<DuplexStream>>,
}

impl AcpHarness {
    pub async fn start(scripts: Vec<Script>) -> Result<Self, Box<dyn std::error::Error>> {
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

    pub fn cwd(&self) -> PathBuf {
        std::fs::canonicalize(self.work.path()).unwrap_or_else(|_| self.work.path().to_path_buf())
    }

    pub async fn send_raw(&mut self, value: &Value) -> Result<(), Box<dyn std::error::Error>> {
        let mut line = serde_json::to_string(value)?;
        line.push('\n');
        self.tx.write_all(line.as_bytes()).await?;
        self.tx.flush().await?;
        Ok(())
    }

    pub async fn recv_raw(&mut self) -> Result<Value, Box<dyn std::error::Error>> {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(15), self.rx.read_line(&mut line))
            .await
            .map_err(|_| "timed out waiting for ACP message")??;
        assert!(n > 0, "ACP stream closed unexpectedly");
        assert!(!line.contains("<plasma-state"), "{line}");
        Ok(serde_json::from_str(&line)?)
    }

    pub async fn shutdown(self) {
        self.cancel.cancel();
        drop(self.tx);
        let _ = self.server_task.await;
        self.kernel.shutdown().await;
    }
}
