use std::path::Path;

use plasma_kernel::mcpcfg::{self, Draft, Layer};
use plasma_kernel::{McpStatus, mcpimport, prompt};
use serde_json::{Map, Value, json};

use crate::{ApiErr, App, Res, bad, missing};

const NAMES: usize = 20;

fn row(s: &McpStatus) -> Value {
    let status = match s.state {
        "ready" => json!({ "status": "connected" }),
        "connecting" => json!({ "status": "pending" }),
        "idle" => json!({ "status": "idle" }),
        "failed" => json!({ "status": "failed", "error": s.error }),
        "off" => json!({ "status": "disabled", "error": "disconnected here; enter connects it" }),
        "needs_auth" => json!({
            "status": "needs_auth",
            "error": s.error.clone().unwrap_or_else(|| format!("run `plasma mcp login {}`", s.name)),
        }),
        _ => json!({ "status": "disabled", "error": s.error }),
    };
    let mut v = json!({
        "name": s.name,
        "status": status,
        "tools": s.tools,
        "tokens": s.tokens,
        "toolNames": s.tool_names.iter().take(NAMES).collect::<Vec<_>>(),
    });
    if !s.transport.is_empty() {
        v["transport"] = json!(s.transport);
    }
    v
}

/// Runs what the config layers hold now: a server that is new or changed
/// starts, one that is gone stops, the rest are left alone.
pub async fn reload(app: &App, dir: &str) -> Result<(), ApiErr> {
    let all = mcpcfg::find(Path::new(dir), &prompt::trusted()).map_err(|e| bad(&e))?;
    app.k.mcp_apply(mcpcfg::resolve_each(&all)).await;
    Ok(())
}

fn strs(v: Option<&Value>, what: &str) -> Result<Vec<String>, ApiErr> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    v.as_array()
        .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| bad(&format!("{what} is a list of strings")))
}

fn refs(
    v: Option<&Value>,
    what: &str,
    kept: &std::collections::BTreeMap<String, String>,
) -> Result<Vec<(String, String)>, ApiErr> {
    let Some(o) = v.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let o = o
        .as_object()
        .ok_or_else(|| bad(&format!("{what} is an object of name to value")))?;
    o.iter()
        .map(|(k, x)| match x {
            Value::String(s) => Ok((k.clone(), s.clone())),
            Value::Null => kept
                .get(k)
                .map(|s| (k.clone(), s.clone()))
                .ok_or_else(|| bad(&format!("{what} {k} needs a value"))),
            _ => Err(bad(&format!("{what} {k} is a string"))),
        })
        .collect()
}

fn draft(name: &str, body: &Value, cur: Option<&mcpcfg::Found>) -> Result<Draft, ApiErr> {
    let text = |k: &str| -> Result<Option<String>, ApiErr> {
        match body.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone()).filter(|s| !s.trim().is_empty())),
            Some(_) => Err(bad(&format!("{k} is a string"))),
        }
    };
    let none = std::collections::BTreeMap::new();
    let (env, headers) = cur.map_or((&none, &none), |c| (&c.cfg.env, &c.cfg.headers));
    let timeout_s = match body.get("timeoutSeconds") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|n| *n > 0)
                .ok_or_else(|| bad("timeoutSeconds is a positive number"))?,
        ),
    };
    let tools = strs(body.get("tools"), "tools")?;
    Ok(Draft {
        name: name.to_owned(),
        url: text("url")?,
        command: text("command")?,
        args: strs(body.get("args"), "args")?,
        headers: refs(body.get("headers"), "header", headers)?,
        env: refs(body.get("env"), "env", env)?,
        tools: (!tools.is_empty()).then_some(tools),
        timeout_s,
    })
}

fn listed(r: &[(String, String)]) -> Vec<Value> {
    r.iter()
        .map(|(k, v)| json!({ "name": k, "ref": v.contains("${").then_some(v) }))
        .collect()
}

