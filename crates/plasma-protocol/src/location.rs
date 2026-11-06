//! The single query parameter the client is allowed to encode.
//!
//! Every location-scoped operation declares a `location` query parameter with
//! `style: deepObject, explode: true`. The client sends exactly
//! `location[directory]=<percent-encoded directory>` and sends no query at all
//! when no location is requested, so the server applies its default location.

/// The OpenAPI parameter name.
pub const PARAMETER: &str = "location";

/// The properties of the deepObject schema. The contract test compares this set
/// with `packages/protocol/openapi.json` in both directions.
pub const PROPERTIES: &[&str] = &["directory"];

/// The encoded query key for the only supported property.
pub const DIRECTORY_KEY: &str = "location[directory]";

/// A requested filesystem location. Only the directory is selectable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocationQuery {
    directory: Option<String>,
}

impl LocationQuery {
    /// No location: the server resolves its default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Request a specific project directory.
    pub fn directory(directory: impl Into<String>) -> Self {
        Self {
            directory: Some(directory.into()),
        }
    }

    /// The requested directory, if any.
    pub fn get(&self) -> Option<&str> {
        self.directory.as_deref()
    }

    /// The encoded `key=value` pair, or `None` when no query is needed.
    pub fn encode(&self) -> Option<String> {
        self.directory
            .as_ref()
            .map(|directory| format!("{DIRECTORY_KEY}={}", encode_component(directory)))
    }
}

/// Percent-encode one query value: everything except RFC 3986 unreserved
/// characters is escaped, including `/`, so a path stays unambiguous.
pub(crate) fn encode_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
            continue;
        }
        encoded.push('%');
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}
