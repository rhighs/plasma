use std::fmt;
use std::time::Duration;

use serde_json::{Value, json};

/// Why a request got no result.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Rpc {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    Status {
        status: u16,
        text: String,
        code: Option<i64>,
        data: Option<Value>,
    },
    Timeout(Duration),
    Cancelled,
    Closed(String),
    Proto(String),
    /// A 401, with the `WWW-Authenticate` challenge it carried.
    Auth(String),
}

pub(crate) fn fmt_timeout(f: &mut fmt::Formatter<'_>, d: Duration) -> fmt::Result {
    if d >= Duration::from_secs(1) && d.subsec_millis() == 0 {
        write!(f, "timed out after {}s", d.as_secs())
    } else {
        write!(f, "timed out after {}ms", d.as_millis())
    }
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rpc { code, message, .. } => write!(f, "{message} (code {code})"),
            Self::Status { status, text, .. } => write!(f, "HTTP {status}: {text}"),
            Self::Timeout(d) => fmt_timeout(f, *d),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Closed(why) => write!(f, "server closed: {why}"),
            Self::Proto(why) => write!(f, "protocol error: {why}"),
            Self::Auth(_) => f.write_str("HTTP 401: sign-in required"),
        }
    }
}

impl std::error::Error for Fail {}

pub(crate) const UNSUPPORTED_VERSION: i64 = -32022;
const MODERN_CODES: [i64; 3] = [-32020, -32021, UNSUPPORTED_VERSION];

impl Fail {
    /// The code of a 2026-07-28 protocol error: header mismatch, a missing
    /// client capability or an unsupported version. Only a modern server
    /// returns one, so it also tells the two eras apart.
    pub(crate) fn modern_code(&self) -> Option<i64> {
        let code = match self {
            Self::Rpc { code, .. } => Some(*code),
            Self::Status { code, .. } => *code,
            _ => None,
        };
        code.filter(|c| MODERN_CODES.contains(c))
    }

    /// The versions an `UnsupportedProtocolVersionError` lists.
    pub(crate) fn supported(&self) -> Vec<String> {
        let data = match self {
            Self::Rpc { data, .. } | Self::Status { data, .. } => data.as_ref(),
            _ => None,
        };
        strings(data.and_then(|d| d.get("supported")))
    }
}

pub(crate) fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// What a JSON-RPC error object carries.
pub(crate) fn error_of(msg: &Value) -> Option<(i64, String, Option<Value>)> {
    let e = msg.get("error")?;
    Some((
        e.get("code").and_then(Value::as_i64).unwrap_or(0),
        e.get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
            .to_owned(),
        e.get("data").cloned(),
    ))
}

/// The three `_meta` fields every 2026-07-28 request carries. No sampling,
/// elicitation or roots capability is ever declared.
pub(crate) fn meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": crate::MODERN,
        "io.modelcontextprotocol/clientInfo": {
            "name": "plasma",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

pub(crate) fn with_meta(mut params: Value) -> Value {
    if let Some(o) = params.as_object_mut() {
        o.insert("_meta".to_owned(), meta());
    }
    params
}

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
    if let Some((code, message, data)) = error_of(msg) {
        return Err(Fail::Rpc {
            code,
            message,
            data,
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
