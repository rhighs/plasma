#![allow(
    dead_code,
    reason = "shared test support module; each integration test uses a subset of helpers"
)]

use std::collections::HashMap;
use std::time::Duration;

use plasma_mcp::{CallError, ServerCfg, Servers, Transport};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

pub type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

pub fn stdio(name: &str, env: &Value) -> ServerCfg {
    ServerCfg {
        name: name.to_owned(),
        transport: Transport::Stdio {
            command: env!("CARGO_BIN_EXE_plasma-mcp-fake").to_owned(),
            args: Vec::new(),
            env: vec![("FAKE_MCP".to_owned(), env.to_string())],
            cwd: None,
        },
        tools: None,
        timeout: Duration::from_secs(20),
        instructions: false,
    }
}

pub fn http_cfg(url: &str, token: Option<&str>) -> ServerCfg {
    ServerCfg {
        name: "web".into(),
        transport: Transport::Http {
            url: url.to_owned(),
            headers: token
                .map(|t| vec![("Authorization".to_owned(), t.to_owned())])
                .unwrap_or_default(),
            oauth: None,
        },
        tools: None,
        timeout: Duration::from_secs(20),
        instructions: false,
    }
}

pub async fn start(cfgs: Vec<ServerCfg>) -> R<Servers> {
    let s = Servers::start(cfgs, &plasma_provider::http_client()?, std::env::temp_dir());
    s.settled(Duration::from_secs(30)).await;
    Ok(s)
}

pub async fn call(s: &Servers, name: &str, args: Value) -> Result<String, CallError> {
    s.call(name, args, &CancellationToken::new()).await
}

pub async fn until(what: &str, mut ok: impl FnMut() -> bool) -> R {
    for _ in 0..200 {
        if ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("timed out waiting for {what}").into())
}

#[derive(Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub raw: String,
    pub body: Value,
}

pub async fn read_req(sock: &mut TcpStream) -> Option<Seen> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        let n = sock.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    while buf.len() < end + len {
        let n = sock.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
    }
    let raw = String::from_utf8_lossy(&buf[end..end + len]).into_owned();
    let body = serde_json::from_str(&raw).unwrap_or(Value::Null);
    Some(Seen {
        method,
        path,
        headers,
        raw,
        body,
    })
}

pub async fn reply(sock: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &str) {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(body);
    let _ = sock.write_all(out.as_bytes()).await;
}
