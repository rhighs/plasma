use plasma_kernel::{StemInfo, StemRun};
use serde_json::{Value, json};

use crate::{App, Res, bad, missing};

fn run(r: &StemRun) -> Value {
    json!({
        "sessionID": (!r.session_id.is_empty()).then_some(&r.session_id),
        "started": r.started,
        "trigger": r.trigger,
        "status": r.status,
        "running": r.running,
        "reason": r.reason,
    })
}

fn info(i: &StemInfo) -> Value {
    json!({
        "name": i.name,
        "description": i.description,
        "schedule": i.schedule,
        "next": i.next,
        "enabled": i.enabled,
        "dir": i.dir,
        "file": i.file.display().to_string(),
        "error": i.error,
        "triggers": i.triggers,
        "last": i.last.as_ref().map(run),
        "model": i.model,
        "check": i.check,
        "instructions": i.instructions,
        "memory": i.memory.as_ref().map(|p| p.display().to_string()),
    })
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

pub async fn handle(app: &App, op: &str, p: &[String], body: &Value) -> Res {
    let name = p.first().map_or("", String::as_str);
    let all = app.k.stems(now())?;
    if op != "stem.list" && !all.iter().any(|i| i.name == name) {
        return Err(missing(&format!("no stem named {name}")));
    }
    match op {
        "stem.list" => Ok(json!({ "data": all.iter().map(info).collect::<Vec<_>>() })),
        "stem.set" => {
            let on = body.get("enabled");
            let model = body.get("model");
            if on.is_none() && model.is_none() {
                return Err(bad("set enabled or model"));
            }
            if let Some(on) = on {
                let on = on
                    .as_bool()
                    .ok_or_else(|| bad("enabled is true or false"))?;
                app.k.stem_set_enabled(name, on)?;
            }
            if let Some(m) = model {
                let m = m.as_str().ok_or_else(|| bad("model is <cell>/<model>"))?;
                app.k.stem_set_model(name, m)?;
            }
            let all = app.k.stems(now())?;
            let i = all
                .iter()
                .find(|i| i.name == name)
                .ok_or_else(|| missing("stem is gone"))?;
            Ok(json!({ "data": info(i) }))
        }
        "stem.remove" => {
            app.k.stem_remove(name)?;
            Ok(Value::Null)
        }
        "stem.run" => {
            let sid = app.k.stem_run(name, "manual").await?;
            Ok(json!({ "data": { "sessionID": sid } }))
        }
        "stem.run.list" => {
            let runs = app.k.stem_runs(name, 20)?;
            Ok(json!({ "data": runs.iter().map(run).collect::<Vec<_>>() }))
        }
        o => Err(missing(&format!("{o} is not a stem operation"))),
    }
}
