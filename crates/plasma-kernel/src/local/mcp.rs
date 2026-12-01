use std::collections::BTreeMap;
use std::path::Path;

use crate::mcpcfg::{self, Draft, Layer};
use crate::{McpStatus as KernelMcpStatus, mcpimport, prompt};
use plasma_protocol::{
    Error as ProtocolError, McpCandidate, McpConfig, McpDraft, McpImported, McpLogin, McpRef,
    McpSaved, McpServer, McpStatus,
};

use super::{App, bad_request, kernel_err, not_found};

const NAMES: usize = 20;

fn server_row(s: &KernelMcpStatus) -> McpServer {
    let status = match s.state {
        "ready" => McpStatus {
            status: "connected".into(),
            error: None,
        },
        "connecting" => McpStatus {
            status: "pending".into(),
            error: None,
        },
        "idle" => McpStatus {
            status: "idle".into(),
            error: None,
        },
        "failed" => McpStatus {
            status: "failed".into(),
            error: s.error.clone(),
        },
        "off" => McpStatus {
            status: "disabled".into(),
            error: Some("disconnected here; enter connects it".into()),
        },
        "needs_auth" => McpStatus {
            status: "needs_auth".into(),
            error: Some(
                s.error
                    .clone()
                    .unwrap_or_else(|| format!("run `plasma mcp login {}`", s.name)),
            ),
        },
        _ => McpStatus {
            status: "disabled".into(),
            error: s.error.clone(),
        },
    };
    McpServer {
        name: s.name.clone(),
        status,
        scope: None,
        transport: (!s.transport.is_empty()).then(|| s.transport.clone()),
        tools: u64::try_from(s.tools).ok(),
        tokens: u64::try_from(s.tokens).ok(),
        tool_names: s.tool_names.iter().take(NAMES).cloned().collect(),
    }
}

/// Runs what the config layers hold now: a server that is new or changed
/// starts, one that is gone stops, the rest are left alone.
pub(super) async fn reload(app: &App, dir: &str) -> Result<(), ProtocolError> {
    let all = mcpcfg::find(Path::new(dir), &prompt::trusted()).map_err(|e| bad_request(&e))?;
    app.k.mcp_apply(mcpcfg::resolve_each(&all)).await;
    Ok(())
}

fn resolve_refs(
    values: &BTreeMap<String, Option<String>>,
    what: &str,
    kept: &BTreeMap<String, String>,
) -> Result<Vec<(String, String)>, ProtocolError> {
    values
        .iter()
        .map(|(k, x)| match x {
            Some(s) => Ok((k.clone(), s.clone())),
            None => kept
                .get(k)
                .map(|s| (k.clone(), s.clone()))
                .ok_or_else(|| bad_request(&format!("{what} {k} needs a value"))),
        })
        .collect()
}

fn to_draft(
    name: &str,
    incoming: &McpDraft,
    cur: Option<&mcpcfg::Found>,
) -> Result<Draft, ProtocolError> {
    let none = BTreeMap::new();
    let (env, headers) = cur.map_or((&none, &none), |c| (&c.cfg.env, &c.cfg.headers));
    let timeout_s = match incoming.timeout_seconds {
        None => None,
        Some(n) if n > 0 => Some(n),
        Some(_) => return Err(bad_request("timeoutSeconds is a positive number")),
    };
    Ok(Draft {
        name: name.to_owned(),
        url: incoming
            .url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned),
        command: incoming
            .command
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned),
        args: incoming.args.clone(),
        headers: resolve_refs(&incoming.headers, "header", headers)?,
        env: resolve_refs(&incoming.env, "env", env)?,
        tools: (!incoming.tools.is_empty()).then(|| incoming.tools.clone()),
        timeout_s,
    })
}

fn listed(map: &BTreeMap<String, String>) -> Vec<McpRef> {
    map.iter()
        .map(|(k, v)| McpRef {
            name: k.clone(),
            reference: v.contains("${").then(|| v.clone()),
        })
        .collect()
}

fn to_config(f: &mcpcfg::Found) -> McpConfig {
    McpConfig {
        name: f.name.clone(),
        file: f.file.to_string_lossy().into_owned(),
        url: f.cfg.url.clone(),
        command: f.cfg.command.clone(),
        args: f.cfg.args.clone(),
        env: listed(&f.cfg.env),
        headers: listed(&f.cfg.headers),
        tools: f.cfg.tools.clone().unwrap_or_default(),
        timeout_seconds: f.cfg.timeout_s,
    }
}

