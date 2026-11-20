use std::path::Path;

use plasma_kernel::Kernel;
use plasma_store::Event;
use plasma_workflow::{self as wf, Def, Detail, Source, Status};
use serde_json::{Value, json};

use crate::{ApiErr, App, Query, Res, bad, missing};

pub async fn handle(app: &App, op: &str, p: &[String], q: &Query, body: &Value) -> Res {
    let first = p.first().map_or("", String::as_str);
    match op {
        "workflow.list" => runs(app.k.workflows(first).await?),
        "workflow.recent" => {
            let mut all = match q.get("sessionID") {
                Some(sid) => app.k.workflows(sid).await?,
                None => {
                    let ids: Vec<String> = app
                        .read()
                        .sessions()?
                        .val
                        .into_iter()
                        .map(|s| s.id)
                        .collect();
                    let mut out = Vec::new();
                    for sid in ids {
                        out.extend(app.k.workflows(&sid).await?);
                    }
                    out
                }
            };
            all.sort_by(|a, b| b.run.time.created.total_cmp(&a.run.time.created));
            all.truncate(q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(20));
            runs(all)
        }
        "workflow.definition.list" => {
            let data: Vec<Value> = defs(app, first).await?.iter().map(definition).collect();
            Ok(json!({ "data": data }))
        }
        "workflow.definition.source" => {
            let name = p.get(1).map_or("", String::as_str);
            let d = find(&defs(app, first).await?, name)?;
            Ok(json!({ "script": d.script.source, "digest": wf::digest(&d.script.source) }))
        }
        "workflow.start" => {
            let input = body.get("input").and_then(Value::as_str).map(str::to_owned);
            let args = body.get("args").cloned();
            let def = match body.get("script").and_then(Value::as_str) {
                Some(src) => Def {
                    source: Source::Dynamic,
                    path: None,
                    script: wf::parse(src).map_err(|e| bad(&e))?,
                },
                None => {
                    let name = body
                        .get("workflow")
                        .and_then(Value::as_str)
                        .ok_or_else(|| bad("workflow is required"))?;
                    let d = find(&defs(app, first).await?, name)?;
                    if let Some(want) = body.get("digest").and_then(Value::as_str)
                        && wf::digest(&d.script.source) != want
                    {
                        return Err(ApiErr(
                            409,
                            format!("the {name} workflow changed since it was approved"),
                        ));
                    }
                    d
                }
            };
            run(&app
                .k
                .start_workflow_with_args(first, def, input, args)
                .await?)
        }
        "workflow.save" => {
            let d = detail(&app.k, first).await?;
            let name = match body.get("name") {
                None | Some(Value::Null) => &d.run.workflow,
                Some(Value::String(name)) => name,
                _ => return Err(bad("name must be a string")),
            };
            let (scope, source) = match body.get("scope") {
                None | Some(Value::Null) => ("project", Source::Project),
                Some(value) => match value.as_str() {
                    Some("project") => ("project", Source::Project),
                    Some("global") => ("global", Source::Global),
                    _ => return Err(bad("scope must be project or global")),
                },
            };
            if !matches!(
                body.get("overwrite"),
                None | Some(Value::Null | Value::Bool(false))
            ) {
                return Err(bad("workflow save does not support overwriting"));
            }
            let sid = &d.run.session_id;
            if defs(app, sid).await?.iter().any(|d| {
                d.script.meta.name == *name && (d.source == source || d.source == Source::Project)
            }) {
                return Err(ApiErr(409, format!("workflow {name} already exists")));
            }
            app.k.save_workflow(sid, first, name, scope).await?;
            let saved = defs(app, sid)
                .await?
                .into_iter()
                .find(|d| d.source == source && d.script.meta.name == *name);
            saved
                .as_ref()
                .map(definition)
                .ok_or_else(|| ApiErr(500, format!("saved workflow {name} is not discoverable")))
        }
        "workflow.get" => {
            let d = detail(&app.k, first).await?;
            Ok(json!({ "run": d.run, "steps": d.steps }))
        }
        "workflow.pause" => {
            if !app.k.pause_workflow(first) {
                detail(&app.k, first).await?;
                return Err(ApiErr(409, format!("workflow run {first} is not running")));
            }
            run(&detail(&app.k, first).await?)
        }
        "workflow.resume" | "workflow.retry" => {
            let d = detail(&app.k, first).await?;
            let ok = if op == "workflow.resume" {
                d.run.status == Status::Paused
            } else {
                matches!(d.run.status, Status::Failed | Status::Cancelled)
            };
            if !ok || !app.k.continue_workflow(first).await? {
                return Err(ApiErr(
                    409,
                    format!(
                        "workflow run {first} cannot {} while {:?}",
                        op.trim_start_matches("workflow."),
                        d.run.status
                    ),
                ));
            }
            run(&detail(&app.k, first).await?)
        }
        "workflow.cancel" => {
            let d = detail(&app.k, first).await?;
            if matches!(d.run.status, Status::Completed | Status::Cancelled) {
                return Err(ApiErr(409, format!("workflow run {first} already ended")));
            }
            app.k.cancel_workflow(first).await?;
            run(&detail(&app.k, first).await?)
        }
        "workflow.skip" => {
            let step = p.get(1).map_or("", String::as_str);
            detail(&app.k, first)?;
            app.k
                .skip_workflow_step(first, step)
                .await
                .map_err(|e| ApiErr(409, e.to_string()))?;
            detail(&app.k, first)?
                .steps
                .into_iter()
                .find(|s| s.id == step)
                .map(|s| json!(s))
                .ok_or_else(|| missing(&format!("no step {step} in workflow run {first}")))
        }
        "workflow.skip" => {
            let step = p.get(1).map_or("", String::as_str);
            detail(&app.k, first)?;
            app.k
                .skip_workflow_step(first, step)
                .await
                .map_err(|e| ApiErr(409, e.to_string()))?;
            detail(&app.k, first)?
                .steps
                .into_iter()
                .find(|s| s.id == step)
                .map(|s| json!(s))
                .ok_or_else(|| missing(&format!("no step {step} in workflow run {first}")))
        }
        other => Err(missing(&format!("{other} is not available in this build"))),
    }
}

