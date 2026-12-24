use std::sync::Arc;

use agent_client_protocol_schema::v1::SessionNotification;
use agent_client_protocol_schema::v2::{
    CLIENT_METHOD_NAMES, Error, JsonRpcMessage, Notification, RequestId, Response, SessionId,
    SessionUpdate, UpdateSessionNotification,
};
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::Mutex;

use crate::v1::Translator;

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
    Response,
    Error {
        id: Option<RequestId>,
        error: Error,
    },
}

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

    let raw_id = obj.get("id");
    let valid_id = raw_id.and_then(|v| serde_json::from_value::<RequestId>(v.clone()).ok());

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Inbound::Error {
            id: valid_id,
            error: Error::invalid_request().data("missing or unsupported jsonrpc version"),
        };
    }

    let method = obj.get("method");

    match (method, raw_id) {
        (Some(m), Some(_)) => {
            let Some(id) = valid_id else {
                return Inbound::Error {
                    id: None,
                    error: Error::invalid_request()
                        .data("ACP v2 request id must be a string or integer, not null"),
                };
            };
            let Some(method) = m.as_str() else {
                return Inbound::Error {
                    id: Some(id),
                    error: Error::invalid_request().data("method must be a string"),
                };
            };
            let params = obj.get("params").filter(|v| !v.is_null()).cloned();
            Inbound::Request {
                id,
                method: method.to_owned(),
                params,
            }
        }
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
        (None, Some(_)) if obj.contains_key("result") || obj.contains_key("error") => {
            Inbound::Response
        }
        _ => Inbound::Error {
            id: valid_id,
            error: Error::invalid_request(),
        },
    }
}

struct Out<W> {
    writer: W,
    v1: Option<Translator>,
}

pub(crate) struct Wire<W> {
    out: Arc<Mutex<Out<W>>>,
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
            out: Arc::new(Mutex::new(Out { writer, v1: None })),
        }
    }

    pub(crate) async fn set_v1(&self, translator: Option<Translator>) {
        self.out.lock().await.v1 = translator;
    }

    pub(crate) async fn open_session(&self, sid: &str) {
        if let Some(v1) = &mut self.out.lock().await.v1 {
            v1.open_session(sid);
        }
    }

    pub(crate) async fn send_result<R: Serialize>(
        &self,
        id: RequestId,
        result: R,
    ) -> std::io::Result<()> {
        let msg = JsonRpcMessage::wrap(Response::Result { id, result });
        write_msg(&mut self.out.lock().await.writer, &msg).await
    }

    pub(crate) async fn send_error(
        &self,
        id: Option<RequestId>,
        error: Error,
    ) -> std::io::Result<()> {
        let msg = JsonRpcMessage::wrap(Response::<Value>::Error { id, error });
        write_msg(&mut self.out.lock().await.writer, &msg).await
    }

    pub(crate) async fn send_update(
        &self,
        session_id: impl Into<SessionId>,
        update: SessionUpdate,
    ) -> std::io::Result<()> {
        let sid = session_id.into();
        let mut out = self.out.lock().await;
        let Out { writer, v1 } = &mut *out;
        let Some(v1) = v1 else {
            return write_update(writer, UpdateSessionNotification::new(sid, update)).await;
        };
        for update in v1.translate(&sid.0, update) {
            write_update(writer, SessionNotification::new(Arc::clone(&sid.0), update)).await?;
        }
        Ok(())
    }
}

async fn write_update<W: AsyncWrite + Unpin, P: Serialize>(
    writer: &mut W,
    params: P,
) -> std::io::Result<()> {
    let notif = Notification {
        method: Arc::from(CLIENT_METHOD_NAMES.session_update),
        params: Some(params),
    };
    write_msg(writer, &JsonRpcMessage::wrap(notif)).await
}

async fn write_msg<W: AsyncWrite + Unpin, M: Serialize>(
    writer: &mut W,
    msg: &M,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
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