fn creds() -> Result<std::path::PathBuf, ProtocolError> {
    mcpcfg::creds_dir().ok_or_else(|| bad_request("set HOME or XDG_DATA_HOME"))
}

pub(super) fn get(name: &str, dir: &str) -> Result<McpConfig, ProtocolError> {
    let (cwd, trusted) = (Path::new(dir), prompt::trusted());
    let all = mcpcfg::find(cwd, &trusted).map_err(|e| bad_request(&e))?;
    let f = mcpcfg::select(&all, name)
        .map_err(|e| bad_request(&e))?
        .ok_or_else(|| not_found(&format!("no mcp server named {name}")))?;
    Ok(to_config(f))
}

pub(super) async fn set(
    app: &App,
    name: &str,
    incoming: &McpDraft,
    dir: &str,
) -> Result<McpSaved, ProtocolError> {
    let layer = match incoming.layer.as_deref() {
        None => None,
        Some("global") => Some(Layer::Global),
        Some("project") => Some(Layer::Project),
        Some(l) => return Err(bad_request(&format!("layer is global or project, not {l}"))),
    };
    let (cwd, trusted) = (Path::new(dir), prompt::trusted());
    let all = mcpcfg::find(cwd, &trusted).map_err(|e| bad_request(&e))?;
    let cur = mcpcfg::select(&all, name).map_err(|e| bad_request(&e))?;
    let d = to_draft(name, incoming, cur)?;
    let file = mcpcfg::add(cwd, &trusted, &creds()?, &d, layer, incoming.replace)
        .map_err(|e| bad_request(&e))?;
    reload(app, dir).await?;
    Ok(McpSaved {
        name: name.to_owned(),
        file: file.to_string_lossy().into_owned(),
    })
}

pub(super) async fn remove(app: &App, name: &str, dir: &str) -> Result<(), ProtocolError> {
    let (cwd, trusted) = (Path::new(dir), prompt::trusted());
    mcpcfg::remove(cwd, &trusted, &creds()?, name)
        .map_err(|e| bad_request(&e))?
        .ok_or_else(|| not_found(&format!("no mcp server named {name}")))?;
    reload(app, dir).await
}

pub(super) fn candidates(dir: &str) -> Result<Vec<McpCandidate>, ProtocolError> {
    let (cwd, trusted) = (Path::new(dir), prompt::trusted());
    let have: Vec<String> = mcpcfg::find(cwd, &trusted)
        .map_err(|e| bad_request(&e))?
        .into_iter()
        .map(|f| f.name)
        .collect();
    Ok(mcpimport::candidates(cwd, &have)
        .into_iter()
        .map(|c| McpCandidate {
            id: c.id,
            source: c.source.to_owned(),
            name: c.name,
            note: c.note,
            skip: c.skip,
        })
        .collect())
}

pub(super) async fn import(
    app: &App,
    ids: &[String],
    dir: &str,
) -> Result<Vec<McpImported>, ProtocolError> {
    if ids.is_empty() {
        return Err(bad_request("ids names at least one candidate"));
    }
    let (cwd, trusted) = (Path::new(dir), prompt::trusted());
    let done = mcpimport::import(cwd, &trusted, &creds()?, ids).map_err(|e| bad_request(&e))?;
    reload(app, dir).await?;
    Ok(done
        .into_iter()
        .map(|(id, r)| McpImported { id, error: r.err() })
        .collect())
}

pub(super) fn list(app: &App) -> Vec<McpServer> {
    app.k.mcp_ensure_started();
    app.k.mcp_status().iter().map(server_row).collect()
}

pub(super) async fn login(app: &App, name: &str) -> Result<McpLogin, ProtocolError> {
    let url = app.k.mcp_login(name).await.map_err(kernel_err)?;
    crate::open_url(&url);
    Ok(McpLogin { url })
}

pub(super) async fn logout(app: &App, name: &str) -> Result<(), ProtocolError> {
    app.k.mcp_logout(name).await.map_err(kernel_err)
}

pub(super) async fn set_connected(
    app: &App,
    name: &str,
    connect: bool,
) -> Result<(), ProtocolError> {
    if !app.k.mcp_status().iter().any(|s| s.name == name) {
        return Err(not_found(&format!("no mcp server named {name}")));
    }
    let res = if connect {
        app.k.mcp_connect(name)
    } else {
        app.k.mcp_disconnect(name).await
    };
    res.map_err(kernel_err)
}
