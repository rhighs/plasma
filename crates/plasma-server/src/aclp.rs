use std::path::Path;

use plasma_kernel::Delivery;
use plasma_kernel::bindings::{self, Entry, Found, Handshake};
use plasma_kernel::{mcpimport, prompt};
use serde_json::{Value, json};

use crate::{ApiErr, App, Res, bad, missing};

fn found(dir: &str) -> Result<Vec<Found>, ApiErr> {
    bindings::find(Path::new(dir), &prompt::trusted()).map_err(|e| bad(&e))
}

fn row(app: &App, f: &Found) -> Value {
    let stats = app
        .k
        .aclp_stats()
        .into_iter()
        .find(|(n, _)| *n == f.entry.name)
        .map(|(_, s)| s);
    let state = match (f.entry.enabled, f.trusted) {
        (false, _) => "disabled",
        (true, false) => "untrusted",
        (true, true) => "enabled",
    };
    json!({
        "name": f.entry.name,
        "url": bindings::redact(&f.entry.url),
        "events": f.entry.events(),
        "delivery": f.entry.delivery,
        "state": state,
        "file": f.file,
        "stats": stats.map(|s| json!({
            "allows": s.allows,
            "denies": s.denies,
            "contexts": s.contexts,
            "rewrites": s.rewrites,
            "delivered": s.delivered,
            "failures": s.failures,
            "timeouts": s.timeouts,
            "lastMs": s.last_ms,
            "last": s.last,
        })),
    })
}

/// Runs what the config layers hold now, so `plasma aclp add` from another
/// terminal applies without a restart.
pub fn reload(app: &App, dir: &str) -> Result<(), ApiErr> {
    let all = found(dir)?;
    let run = bindings::resolve(&all, |v| std::env::var(v).ok()).map_err(|e| bad(&e))?;
    Ok(app.k.set_aclp(run)?)
}

pub async fn handle(app: &App, op: &str, p: &[String], dir: &str, body: &Value) -> Res {
    let name = p.first().map_or("", String::as_str);
    match op {
        "aclp.server.list" => {
            let all = found(dir)?;
            Ok(json!({ "data": all.iter().map(|f| row(app, f)).collect::<Vec<_>>() }))
        }
        "aclp.server.add" => {
            let text = |k: &str| {
                body.get(k)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            };
            let name = text("name").ok_or_else(|| bad("name is required"))?;
            let preset = text("preset");
            let endurance = match preset {
                None => None,
                Some("endurance") => Some(mcpimport::endurance_aclp(false).map_err(|e| bad(&e))?),
                Some(p) => return Err(bad(&format!("preset is endurance, not {p}"))),
            };
            let url = match (&endurance, text("url")) {
                (Some((u, _)), _) => u.as_str(),
                (None, Some(u)) => u,
                (None, None) => return Err(bad("url is required")),
            };
            let mut events: Vec<String> = body
                .get("events")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|e| e.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let mut delivery = match text("delivery") {
                None => None,
                Some("request") => Some(Delivery::Request),
                Some("notification") => Some(Delivery::Notification),
                Some(d) => {
                    return Err(bad(&format!(
                        "delivery is request or notification, not {d}"
                    )));
                }
            };
            if events.is_empty() {
                let (_, found, d) = bindings::discover(url).await.map_err(|e| bad(&e))?;
                events = found;
                delivery = delivery.or(Some(d));
            }
            let mut entry = Entry::new(name, url, &events, delivery.unwrap_or(Delivery::Request));
            if let Some(n) = body.get("deadlineMs").and_then(Value::as_u64) {
                entry.deadline_ms = n;
            }
            if let Some((_, tok)) = &endurance {
                entry.token_file = Some(tok.clone());
            }
            match text("token") {
                None => {}
                Some(t) => match t.strip_prefix("@file:").or_else(|| t.strip_prefix('@')) {
                    Some(f) => entry.token_file = Some(f.to_owned()),
                    None => entry.token_env = Some(t.to_owned()),
                },
            }
            let global =
                endurance.is_some() || body.get("global").and_then(Value::as_bool).unwrap_or(false);
            let file = if global {
                prompt::global()
                    .ok_or_else(|| bad("set HOME"))?
                    .join("config.toml")
            } else {
                prompt::root(Path::new(dir))
                    .join(".plasma")
                    .join("config.toml")
            };
            bindings::append(&file, &entry).map_err(|e| bad(&e))?;
            reload(app, dir)?;
            let all = found(dir)?;
            let f = all
                .iter()
                .find(|f| f.entry.name == name)
                .ok_or_else(|| missing(&format!("no ACLP server named {name}")))?;
            if let Ok(b) = bindings::resolve(
                &[Found {
                    trusted: true,
                    ..f.clone()
                }],
                |v| std::env::var(v).ok(),
            ) && let Some(b) = b.first()
            {
                let _ = bindings::handshake(b, Handshake::Registered).await;
            }
            Ok(json!({ "data": row(app, f) }))
        }
        "aclp.server.remove" => {
            let all = found(dir)?;
            let f = all
                .iter()
                .find(|f| f.entry.name == name)
                .ok_or_else(|| missing(&format!("no ACLP server named {name}")))?;
            if let Ok(b) = bindings::resolve(
                &[Found {
                    trusted: true,
                    ..f.clone()
                }],
                |v| std::env::var(v).ok(),
            ) && let Some(b) = b.first()
            {
                let _ = bindings::handshake(b, Handshake::Unregistered).await;
            }
            bindings::remove(&f.file, name).map_err(|e| bad(&e))?;
            reload(app, dir)?;
            Ok(Value::Null)
        }
        "aclp.server.set" => {
            let on = body
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| bad("enabled is required"))?;
            let all = found(dir)?;
            let f = all
                .iter()
                .find(|f| f.entry.name == name)
                .ok_or_else(|| missing(&format!("no ACLP server named {name}")))?;
            bindings::set_enabled(&f.file, name, on).map_err(|e| bad(&e))?;
            reload(app, dir)?;
            let all = found(dir)?;
            let f = all
                .iter()
                .find(|f| f.entry.name == name)
                .ok_or_else(|| missing(&format!("no ACLP server named {name}")))?;
            Ok(json!({ "data": row(app, f) }))
        }
        "aclp.server.test" => {
            let mut all = found(dir)?;
            let f = all
                .iter_mut()
                .find(|f| f.entry.name == name)
                .ok_or_else(|| missing(&format!("no ACLP server named {name}")))?;
            f.entry.enabled = true;
            f.trusted = true;
            let b = bindings::resolve(std::slice::from_ref(f), |v| std::env::var(v).ok())
                .map_err(|e| bad(&e))?
                .pop()
                .ok_or_else(|| bad("no binding"))?;
            let p = bindings::probe(&b).await;
            Ok(json!({ "data": {
                "name": p.name,
                "ms": p.ms,
                "missing": p.missing,
                "discovery": p.discovery.err(),
                "handshake": p.handshake.err(),
            }}))
        }
        o => Err(missing(&format!("{o} is not available in this build"))),
    }
}
