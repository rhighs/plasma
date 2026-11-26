//! Provider admin operations (`provider.list`, `provider.get`, `provider.create`,
//! `provider.update`, `provider.delete`) writing user `config.toml` atomically
//! and hot-swapping the in-memory provider catalog.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use plasma_provider::{Auth, AuthSpec, Patch, Provider, Wire, builtins};
use serde_json::{Value, json};

use crate::{ApiErr, App, Res, bad, missing};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn config_file(app: &App) -> Result<&Path, ApiErr> {
    app.opts
        .config
        .as_deref()
        .ok_or_else(|| ApiErr(500, "no user config.toml path configured".into()))
}

fn builtin_of(name: &str) -> Option<Provider> {
    builtins().into_iter().find(|b| b.name == name)
}

fn parse_patch(body: &Value) -> Result<Patch, ApiErr> {
    if !body.is_object() {
        return Err(bad("provider body must be a JSON object"));
    }
    serde_json::from_value::<Patch>(body.clone()).map_err(|e| bad(&e.to_string()))
}

async fn has_credential(app: &App, p: &Provider) -> bool {
    match p.auth {
        Auth::None => false,
        Auth::ChatGpt => plasma_provider::credential(app.k.cred_dir()).is_ok(),
        Auth::Key { .. } => {
            let Ok(http) = plasma_provider::http_client() else {
                return false;
            };
            plasma_provider::key(&http, p, app.k.cred_dir())
                .await
                .is_ok_and(|k| k.is_some())
        }
    }
}

fn source_of(app: &App, name: &str, configured: &HashSet<String>) -> &'static str {
    if lock(&app.api_providers).contains(name) {
        "api"
    } else if configured.contains(name) {
        "config"
    } else {
        "preset"
    }
}

fn configured_names(app: &App) -> HashSet<String> {
    let Some(file) = app.opts.config.as_deref() else {
        return HashSet::new();
    };
    plasma_provider::read_patches(file)
        .map(|m| m.into_keys().collect())
        .unwrap_or_default()
}

async fn view(app: &App, p: &Provider, source: &str) -> Value {
    let auth = match &p.auth {
        Auth::None => json!({ "kind": "none" }),
        Auth::ChatGpt => json!({ "kind": "chatgpt" }),
        Auth::Key { env, header } => json!({
            "kind": "key",
            "env": env,
            "header": header,
        }),
    };
    let headers: BTreeMap<&str, &str> = p
        .headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let models: Vec<Value> = p
        .models
        .iter()
        .filter_map(|m| serde_json::to_value(m).ok())
        .collect();
    json!({
        "name": p.name,
        "wire": p.wire.as_str(),
        "base_url": p.base_url,
        "source": source,
        "auth": auth,
        "headers": headers,
        "style": p.reasoning.style.as_str(),
        "discovery": p.reasoning.discovery.as_str(),
        "models": models,
        "has_credential": has_credential(app, p).await,
    })
}

pub async fn handle(app: &App, op: &str, p: &[&str], dir: &str, body: &Value) -> Res {
    let name = p.first().copied().unwrap_or("");
    match op {
        "provider.list" => {
            let configured = configured_names(app);
            let mut list = app.k.providers();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            let mut data = Vec::with_capacity(list.len());
            for prov in &list {
                let src = source_of(app, &prov.name, &configured);
                data.push(view(app, prov, src).await);
            }
            Ok(json!({ "location": { "directory": dir }, "data": data }))
        }
        "provider.get" => {
            let prov = app
                .k
                .providers()
                .into_iter()
                .find(|c| c.name == name)
                .ok_or_else(|| missing(&format!("unknown provider `{name}`")))?;
            let configured = configured_names(app);
            let src = source_of(app, &prov.name, &configured);
            Ok(json!({ "location": { "directory": dir }, "data": view(app, &prov, src).await }))
        }
        "provider.create" => create(app, name, body).await,
        "provider.update" => update(app, name, body).await,
        "provider.delete" => delete(app, name),
        o => Err(missing(&format!("{o} is not available in this build"))),
    }
}

