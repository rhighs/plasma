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

use plasma_kernel::Kernel;
use plasma_mcp::ServerCfg as McpServerCfg;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::bridge::SessionRegistry;
use crate::rpc::Wire;
use crate::server::Server;

/// Serves ACP v2 over standard input and standard output until EOF or `cancel`.
pub async fn serve(
    kernel: Kernel,
    version: String,
    base_mcp: Vec<McpServerCfg>,
    cancel: CancellationToken,
) -> Result<(), String> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    serve_io(kernel, version, base_mcp, stdin, stdout, cancel).await
}

/// Serves ACP v2 over arbitrary async `reader` and `writer` streams.
pub async fn serve_io<R, W>(
    kernel: Kernel,
    version: String,
    base_mcp: Vec<McpServerCfg>,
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

    let mut srv = Server::new(kernel, version, base_mcp, registry, wire);
    let mut lines = BufReader::new(reader).lines();

    let result = loop {
        let next = tokio::select! {
            () = cancel.cancelled() => break Ok(()),
            line = lines.next_line() => line,
        };
        let line = match next {
            Ok(Some(l)) => l,
            Ok(None) => break Ok(()),
            Err(e) => break Err(format!("ACP read error: {e}")),
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg = rpc::parse_line(trimmed);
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
