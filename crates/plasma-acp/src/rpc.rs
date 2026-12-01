//! NDJSON JSON-RPC 2.0 transport enforcing ACP v2 framing rules.
//!
//! ACP v2 forbids JSON-RPC batch arrays and `null` request IDs, and requires
//! stdout to contain only single-line JSON-RPC 2.0 messages.

use std::sync::Arc;

use agent_client_protocol_schema::v2::{
    CLIENT_METHOD_NAMES, Error, JsonRpcMessage, Notification, RequestId, Response, SessionId,
    SessionUpdate, UpdateSessionNotification,
};
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::Mutex;

/// Classified inbound JSON-RPC 2.0 message from the Client.
#[derive(Debug)]
pub(crate) enum Inbound {
    Request {
        id: RequestId,
        method: String,
        params: Option<Value>,
    },
    Notification {
        method: String,
        params: Option<Value>,
    },
    /// Response to an Agent-initiated request (reserved for bidirectional RPC).
    Response,
    /// Malformed line or protocol violation that requires an immediate error response.
    Error {
        id: Option<RequestId>,
        error: Error,
    },
}

/// Parses one NDJSON line according to JSON-RPC 2.0 and ACP v2 framing rules.
pub(crate) fn parse_line(line: &str) -> Inbound {
    let val: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Inbound::Error {
                id: None,
                error: Error::parse_error().data(e.to_string()),
            };
        }
    };

    // ACP v2 forbids JSON-RPC batching.
    if val.is_array() {
        return Inbound::Error {
            id: None,
            error: Error::invalid_request().data("JSON-RPC batching is not supported in ACP v2"),
        };
    }

    let Some(obj) = val.as_object() else {
        return Inbound::Error {
            id: None,
            error: Error::invalid_request(),
        };
    };

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        let id = obj
            .get("id")
            .and_then(|v| serde_json::from_value::<RequestId>(v.clone()).ok());
        return Inbound::Error {
            id,
            error: Error::invalid_request().data("missing or unsupported jsonrpc version"),
        };
    }

    let method = obj.get("method");
    let raw_id = obj.get("id");

    match (method, raw_id) {
        // Request: has both `method` and `id` (which MUST NOT be `null` in ACP v2).
        (Some(m), Some(id_val)) => {
            let Some(method) = m.as_str() else {
                return Inbound::Error {
                    id: None,
                    error: Error::invalid_request().data("method must be a string"),
                };
            };
            let id: RequestId = match serde_json::from_value(id_val.clone()) {
                Ok(id) => id,
                Err(_) => {
                    return Inbound::Error {
                        id: None,
                        error: Error::invalid_request()
                            .data("ACP v2 request id must be a string or integer, not null"),
                    };
                }
            };
            let params = obj.get("params").filter(|v| !v.is_null()).cloned();
            Inbound::Request {
                id,
                method: method.to_owned(),
                params,
            }
        }
        // Notification: has `method` and no `id`.
        (Some(m), None) => {
            let Some(method) = m.as_str() else {
                return Inbound::Error {
                    id: None,
                    error: Error::invalid_request().data("method must be a string"),
                };
            };
            let params = obj.get("params").filter(|v| !v.is_null()).cloned();
            Inbound::Notification {
                method: method.to_owned(),
                params,
            }
        }
        // Response to an Agent-initiated request.
        (None, Some(_)) if obj.contains_key("result") || obj.contains_key("error") => {
            Inbound::Response
        }
        _ => Inbound::Error {
            id: None,
            error: Error::invalid_request(),
        },
    }
}

/// Serialized async NDJSON writer shared across request handlers and the event bridge.
pub(crate) struct Wire<W> {
    out: Arc<Mutex<W>>,
}

impl<W> Clone for Wire<W> {
    fn clone(&self) -> Self {
        Self {
            out: Arc::clone(&self.out),
        }
    }
}

impl<W: AsyncWrite + Unpin + Send> Wire<W> {
    pub(crate) fn new(writer: W) -> Self {
        Self {
            out: Arc::new(Mutex::new(writer)),
        }
    }

    pub(crate) async fn send_result<R: Serialize>(
        &self,
        id: RequestId,
        result: R,
    ) -> std::io::Result<()> {
        let msg = JsonRpcMessage::wrap(Response::Result { id, result });
        self.write_msg(&msg).await
    }

    pub(crate) async fn send_error(
        &self,
        id: Option<RequestId>,
        error: Error,
    ) -> std::io::Result<()> {
        let msg = JsonRpcMessage::wrap(Response::<Value>::Error { id, error });
        self.write_msg(&msg).await
    }

    pub(crate) async fn send_update(
        &self,
        session_id: impl Into<SessionId>,
        update: SessionUpdate,
    ) -> std::io::Result<()> {
        let notif = Notification {
            method: Arc::from(CLIENT_METHOD_NAMES.session_update),
            params: Some(UpdateSessionNotification::new(session_id, update)),
        };
        let msg = JsonRpcMessage::wrap(notif);
        self.write_msg(&msg).await
    }

    async fn write_msg<M: Serialize>(&self, msg: &M) -> std::io::Result<()> {
        let mut line = serde_json::to_string(msg)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        let mut out = self.out.lock().await;
        out.write_all(line.as_bytes()).await?;
        out.flush().await
    }
}

#[cfg(test)]
mod tests {
    use agent_client_protocol_schema::v2::ErrorCode;

    use super::*;

    #[test]
    fn rejects_json_rpc_batches_and_null_request_ids() {
        assert!(matches!(
            parse_line(r#"[{"jsonrpc":"2.0","id":1,"method":"initialize"}]"#),
            Inbound::Error { id: None, error } if error.code == ErrorCode::InvalidRequest
        ));
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","id":null,"method":"initialize"}"#),
            Inbound::Error { id: None, error } if error.code == ErrorCode::InvalidRequest
        ));
        assert!(matches!(
            parse_line("not valid json"),
            Inbound::Error { id: None, error } if error.code == ErrorCode::ParseError
        ));
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s1"}}"#),
            Inbound::Notification { method, .. } if method == "session/cancel"
        ));
    }
}