/// The SSE frames for one durable workflow event: the run, and every step the event touched.
pub fn updates(e: &Event, d: &Detail) -> Vec<(&'static str, Value)> {
    #[expect(clippy::cast_precision_loss, reason = "epoch milliseconds fit in f64")]
    let at = e.created as f64;
    let mut out = vec![("workflow.run.updated", json!({ "run": d.run }))];
    out.extend(
        d.steps
            .iter()
            .filter(|s| s.time.updated == at)
            .map(|s| ("workflow.step.updated", json!({ "step": s }))),
    );
    out
}

async fn defs(app: &App, sid: &str) -> Result<Vec<Def>, ApiErr> {
    let dir = app
        .read()
        .session(sid)?
        .val
        .map_or_else(|| app.opts.dir.clone(), |s| s.directory);
    tokio::task::spawn_blocking(move || Kernel::workflow_defs(Path::new(&dir)).0)
        .await
        .map_err(|e| ApiErr(500, e.to_string()))
}

fn definition(d: &Def) -> Value {
    let mut value = json!({
        "name": d.script.meta.name,
        "description": d.script.meta.description,
        "phases": d.script.meta.phases,
        "source": d.source,
    });
    if let Some(path) = &d.path {
        value["path"] = json!(path);
    }
    value
}

fn find(defs: &[Def], name: &str) -> Result<Def, ApiErr> {
    defs.iter()
        .find(|d| d.script.meta.name == name)
        .cloned()
        .ok_or_else(|| missing(&format!("unknown workflow {name}")))
}

async fn detail(k: &Kernel, run_id: &str) -> Result<Detail, ApiErr> {
    k.workflow(run_id)
        .await?
        .ok_or_else(|| missing(&format!("unknown workflow run {run_id}")))
}

fn run(d: &Detail) -> Res {
    Ok(json!(d.run))
}

fn runs(all: Vec<Detail>) -> Res {
    Ok(json!({ "data": all.into_iter().map(|d| d.run).collect::<Vec<_>>() }))
}
