use std::path::Path;

use plasma_kernel::bindings::{self, Found};
use plasma_kernel::prompt;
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
