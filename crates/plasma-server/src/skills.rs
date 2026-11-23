//! The command and skill lists, `/name args`, and `[skills]` settings.

use std::path::Path;
use std::sync::Arc;

use plasma_kernel::skills::{self, Index, Settings};
use serde_json::{Value, json};

use crate::{ApiErr, App, Res, bad, id};

pub(crate) async fn handle(app: &App, op: &str, p: &[String], dir: &str, body: &Value) -> Res {
    let located = |data: Value| json!({ "location": { "directory": dir }, "data": data });
    match op {
        "command.list" => {
            let idx = index(app, dir).await;
            let data: Vec<Value> = idx
                .skills
                .iter()
                .filter(|s| s.user)
                .flat_map(|s| {
                    std::iter::once(&s.name).chain(&s.aliases).map(|name| {
                        let mut v = json!({ "name": name });
                        if !s.description.is_empty() {
                            v["description"] = json!(s.description);
                        }
                        if let Some(a) = &s.args {
                            v["args"] = json!(a);
                        }
                        v
                    })
                })
                .collect();
            Ok(located(json!(data)))
        }
        "skill.list" => {
            let model = app.k.skill_settings().model;
            let idx = index(app, dir).await;
            let data: Vec<Value> = idx
                .skills
                .iter()
                .zip(&idx.origins)
                .map(|(s, o)| {
                    let mut v = json!({
                        "id": s.name,
                        "name": s.name,
                        "description": s.description,
                        "autoinvoke": model && s.model,
                        "userInvocable": s.user,
                        "scope": o.scope(),
                        "path": s.dir,
                        "usage": { "loads": 0 },
                    });
                    if let Some(a) = &s.args {
                        v["args"] = json!(a);
                    }
                    if let Some(p) = &s.plugin {
                        v["plugin"] = json!(p.name);
                    }
                    v
                })
                .collect();
            Ok(located(json!(data)))
        }
        "session.command" => {
            let name = body
                .get("name")
                .and_then(Value::as_str)
                .map(|n| n.trim_start_matches('/'))
                .filter(|n| !n.is_empty())
                .ok_or_else(|| bad("name is required"))?;
            let text = body.get("text").and_then(Value::as_str).unwrap_or("");
            let sid = p.first().map_or("", String::as_str);
            app.k.command(sid, &id("inbox"), name, text).await?;
            Ok(Value::Null)
        }
        "skill.settings.get" => Ok(json!({ "data": settings(app.k.skill_settings()) })),
        "skill.settings.set" => {
            let flag = |k: &str| match body.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::Bool(b)) => Ok(Some(*b)),
                Some(_) => Err(bad(&format!("{k} must be true or false"))),
            };
            let (enabled, model) = (flag("enabled")?, flag("model")?);
            let mut s = app.k.skill_settings();
            if let Some(file) = &app.opts.config {
                for (k, v) in [("enabled", enabled), ("model", model)] {
                    if let Some(v) = v {
                        skills::persist(file, "skills", k, &v.to_string())
                            .map_err(|e| ApiErr(500, e))?;
                    }
                }
            }
            s.enabled = enabled.unwrap_or(s.enabled);
            s.model = model.unwrap_or(s.model);
            app.k.set_skill_settings(s);
            Ok(json!({ "data": settings(s) }))
        }
        other => Err(ApiErr(500, format!("{other} has no handler"))),
    }
}

async fn index(app: &App, dir: &str) -> Arc<Index> {
    let (k, d) = (app.k.clone(), dir.to_owned());
    tokio::task::spawn_blocking(move || k.skills(Path::new(&d)))
        .await
        .unwrap_or_default()
}

fn settings(s: Settings) -> Value {
    json!({ "enabled": s.enabled, "model": s.model })
}
