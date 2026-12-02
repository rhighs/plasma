//! Agent Client Protocol (ACP) version 2 server for Plasma.
//!
//! Runs in-process over newline-delimited JSON-RPC 2.0 on stdio (or any async
//! byte stream in tests), bridging ACP v2 session lifecycle and updates directly
//! onto Plasma's foreground [`Kernel`].

mod bridge;
mod config;
mod rpc;
mod server;
mod translate;

use std::sync::Arc;

use agent_client_protocol_schema::v2::Error;
use plasma_kernel::Kernel;
use plasma_mcp::ServerCfg as McpServerCfg;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::bridge::SessionRegistry;
use crate::rpc::{Inbound, Wire};
use crate::server::Server;

/// Maximum NDJSON line length accepted from an ACP v2 client (32 MiB).
const MAX_LINE_BYTES: usize = 32 * 1024 * 1024;

/// Serves ACP v2 over standard input and standard output until EOF or `cancel`.
pub async fn serve(
    kernel: Kernel,
    version: String,
    base_mcp: Vec<McpServerCfg>,
    default_model: Option<String>,
    cancel: CancellationToken,
) -> Result<(), String> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    serve_io(
        kernel,
        version,
        base_mcp,
        default_model,
        stdin,
        stdout,
        cancel,
    )
    .await
}

/// Serves ACP v2 over arbitrary async `reader` and `writer` streams.
pub async fn serve_io<R, W>(
    kernel: Kernel,
    version: String,
    base_mcp: Vec<McpServerCfg>,
    default_model: Option<String>,
    reader: R,
    writer: W,
    cancel: CancellationToken,
) -> Result<(), String>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let registry = Arc::new(Mutex::new(SessionRegistry::default()));
    let wire = Wire::new(writer);
    let rx = kernel.subscribe();

    let bridge_cancel = cancel.child_token();
    let bridge_handle = tokio::spawn(bridge::run(
        kernel.clone(),
        rx,
        Arc::clone(&registry),
        wire.clone(),
        bridge_cancel.clone(),
    ));

    let mut srv = Server::new(kernel, version, base_mcp, default_model, registry, wire);
    let mut reader = BufReader::new(reader);

    let result = loop {
        let next = tokio::select! {
            () = cancel.cancelled() => break Ok(()),
            line = read_bounded_line(&mut reader, MAX_LINE_BYTES) => line,
        };
        let msg = match next {
            Ok(LineRead::Eof) => break Ok(()),
            Ok(LineRead::TooLong) => Inbound::Error {
                id: None,
                error: Error::invalid_request().data("ACP JSON-RPC message exceeds 32 MiB limit"),
            },
            Ok(LineRead::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                rpc::parse_line(trimmed)
            }
            Err(e) => break Err(format!("ACP read error: {e}")),
        };
        if let Err(e) = srv.handle(msg).await {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                break Ok(());
            }
            break Err(format!("ACP write error: {e}"));
        }
    };

    bridge_cancel.cancel();
    let _ = bridge_handle.await;
    result
}

enum LineRead {
    Eof,
    TooLong,
    Line(String),
}

async fn read_bounded_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    max_bytes: usize,
) -> std::io::Result<LineRead> {
    let mut buf = Vec::new();
    let mut too_long = false;
    loop {
        let avail = reader.fill_buf().await?;
        if avail.is_empty() {
            if buf.is_empty() && !too_long {
                return Ok(LineRead::Eof);
            }
            break;
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            if !too_long && buf.len().saturating_add(pos) <= max_bytes {
                buf.extend_from_slice(&avail[..pos]);
            } else {
                too_long = true;
            }
            reader.consume(pos + 1);
            break;
        }
        let len = avail.len();
        if !too_long && buf.len().saturating_add(len) <= max_bytes {
            buf.extend_from_slice(avail);
        } else {
            too_long = true;
            buf.clear();
        }
        reader.consume(len);
    }
    if too_long {
        return Ok(LineRead::TooLong);
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    String::from_utf8(buf)
        .map(LineRead::Line)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}
