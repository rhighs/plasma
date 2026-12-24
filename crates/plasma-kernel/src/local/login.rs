use plasma_protocol::{Error as ProtocolError, IntegrationInfo, IntegrationMethod};
use plasma_provider::{Auth, Wire};
use serde_json::json;

use super::{App, bad_request, not_found};

const CUSTOM: &str = "custom";

pub(super) fn list(app: &App) -> Vec<IntegrationInfo> {
    let mut data = Vec::new();
    for c in app.k.providers() {
        if c.auth == Auth::None {
            continue;
        }
        let connected = c.has_credentials(app.k.cred_dir());
        data.push(IntegrationInfo {
            id: c.name,
            name: c.base_url,
            methods: vec![IntegrationMethod {
                kind: "key".into(),
                label: Some("API key".into()),
            }],
            connections: if connected {
                vec![json!({})]
            } else {
                Vec::new()
            },
        });
    }
    data.push(IntegrationInfo {
        id: CUSTOM.into(),
        name: "any OpenAI, Anthropic, or Gemini-compatible API: /connect custom <name> <base-url> [key]"
            .into(),
        methods: vec![IntegrationMethod {
            kind: "custom".into(),
            label: Some("base URL, wire and optional key".into()),
        }],
        connections: Vec::new(),
    });
    data
}

pub(super) fn connect_key(app: &App, integration: &str, key: &str) -> Result<(), ProtocolError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(bad_request("key is required"));
    }
    if !app
        .k
        .providers()
        .iter()
        .any(|c| c.name == integration && matches!(c.auth, Auth::Key { .. }))
    {
        return Err(not_found(&format!("{integration} takes no API key")));
    }
    plasma_provider::save_key(app.k.cred_dir(), integration, key)
        .map_err(|e| ProtocolError::Retryable(e.to_string()))
}

pub(super) fn connect_custom(
    app: &App,
    integration: &str,
    base_url: &str,
    key: Option<&str>,
    wire: Option<&str>,
) -> Result<(), ProtocolError> {
    if integration == CUSTOM {
        return Err(bad_request(
            "name the provider: /connect custom <name> <base-url> [key]",
        ));
    }
    let key = key.map(str::trim).filter(|k| !k.is_empty());
    let wire = match wire.map(str::trim).filter(|w| !w.is_empty()) {
        None | Some("openai-chat") => Wire::OpenaiChat,
        Some("openai-responses") => Wire::OpenaiResponses,
        Some("anthropic") => Wire::Anthropic,
        Some("gemini") => Wire::Gemini,
        Some(other) => {
            return Err(bad_request(&format!(
                "unknown wire `{other}`; use openai-chat, openai-responses, anthropic, or gemini"
            )));
        }
    };
    super::providers::upsert_custom(app, integration, wire, base_url, key)?;
    Ok(())
}
