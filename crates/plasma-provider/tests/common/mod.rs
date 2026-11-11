use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// One-shot HTTP/1.1 server: captures the request, then writes `head` and each
/// chunk, sleeping `gap` between chunks, and closes.
pub async fn serve(
    head: &str,
    chunks: Vec<Vec<u8>>,
    gap: Duration,
) -> std::io::Result<(String, JoinHandle<std::io::Result<String>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let head = head.to_owned();
    let task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = sock.read(&mut tmp).await?;
            buf.extend_from_slice(&tmp[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let len = text[..end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().to_owned())
                    })
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                if buf.len() >= end + 4 + len || n == 0 {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        sock.write_all(head.as_bytes()).await?;
        for c in chunks {
            sock.write_all(&c).await?;
            sock.flush().await?;
            tokio::time::sleep(gap).await;
        }
        sock.shutdown().await?;
        Ok(String::from_utf8_lossy(&buf).to_string())
    });
    Ok((url, task))
}
