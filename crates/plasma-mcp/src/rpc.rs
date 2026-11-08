use std::fmt;
use std::time::Duration;

use serde_json::{Value, json};

/// Why a request got no result.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Rpc { code: i64, message: String },
    Timeout(Duration),
    Cancelled,
    Closed(String),
    Proto(String),
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rpc { code, message } => write!(f, "{message} (code {code})"),
            Self::Timeout(d) => write!(f, "timed out after {}s", d.as_secs()),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Closed(why) => write!(f, "server closed: {why}"),
            Self::Proto(why) => write!(f, "protocol error: {why}"),
        }
    }
}

impl std::error::Error for Fail {}

pub(crate) fn request(id: u64, method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

pub(crate) fn notification(method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

pub(crate) fn reply(id: &Value, method: &str) -> Value {
    if method == "ping" {
        json!({ "jsonrpc": "2.0", "id": id, "result": {} })
    } else {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("plasma does not implement {method}") }
        })
    }
}

/// The result or error of a response message.
pub(crate) fn outcome(msg: &Value) -> Result<Value, Fail> {
    if let Some(e) = msg.get("error") {
        return Err(Fail::Rpc {
            code: e.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: e
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error")
                .to_owned(),
        });
    }
    msg.get("result")
        .cloned()
        .ok_or_else(|| Fail::Proto("a response has neither result nor error".into()))
}

pub(crate) enum Kind<'a> {
    Response(u64),
    Request(&'a Value, &'a str),
    Notification(&'a str),
    Other,
}

pub(crate) fn kind(msg: &Value) -> Kind<'_> {
    match (
        msg.get("method").and_then(Value::as_str),
        msg.get("id").filter(|i| !i.is_null()),
    ) {
        (Some(m), Some(id)) => Kind::Request(id, m),
        (Some(m), None) => Kind::Notification(m),
        (None, Some(id)) => id.as_u64().map_or(Kind::Other, Kind::Response),
        (None, None) => Kind::Other,
    }
}

pub(crate) const LIST_CHANGED: &str = "notifications/tools/list_changed";