fn config(f: &mcpcfg::Found) -> Value {
    let pairs = |m: &std::collections::BTreeMap<String, String>| -> Vec<(String, String)> {
        m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    json!({
        "name": f.name,
        "file": f.file,
        "url": f.cfg.url,
        "command": f.cfg.command,
        "args": f.cfg.args,
        "env": listed(&pairs(&f.cfg.env)),
        "headers": listed(&pairs(&f.cfg.headers)),
        "tools": f.cfg.tools.clone().unwrap_or_default(),
        "timeoutSeconds": f.cfg.timeout_s,
    })
}

fn creds() -> Result<std::path::PathBuf, ApiErr> {
    mcpcfg::creds_dir().ok_or_else(|| bad("set HOME or XDG_DATA_HOME"))
}

pub async fn handle(app: &App, op: &str, p: &[&str], dir: &str, body: &Value) -> Res {
    let name = p.first().copied().unwrap_or("");
    let (cwd, trusted) = (Path::new(dir), prompt::trusted());
    match op {
        "mcp.server.get" => {
            let all = mcpcfg::find(cwd, &trusted).map_err(|e| bad(&e))?;
            let f = mcpcfg::select(&all, name)
                .map_err(|e| bad(&e))?
                .ok_or_else(|| missing(&format!("no mcp server named {name}")))?;
            Ok(json!({ "data": config(f) }))
        }
        "mcp.server.set" => {
            let layer = match body.get("layer").and_then(Value::as_str) {
                None => None,
                Some("global") => Some(Layer::Global),
                Some("project") => Some(Layer::Project),
                Some(l) => return Err(bad(&format!("layer is global or project, not {l}"))),
            };
            let replace = body
                .get("replace")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let all = mcpcfg::find(cwd, &trusted).map_err(|e| bad(&e))?;
            let d = draft(name, body, mcpcfg::select(&all, name).map_err(|e| bad(&e))?)?;
            let file =
                mcpcfg::add(cwd, &trusted, &creds()?, &d, layer, replace).map_err(|e| bad(&e))?;
            reload(app, dir).await?;
            Ok(json!({ "data": { "name": name, "file": file } }))
        }
        "mcp.server.remove" => {
            mcpcfg::remove(cwd, &trusted, &creds()?, name)
                .map_err(|e| bad(&e))?
                .ok_or_else(|| missing(&format!("no mcp server named {name}")))?;
            reload(app, dir).await?;
            Ok(Value::Null)
        }
        "mcp.import.list" => {
            let have: Vec<String> = mcpcfg::find(cwd, &trusted)
                .map_err(|e| bad(&e))?
                .into_iter()
                .map(|f| f.name)
                .collect();
            let rows: Vec<Value> = mcpimport::candidates(cwd, &have)
                .iter()
                .map(|c| {
                    json!({ "id": c.id, "source": c.source, "name": c.name, "note": c.note, "skip": c.skip })
                })
                .collect();
            Ok(json!({ "data": rows }))
        }
        "mcp.import.run" => {
            let ids = strs(body.get("ids"), "ids")?;
            if ids.is_empty() {
                return Err(bad("ids names at least one candidate"));
            }
            let done = mcpimport::import(cwd, &trusted, &creds()?, &ids).map_err(|e| bad(&e))?;
            reload(app, dir).await?;
            let rows: Vec<Value> = done
                .into_iter()
                .map(|(id, r)| {
                    let mut o = Map::new();
                    o.insert("id".into(), json!(id));
                    o.insert("error".into(), json!(r.err()));
                    Value::Object(o)
                })
                .collect();
            Ok(json!({ "data": rows }))
        }
        "mcp.list" => {
            app.k.mcp_ensure_started();
            Ok(json!({
                "location": { "directory": dir },
                "data": app.k.mcp_status().iter().map(row).collect::<Vec<_>>(),
            }))
        }
        "mcp.server.login" => {
            let url = app.k.mcp_login(name).await.map_err(ApiErr::from)?;
            plasma_kernel::open_url(&url);
            Ok(json!({ "data": { "url": url } }))
        }
        "mcp.server.logout" => {
            app.k.mcp_logout(name).await.map_err(ApiErr::from)?;
            Ok(Value::Null)
        }
        "experimental.mcp.connect" | "experimental.mcp.disconnect" => {
            if !app.k.mcp_status().iter().any(|s| s.name == name) {
                return Err(missing(&format!("no mcp server named {name}")));
            }
            let res = if op == "experimental.mcp.connect" {
                app.k.mcp_connect(name)
            } else {
                app.k.mcp_disconnect(name).await
            };
            res.map_err(ApiErr::from)?;
            Ok(Value::Null)
        }
        o => Err(missing(&format!("{o} is not available in this build"))),
    }
}