async fn create(app: &App, name: &str, body: &Value) -> Res {
    let patch = parse_patch(body)?;
    let file = config_file(app)?;
    let provider = {
        let _guard = lock(&app.provider_lock);
        let patches = plasma_provider::read_patches(file).map_err(|e| bad(&e.to_string()))?;
        let exists = patches.contains_key(name) || app.k.providers().iter().any(|c| c.name == name);
        if exists {
            return Err(ApiErr(409, format!("provider `{name}` already exists")));
        }
        let provider = patch
            .apply(name, None, file)
            .map_err(|e| bad(&e.to_string()))?;
        plasma_provider::write_provider(file, name, &patch).map_err(|e| bad(&e.to_string()))?;
        app.k.put_provider(provider.clone());
        lock(&app.api_providers).insert(name.to_owned());
        provider
    };
    Ok(json!({ "data": view(app, &provider, "api").await }))
}

async fn update(app: &App, name: &str, body: &Value) -> Res {
    let incoming = parse_patch(body)?;
    let file = config_file(app)?;
    let provider = {
        let _guard = lock(&app.provider_lock);
        let patches = plasma_provider::read_patches(file).map_err(|e| bad(&e.to_string()))?;
        let existing_patch = patches.get(name);
        let exists = existing_patch.is_some() || app.k.providers().iter().any(|c| c.name == name);
        if !exists {
            return Err(missing(&format!("unknown provider `{name}`")));
        }
        let merged = existing_patch.cloned().unwrap_or_default().merge(&incoming);
        let preset = builtin_of(name);
        let provider = merged
            .apply(name, preset.as_ref(), file)
            .map_err(|e| bad(&e.to_string()))?;
        plasma_provider::write_provider(file, name, &merged).map_err(|e| bad(&e.to_string()))?;
        app.k.put_provider(provider.clone());
        lock(&app.api_providers).insert(name.to_owned());
        provider
    };
    Ok(json!({ "data": view(app, &provider, "api").await }))
}

fn delete(app: &App, name: &str) -> Res {
    let file = config_file(app)?;
    let _guard = lock(&app.provider_lock);
    let removed_cfg =
        plasma_provider::delete_provider(file, name).map_err(|e| bad(&e.to_string()))?;
    if let Some(preset) = builtin_of(name) {
        if !removed_cfg {
            return Err(missing(&format!(
                "provider `{name}` is a built-in preset with no config override to delete"
            )));
        }
        app.k.put_provider(preset);
        lock(&app.api_providers).remove(name);
        return Ok(Value::Null);
    }
    let removed_mem = app.k.remove_provider(name);
    if !removed_cfg && !removed_mem {
        return Err(missing(&format!("unknown provider `{name}`")));
    }
    lock(&app.api_providers).remove(name);
    Ok(Value::Null)
}

/// Used by `integration.custom.connect` and `/connect custom <name> <url> [key]`:
/// writes `[providers.<name>]` to user `config.toml` (never `cell.toml`), saves
/// any optional API key to `credentials/<name>`, hot-swaps the provider, and
/// reruns discovery.
pub(crate) fn upsert_custom(
    app: &App,
    name: &str,
    base_url: &str,
    key: Option<&str>,
) -> Result<(), ApiErr> {
    let file = config_file(app)?;
    let auth = key.map(|_| AuthSpec {
        env: format!("{}_API_KEY", name.to_ascii_uppercase().replace('-', "_")),
        header: None,
    });
    let incoming = Patch {
        wire: Some(Wire::OpenaiChat),
        base_url: Some(base_url.trim_end_matches('/').to_owned()),
        auth,
        ..Patch::default()
    };
    let _guard = lock(&app.provider_lock);
    let patches = plasma_provider::read_patches(file).map_err(|e| bad(&e.to_string()))?;
    let merged = patches
        .get(name)
        .cloned()
        .unwrap_or_default()
        .merge(&incoming);
    let preset = builtin_of(name);
    let provider = merged
        .apply(name, preset.as_ref(), file)
        .map_err(|e| bad(&e.to_string()))?;
    plasma_provider::write_provider(file, name, &merged).map_err(|e| bad(&e.to_string()))?;
    if let Some(key) = key {
        plasma_provider::save_key(app.k.cred_dir(), name, key)
            .map_err(|e| ApiErr(500, e.to_string()))?;
    }
    app.k.put_provider(provider);
    lock(&app.api_providers).insert(name.to_owned());
    Ok(())
}
