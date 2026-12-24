use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use plasma_protocol::Error as ProtocolError;
use plasma_provider::{AuthSpec, Patch, Provider, Wire, builtins};

use super::{App, bad_request};
use crate::config_edit::{assign, edit_file, escape_toml_string};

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

pub(crate) fn upsert_custom(
    app: &App,
    name: &str,
    wire: Wire,
    base_url: &str,
    key: Option<&str>,
) -> Result<(), ProtocolError> {
    let file = config_file(app)?;
    let base_url = base_url.trim_end_matches('/');
    let _guard = lock(&app.provider_lock);
    let prev = plasma_provider::read_patches(file)
        .map_err(|e| bad_request(&e.to_string()))?
        .remove(name)
        .unwrap_or_default();
    let auth = key.map(|_| AuthSpec {
        env: format!("{}_API_KEY", name.to_ascii_uppercase().replace('-', "_")),
        header: prev.auth.as_ref().and_then(|a| a.header.clone()),
    });
    let provider = prev
        .merge(&Patch {
            wire: Some(wire),
            base_url: Some(base_url.to_owned()),
            auth: auth.clone(),
            ..Patch::default()
        })
        .apply(name, builtin_of(name).as_ref(), file)
        .map_err(|e| bad_request(&e.to_string()))?;
    let table = format!("providers.{name}");
    edit_file(file, |text| {
        let wire = escape_toml_string(wire.as_str());
        let text = assign(&text, &table, "wire", &wire, &[])?;
        let base_url = escape_toml_string(base_url);
        let text = assign(&text, &table, "base_url", &base_url, &[])?;
        let Some(auth) = &auth else {
            return Ok(text);
        };
        let env = escape_toml_string(&auth.env);
        assign(&text, &format!("{table}.auth"), "env", &env, &[])
    })
    .map_err(|e| bad_request(&e))?;
    if let Some(key) = key {
        plasma_provider::save_key(app.k.cred_dir(), name, key)
            .map_err(|e| ProtocolError::Retryable(e.to_string()))?;
    }
    app.k.put_provider(provider);
    Ok(())
}
