#![allow(
    dead_code,
    clippy::allow_attributes,
    reason = "helpers are shared across integration test targets"
)]

use std::error::Error;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_gateway::{Api, Config, serve_on};
use plasma_provider::{Auth, Provider, Reasoning, Wire};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

pub type Res<T = ()> = Result<T, Box<dyn Error>>;

pub struct Upstream {
    pub base: String,
    pub bodies: Arc<Mutex<Vec<Value>>>,
}

pub async fn read_request(s: &mut TcpStream) -> Res<Value> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = s.read(&mut tmp).await?;
        if n == 0 {
            return Ok(Value::Null);
        }
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let len = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
            })
            .unwrap_or(0);
        if body.len() >= len {
            return Ok(serde_json::from_str(body).unwrap_or(Value::Null));
        }
    }
}

pub async fn upstream(sse: impl Into<String>) -> Res<Upstream> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    let sse = Arc::new(sse.into());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let seen = Arc::clone(&seen);
            let sse = Arc::clone(&sse);
            tokio::spawn(async move {
                if let Ok(body) = read_request(&mut s).await
                    && let Ok(mut g) = seen.lock()
                {
                    g.push(body);
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    sse.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(sse.as_bytes()).await;
                let _ = s.shutdown().await;
            });
        }
    });
    Ok(Upstream { base, bodies })
}

pub async fn upstream_status(
    status: u16,
    headers: &'static str,
    body: &'static str,
) -> Res<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let _ = read_request(&mut s).await;
                let head = format!(
                    "HTTP/1.1 {status} Upstream\r\n{headers}content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(body.as_bytes()).await;
                let _ = s.shutdown().await;
            });
        }
    });
    Ok(base)
}

pub async fn upstream_paced(pieces: Vec<(Duration, &'static str)>) -> Res<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let pieces = Arc::new(pieces);
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let pieces = Arc::clone(&pieces);
            tokio::spawn(async move {
                let _ = read_request(&mut s).await;
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
                if s.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for (wait, piece) in pieces.iter() {
                    tokio::time::sleep(*wait).await;
                    let chunk = format!("{:x}\r\n{piece}\r\n", piece.len());
                    if s.write_all(chunk.as_bytes()).await.is_err() {
                        return;
                    }
                }
                let _ = s.write_all(b"0\r\n\r\n").await;
                let _ = s.shutdown().await;
            });
        }
    });
    Ok(base)
}

pub async fn post_timed(url: &str, body: Value) -> Res<(u16, Vec<(Duration, String)>)> {
    let http = plasma_provider::http_client()?;
    let start = tokio::time::Instant::now();
    let mut res = http
        .post(url)
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await?;
    let status = res.status().as_u16();
    let mut chunks = Vec::new();
    while let Some(b) = res.chunk().await? {
        chunks.push((start.elapsed(), String::from_utf8_lossy(&b).into_owned()));
    }
    Ok((status, chunks))
}

pub fn config(api: Api, base: &str, key: Option<&str>) -> Config {
    Config {
        api,
        host: [127, 0, 0, 1].into(),
        port: 0,
        key: key.map(str::to_owned),
        providers: vec![Provider {
            name: "mock".into(),
            wire: Wire::OpenaiChat,
            base_url: base.into(),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: Reasoning::default(),
        }],
        cred_dir: PathBuf::from("/nonexistent"),
        discovery_dir: None,
        default_model: None,
    }
}

pub async fn gateway_with(
    cfg: Config,
) -> Res<(
    String,
    CancellationToken,
    tokio::task::JoinHandle<Result<(), String>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let cancel = CancellationToken::new();
    let handle = tokio::spawn(serve_on(listener, cfg, cancel.clone()));
    Ok((url, cancel, handle))
}

pub async fn gateway(api: Api, base: &str, key: Option<&str>) -> Res<String> {
    let (url, _, _) = gateway_with(config(api, base, key)).await?;
    Ok(url)
}

pub async fn gateway_on(api: Api, wire: Wire, base: &str) -> Res<String> {
    let mut cfg = config(api, base, None);
    cfg.providers[0].wire = wire;
    let (url, _, _) = gateway_with(cfg).await?;
    Ok(url)
}

pub async fn call(
    method: &str,
    url: &str,
    body: Option<Value>,
    headers: &[(&str, &str)],
) -> Res<(u16, String)> {
    let http = plasma_provider::http_client()?;
    let mut req = match method {
        "GET" => http.get(url),
        "PUT" => http.put(url),
        "DELETE" => http.delete(url),
        _ => http.post(url),
    };
    let mut has_ct = false;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("content-type") {
            has_ct = true;
        }
        req = req.header(*k, *v);
    }
    if let Some(b) = body {
        if !has_ct {
            req = req.header("content-type", "application/json");
        }
        req = req.body(b.to_string());
    }
    let res = req.send().await?;
    Ok((res.status().as_u16(), res.text().await?))
}

pub async fn post(url: &str, body: Value) -> Res<(u16, String)> {
    call("POST", url, Some(body), &[]).await
}

pub fn events(body: &str) -> Vec<(String, Value)> {
    body.split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|block| {
            let mut name = String::new();
            let mut data = String::new();
            for l in block.lines() {
                if let Some(e) = l.strip_prefix("event: ") {
                    name = e.to_owned();
                } else if let Some(d) = l.strip_prefix("data: ") {
                    data.push_str(d);
                }
            }
            (name, serde_json::from_str(&data).unwrap_or(Value::Null))
        })
        .collect()
}
