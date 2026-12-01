//! Custom OpenAI-compatible provider persistence (`/connect custom`).

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use plasma_protocol::Error as ProtocolError;
use plasma_provider::{AuthSpec, Patch, Provider, Wire, builtins};

use super::{App, bad_request};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn config_file(app: &App) -> Result<&Path, ProtocolError> {
    app.opts
        .config
        .as_deref()
        .ok_or_else(|| ProtocolError::Retryable("no user config.toml path configured".into()))
}

fn builtin_of(name: &str) -> Option<Provider> {
    builtins().into_iter().find(|b| b.name == name)
}

/// Writes `[providers.<name>]` to user `config.toml`, saves any optional API
/// key to `credentials/<name>`, and hot-swaps the provider in memory.
pub(crate) fn upsert_custom(
    app: &App,
    name: &str,
    wire: Wire,
    base_url: &str,
    key: Option<&str>,
) -> Result<(), ProtocolError> {
    let file = config_file(app)?;
    let auth = key.map(|_| AuthSpec {
        env: format!("{}_API_KEY", name.to_ascii_uppercase().replace('-', "_")),
        header: None,
    });
    let incoming = Patch {
        wire: Some(wire),
        base_url: Some(base_url.trim_end_matches('/').to_owned()),
        auth,
        ..Patch::default()
    };
    let _guard = lock(&app.provider_lock);
    let patches = plasma_provider::read_patches(file).map_err(|e| bad_request(&e.to_string()))?;
    let merged = patches
        .get(name)
        .cloned()
        .unwrap_or_default()
        .merge(&incoming);
    let preset = builtin_of(name);
    let provider = merged
        .apply(name, preset.as_ref(), file)
        .map_err(|e| bad_request(&e.to_string()))?;
    plasma_provider::write_provider(file, name, &merged)
        .map_err(|e| bad_request(&e.to_string()))?;
    if let Some(key) = key {
        plasma_provider::save_key(app.k.cred_dir(), name, key)
            .map_err(|e| ProtocolError::Retryable(e.to_string()))?;
    }
    app.k.put_provider(provider);
    Ok(())
}
