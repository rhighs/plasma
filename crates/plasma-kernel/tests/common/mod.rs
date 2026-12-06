#![allow(
    dead_code,
    clippy::allow_attributes,
    reason = "helpers are shared across integration test targets"
)]

use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use plasma_kernel::Config;
use plasma_kernel::skills::Scan;
use plasma_provider::{Auth, Discovery, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

pub type Seen = Arc<Mutex<Vec<Value>>>;

pub struct HttpRequest {
    pub route: String,
    pub raw: Vec<u8>,
}

impl HttpRequest {
    pub fn json(&self) -> std::io::Result<Value> {
        serde_json::from_slice(&self.raw)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.raw).into_owned()
    }
}

pub async fn read_http(sock: &mut TcpStream) -> std::io::Result<HttpRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&tmp[..n]);
        let head = String::from_utf8_lossy(&buf);
        if let Some(end) = head.find("\r\n\r\n") {
            let len = head[..end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            let start = end + 4;
            if buf.len() >= start + len {
                let route = head.lines().next().unwrap_or_default().to_owned();
                return Ok(HttpRequest {
                    route,
                    raw: buf[start..start + len].to_vec(),
                });
            }
        }
    }
}

pub async fn read_json(sock: &mut TcpStream) -> std::io::Result<Value> {
    read_http(sock).await?.json()
}

pub fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

pub fn sse_text_chunks(t: &str) -> Vec<String> {
    vec![
        chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
        chunk(json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}})),
        "data: [DONE]\n\n".into(),
    ]
}

pub fn sse_text(t: &str) -> String {
    sse_text_chunks(t).concat()
}

pub fn sse_calls_chunks(cs: &[(&str, &str, Value)]) -> Vec<String> {
    let calls: Vec<Value> = cs
        .iter()
        .enumerate()
        .map(|(i, (id, name, args))| {
            json!({
                "index": i,
                "id": id,
                "type": "function",
                "function": { "name": name, "arguments": args.to_string() },
            })
        })
        .collect();
    vec![
        chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":calls}}]})),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
        "data: [DONE]\n\n".into(),
    ]
}

pub fn sse_calls(cs: &[(&str, &str, Value)]) -> String {
    sse_calls_chunks(cs).concat()
}

pub fn sse_call(id: &str, name: &str, args: &Value) -> String {
    sse_calls(&[(id, name, args.clone())])
}

pub async fn write_sse(sock: &mut TcpStream, body: &str) -> std::io::Result<()> {
    sock.write_all(SSE_HEAD.as_bytes()).await?;
    sock.write_all(body.as_bytes()).await?;
    sock.shutdown().await
}

pub async fn write_sse_chunks(sock: &mut TcpStream, chunks: &[String]) -> std::io::Result<()> {
    sock.write_all(SSE_HEAD.as_bytes()).await?;
    for c in chunks {
        sock.write_all(c.as_bytes()).await?;
    }
    sock.shutdown().await
}

pub async fn write_http_error(
    sock: &mut TcpStream,
    status: u16,
    retry_after: u32,
    payload: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {status} Failure\r\ncontent-type: application/json\r\nretry-after: {retry_after}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
        payload.len()
    );
    sock.write_all(resp.as_bytes()).await?;
    sock.shutdown().await
}

pub struct Server {
    pub addr: SocketAddr,
    pub url: String,
    task: JoinHandle<()>,
}

impl Server {
    pub async fn bind() -> std::io::Result<(TcpListener, SocketAddr, String)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let url = format!("http://{addr}/v1");
        Ok((listener, addr, url))
    }

    pub async fn spawn<F, Fut>(handler: F) -> std::io::Result<Self>
    where
        F: Fn(TcpStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (listener, addr, url) = Self::bind().await?;
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let h = Arc::clone(&handler);
                tokio::spawn(async move { h(sock).await });
            }
        });
        Ok(Self { addr, url, task })
    }

    pub async fn spawn_json<F, Fut>(handler: F) -> std::io::Result<(Self, Seen)>
    where
        F: Fn(Value, TcpStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let seen: Seen = Arc::default();
        let log = Arc::clone(&seen);
        let handler = Arc::new(handler);
        let server = Self::spawn(move |mut sock| {
            let log = Arc::clone(&log);
            let handler = Arc::clone(&handler);
            async move {
                let Ok(body) = read_json(&mut sock).await else {
                    return;
                };
                if let Ok(mut s) = log.lock() {
                    s.push(body.clone());
                }
                handler(body, sock).await;
            }
        })
        .await?;
        Ok((server, seen))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub fn provider(name: &str, base_url: &str, model: &str) -> Provider {
    Provider {
        name: name.into(),
        wire: Wire::OpenaiChat,
        base_url: base_url.into(),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: model.into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    }
}

pub fn provider_no_discovery(name: &str, base_url: &str, model: &str) -> Provider {
    Provider {
        reasoning: Reasoning {
            discovery: Discovery::None,
            ..Reasoning::default()
        },
        ..provider(name, base_url, model)
    }
}

pub fn cfg(dir: &Path, url: &str) -> Config {
    let mut c = Config::new(vec![provider("fake", url, "m1")], dir.join("cred"));
    c.model = Some("fake/m1".into());
    c
}

pub fn no_skills(_: &Path) -> Scan {
    Scan::default()
}

pub fn is_lead(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"))
}
