//! Skills and capsules: the command and skill lists, `/name args`, the
//! `[skills]` settings, and capsule enable, disable and update.

use std::path::Path;
use std::sync::Arc;

use plasma_kernel::capsule::{self, Capsule, Diff, Scope};
use plasma_kernel::skills::{self, Index, Settings};
use serde_json::{Value, json};

use crate::{ApiErr, App, Res, bad, id, missing};

pub(crate) async fn handle(app: &App, op: &str, p: &[String], dir: &str, body: &Value) -> Res {
    let located = |data: Value| json!({ "location": { "directory": dir }, "data": data });
    match op {
        "command.list" => {
            let data: Vec<Value> = index(app, dir)
                .await
                .skills
                .iter()
                .map(|s| {
                    let mut v = json!({ "name": s.name });
                    if !s.description.is_empty() {
                        v["description"] = json!(s.description);
                    }
                    if let Some(a) = &s.args {
                        v["args"] = json!(a);
                    }
                    v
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
                    json!({
                        "id": s.name,
                        "name": s.name,
                        "description": s.description,
                        "autoinvoke": model && s.model,
                        "scope": o.scope(),
                        "path": s.dir,
                        "usage": { "loads": 0 },
                    })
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
                        skills::persist(file, k, v).map_err(|e| ApiErr(500, e))?;
                    }
                }
            }
            s.enabled = enabled.unwrap_or(s.enabled);
            s.model = model.unwrap_or(s.model);
            app.k.set_skill_settings(s);
            Ok(json!({ "data": settings(s) }))
        }
        "capsule.list" => {
            let d = dir.to_owned();
            let (all, sources) = blocking(move || {
                Ok((
                    capsule::list(Path::new(&d))?,
                    capsule::sources(Path::new(&d))?,
                ))
            })
            .await?;
            let sources: Vec<Value> = sources
                .iter()
                .map(|s| {
                    json!({
                        "id": s.id, "label": s.label, "scope": s.scope, "count": s.count,
                        "imported": s.imported, "enabled": s.enabled,
                    })
                })
                .collect();
            let capsules: Vec<Value> = all.iter().map(info).collect();
            Ok(located(json!({ "capsules": capsules, "sources": sources })))
        }
        "capsule.set" => {
            let name = p.first().cloned().unwrap_or_default();
            let on = body
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| bad("enabled must be true or false"))?;
            let (d, n) = (dir.to_owned(), name.clone());
            let diff = blocking(move || capsule::set_enabled(Path::new(&d), &n, on)).await?;
            app.k.reload_skills();
            Ok(json!({ "data": changed(&name, diff.as_ref(), None) }))
        }
        "capsule.update" => {
            let name = body.get("name").and_then(Value::as_str).map(str::to_owned);
            let d = dir.to_owned();
            let all = blocking(move || capsule::update(Path::new(&d), name.as_deref())).await?;
            app.k.reload_skills();
            let data: Vec<Value> = all
                .iter()
                .map(|(n, r)| match r {
                    Ok(d) => changed(n, Some(d), None),
                    Err(e) => changed(n, None, Some(e)),
                })
                .collect();
            Ok(json!({ "data": data }))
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

/// Runs a capsule operation off the async workers. Naming an unknown capsule
/// is a 404; any other failure is the caller's to fix.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, ApiErr> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) if e.starts_with("no capsule named") => Err(missing(&e)),
        Ok(Err(e)) => Err(bad(&e)),
        Err(e) => Err(ApiErr(500, e.to_string())),
    }
}

fn settings(s: Settings) -> Value {
    json!({ "enabled": s.enabled, "model": s.model })
}

fn info(c: &Capsule) -> Value {
    let state = match (c.enabled(), &c.problem) {
        (false, _) if c.manifest.is_some() => "disabled",
        (_, Some(_)) => "blocked",
        _ => "enabled",
    };
    let mut v = json!({
        "name": c.name,
        "scope": if c.scope == Scope::Project { "project" } else { "global" },
        "state": state,
        "skills": c.skills,
    });
    if let Some(p) = &c.problem {
        v["problem"] = json!(p);
    }
    if let Some(m) = &c.manifest {
        let src = &m.source;
        let what = src
            .harness
            .clone()
            .or_else(|| src.url.clone())
            .or_else(|| src.path.as_ref().map(|p| p.display().to_string()));
        if let Some(w) = what {
            v["source"] = json!(w);
        }
    }
    v
}

fn changed(name: &str, d: Option<&Diff>, error: Option<&str>) -> Value {
    let mut v = json!({ "name": name });
    if let Some(d) = d {
        let mut diff = json!({
            "added": d.added, "removed": d.removed, "changed": d.changed, "commands": d.commands,
        });
        if let Some(r) = &d.rev {
            diff["rev"] = json!(r);
        }
        v["diff"] = diff;
    }
    if let Some(e) = error {
        v["error"] = json!(e);
    }
    v
}
